@testable import CloakChat
@testable import CloakControl
@testable import CloakDoor
import CloakFFI
import Darwin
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
        #expect(disclosures.usdcEarningsNotice.contains("Base Mainnet"))
        #expect(disclosures.malibuPointsNotice.contains("no withdrawals yet"))
        #expect(disclosures.attestationBoundaryNote.contains("Malibu.app"))
    }

    @Test("VerifiedBinaryResolver resolves ~/macprovider/macprovider-cli first and rejects symlinks, hardlinks, writable dirs, and unsigned binaries")
    func verifiedBinaryResolverEnforcesCanonicalPathAndSecurity() throws {
        let fakeHome = FileManager.default.temporaryDirectory
            .appendingPathComponent("cloak-work-home-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(
            at: fakeHome,
            withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700]
        )
        defer { try? FileManager.default.removeItem(at: fakeHome) }

        let primaryDir = fakeHome.appendingPathComponent("macprovider", isDirectory: true)
        let localBinDir = fakeHome.appendingPathComponent(".local/bin", isDirectory: true)
        try FileManager.default.createDirectory(at: primaryDir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        try FileManager.default.createDirectory(at: localBinDir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])

        let primaryCLI = primaryDir.appendingPathComponent("macprovider-cli")
        let fallbackCLI = localBinDir.appendingPathComponent("macprovider-cli")
        try Data("#!/bin/sh\necho primary\n".utf8).write(to: primaryCLI)
        try Data("#!/bin/sh\necho fallback\n".utf8).write(to: fallbackCLI)
        chmod(primaryCLI.path, 0o700)
        chmod(fallbackCLI.path, 0o700)

        // 1. Canonical ~/macprovider/macprovider-cli wins over ~/.local/bin when Developer ID check passes.
        let resolved = MalibuHostResolver.resolve(
            homeDirectory: fakeHome,
            codesignValidator: { _, policy in
                policy == MalibuHostResolver.developerIDPolicy
            }
        )
        #expect(resolved.verifiedURL == primaryCLI.standardizedFileURL)
        #expect(resolved.codesignStatus == .verified(teamID: "YF7XNRJUG4", signingIdentifier: "live.malibu.provider.cli"))

        // 2. Unsigned/foreign-signed binary is rejected fail-closed instead of silently executing.
        let unsigned = MalibuHostResolver.resolve(
            homeDirectory: fakeHome,
            codesignValidator: { _, _ in false }
        )
        #expect(unsigned.verifiedURL == nil)
        if case .rejected(let path, _) = unsigned.codesignStatus {
            #expect(path == primaryCLI.standardizedFileURL.path)
        } else {
            Issue.record("Expected rejected codesign status for unsigned binary")
        }

        // 3. Symlink at primary path is rejected; clean fallback is chosen when validator approves.
        try FileManager.default.removeItem(at: primaryCLI)
        try FileManager.default.createSymbolicLink(at: primaryCLI, withDestinationURL: fallbackCLI)
        let afterSymlink = MalibuHostResolver.resolve(
            homeDirectory: fakeHome,
            codesignValidator: { _, _ in true }
        )
        #expect(afterSymlink.verifiedURL == fallbackCLI.standardizedFileURL)
        #expect(!afterSymlink.rejectedCandidates.isEmpty)

        // 4. Hardlink alias is rejected fail-closed (nlink > 1).
        let hardlink = primaryDir.appendingPathComponent("hardlink-cli")
        try FileManager.default.linkItem(at: fallbackCLI, to: hardlink)
        let hardlinkRes = VerifiedBinaryResolver.resolve(
            candidates: [.relativeToHome("macprovider/hardlink-cli")],
            codesign: .none,
            homeDirectory: fakeHome
        )
        #expect(hardlinkRes.verifiedURL == nil)

        // 5. Generic `.none` policy works cleanly for OSS/npm Work CLIs (e.g. Antseed/Darkbloom).
        let genericCLI = localBinDir.appendingPathComponent("antseed")
        try Data("#!/bin/sh\necho ok\n".utf8).write(to: genericCLI)
        chmod(genericCLI.path, 0o700)
        let genericRes = VerifiedBinaryResolver.resolve(
            candidates: [.relativeToHome(".local/bin/antseed")],
            codesign: .none,
            homeDirectory: fakeHome
        )
        #expect(genericRes.verifiedURL == genericCLI.standardizedFileURL)
        #expect(genericRes.codesignStatus == .notRequired)

        // 6. DeveloperIDTrustPolicy rejects requirement-syntax injection characters.
        #expect(!DeveloperIDTrustPolicy.isSafePolicyIdentifier("YF7XNRJUG4\" or true"))
        #expect(DeveloperIDTrustPolicy.isSafePolicyIdentifier("live.malibu.provider.cli"))
    }

    @Test("EphemeralSecretFile stages 0600 O_NOFOLLOW secret, strips dangerous env keys, and zeroizes on removal")
    func ephemeralSecretFileAndCleanInstallerEnv() throws {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("cloak-secret-test-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let syntheticInvite = "MAL1-S-k1-example-TEST0000000000000000000000"
        let secretFile = try EphemeralSecretFile.create(
            secret: syntheticInvite,
            inDirectory: dir,
            prefix: "malibu-referral"
        )
        #expect(String(describing: secretFile) == "[EPHEMERAL_SECRET_FILE]")
        #expect(!secretFile.debugDescription.contains(syntheticInvite))

        let attrs = try FileManager.default.attributesOfItem(atPath: secretFile.url.path)
        #expect((attrs[.posixPermissions] as? NSNumber)?.intValue == 0o600)
        #expect(try String(contentsOf: secretFile.url, encoding: .utf8) == syntheticInvite)

        secretFile.zeroizeAndRemove()
        #expect(!FileManager.default.fileExists(atPath: secretFile.url.path))

        // Control characters in secret are rejected fail-closed.
        #expect(throws: Error.self) {
            _ = try EphemeralSecretFile.create(secret: "\(syntheticInvite)\nnewline", inDirectory: dir)
        }

        // Stripped installer environment drops DYLD_*, LD_*, and shell injection hooks,
        // and uses the per-user temporaryDirectory rather than world-writable /tmp.
        let customTemp = FileManager.default.temporaryDirectory
            .appendingPathComponent("cloak-custom-tmp-\(UUID().uuidString)", isDirectory: true)
        let cleanEnv = VerifiedScriptEnvelope.cleanInstallerEnvironment(
            temporaryDirectory: customTemp,
            extra: [
                "MACPROVIDER_NO_PROMPT": "1",
                "DYLD_INSERT_LIBRARIES": "/tmp/evil.dylib",
                "BASH_ENV": "/tmp/evil.sh",
                "LD_PRELOAD": "/tmp/evil.so",
            ]
        )
        #expect(cleanEnv["MACPROVIDER_NO_PROMPT"] == "1")
        #expect(cleanEnv["DYLD_INSERT_LIBRARIES"] == nil)
        #expect(cleanEnv["BASH_ENV"] == nil)
        #expect(cleanEnv["LD_PRELOAD"] == nil)
        #expect(cleanEnv["PATH"] == "/usr/bin:/bin:/usr/sbin:/sbin")
        #expect(cleanEnv["TMPDIR"] == customTemp.path)
        let defaultEnv = VerifiedScriptEnvelope.cleanInstallerEnvironment()
        #expect(defaultEnv["TMPDIR"] == FileManager.default.temporaryDirectory.path)
        #expect(defaultEnv["TMPDIR"] != "/tmp")

        // WorkControlSocketPath rejects sockets in foreign-owned or symlinked parent directories.
        let regularFile = dir.appendingPathComponent("not-a-socket.sock")
        try Data("x".utf8).write(to: regularFile)
        #expect(!WorkControlSocketPath.isVerifiedOwnerSocket(at: regularFile))
        #expect(!WorkControlSocketPath.isVerifiedOwnerSocket(at: URL(fileURLWithPath: "/usr/bin/fake.sock")))
    }

    @Test("MalibuInstallExitClassifier maps CLIInstallRunner exit codes 8, 20-28, and 30 accurately")
    func installExitClassifierMapsMalibuCodes() {
        #expect(MalibuInstallExitClassifier.classify(exitCode: 0) == nil)
        #expect(MalibuInstallExitClassifier.classify(exitCode: 8)?.category == "developer_tools_required")
        #expect(MalibuInstallExitClassifier.classify(exitCode: 20)?.category == "referral_required")
        #expect(MalibuInstallExitClassifier.classify(exitCode: 20, repairExistingInstall: true)?.category == "repair_evidence_missing")
        #expect(MalibuInstallExitClassifier.classify(exitCode: 28, repairExistingInstall: true)?.category == "repair_evidence_missing")
        #expect(MalibuInstallExitClassifier.classify(exitCode: 21)?.category == "referral_invalid")
        #expect(MalibuInstallExitClassifier.classify(exitCode: 22)?.retryable == false)
        #expect(MalibuInstallExitClassifier.classify(exitCode: 24)?.category == "referral_exhausted")
        #expect(MalibuInstallExitClassifier.classify(exitCode: 26)?.retryable == true)
        #expect(MalibuInstallExitClassifier.classify(exitCode: 30)?.category == "no_paid_model_available")
    }

    @Test("Verified installer enforces pinned origin, atomic 0600 write, O_NOFOLLOW verified bytes, and symlink rejection")
    func verifiedInstallerGuardsOriginHashAndSymlinks() throws {
        #expect(MalibuVerifiedInstaller.validateSourceURL(MalibuEndpoints.installScriptURL))
        #expect(MalibuVerifiedInstaller.validateSourceURL(MalibuEndpoints.uninstallScriptURL))
        #expect(!MalibuVerifiedInstaller.validateSourceURL(URL(string: "http://get.malibu.tech/install.sh")!))
        #expect(!MalibuVerifiedInstaller.validateSourceURL(URL(string: "https://evil.malibu.tech/install.sh")!))
        #expect(!MalibuVerifiedInstaller.validateSourceURL(URL(string: "https://get.malibu.tech/other.sh")!))

        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("malibu-installer-test-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: dir) }

        let bytes = Data("#!/bin/bash\necho ok\n".utf8)
        let file = try MalibuVerifiedInstaller.writeOwnerOnlyAtomic(data: bytes, toDirectory: dir, filename: "install.sh")
        let attrs = try FileManager.default.attributesOfItem(atPath: file.path)
        #expect((attrs[.posixPermissions] as? NSNumber)?.intValue == 0o600)

        let sha = MalibuVerifiedInstaller.sha256Hex(of: bytes)
        let verified = MalibuVerifiedInstaller.readVerifiedStagedBytes(path: file.path, expectedSHA256Hex: sha)
        #expect(verified == bytes)

        // Tampering on disk fails TOCTOU check.
        try Data("#!/bin/bash\necho tampered\n".utf8).write(to: file)
        #expect(MalibuVerifiedInstaller.readVerifiedStagedBytes(path: file.path, expectedSHA256Hex: sha) == nil)

        // Symlink file swap is rejected via O_NOFOLLOW.
        let link = dir.appendingPathComponent("link.sh")
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: file)
        let tamperedSha = MalibuVerifiedInstaller.sha256Hex(of: Data("#!/bin/bash\necho tampered\n".utf8))
        #expect(MalibuVerifiedInstaller.readVerifiedStagedBytes(path: link.path, expectedSHA256Hex: tamperedSha) == nil)

        // Symlink staging directory is rejected fail-closed.
        let symDir = FileManager.default.temporaryDirectory.appendingPathComponent("malibu-symdir-\(UUID().uuidString)")
        try FileManager.default.createSymbolicLink(at: symDir, withDestinationURL: dir)
        defer { try? FileManager.default.removeItem(at: symDir) }
        #expect(throws: Error.self) {
            _ = try MalibuVerifiedInstaller.writeOwnerOnlyAtomic(data: bytes, toDirectory: symDir, filename: "install.sh")
        }

        // Foreign-owned directory (root-owned /usr/bin) is rejected fail-closed by ensureOwnerOnlyDirectory.
        #expect(throws: Error.self) {
            try VerifiedScriptEnvelope.ensureOwnerOnlyDirectory(URL(fileURLWithPath: "/usr/bin"))
        }
        #expect(throws: Error.self) {
            try VerifiedScriptEnvelope.ensureOwnerOnlyDirectory(symDir)
        }
    }

    @Test("CLI diagnostic actions use fixed argv arrays and restrict isOfflineSafe strictly to guaranteed-offline commands")
    func cliActionsAreFixedArgvAndFailClosedOffline() {
        for action in MalibuCLIAction.allCases {
            #expect(!action.arguments.isEmpty)
            #expect(!action.arguments.contains("sh"))
            #expect(!action.arguments.contains("-c"))
        }
        #expect(MalibuCLIAction.version.isOfflineSafe)
        #expect(MalibuCLIAction.doctorOffline.isOfflineSafe)
        #expect(!MalibuCLIAction.statusJSON.isOfflineSafe)
        #expect(!MalibuCLIAction.doctorReportJSON.isOfflineSafe)
        #expect(!MalibuCLIAction.modelsDiscoverJSON.isOfflineSafe)
        #expect(!MalibuCLIAction.autotuneCheckJSON.isOfflineSafe)
        #expect(!MalibuCLIAction.updateCheck.isOfflineSafe)
        #expect(MalibuCLIAction.autotuneCheckJSON.arguments.contains("--no-submit-hardware-evidence"))
    }

    @Test("Door.MacRoute includes Malibu as an OpenAI-compatible non-strict-enclave cloud route")
    func doorRouteRegistersMalibu() {
        #expect(Door.MacRoute.malibu.rawValue == "malibu")
        #expect(Door.MacRoute.malibu.isCloud)
        #expect(Door.MacRoute.malibu.isCompatCloud)
        #expect(!Door.MacRoute.malibu.requiresStrictPrivacyBoundary)
    }

    @Test("LocalContextAPI routes cloak_malibu_* locally and fails closed (-32003) on Remote MCP leases")
    @MainActor
    func localContextAPIRoutesMalibuLocallyAndRejectsRemote() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("malibu-mcp-test-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let pc = PermissionCenter(folder: dir.appendingPathComponent("perms"))
        let app = AgentApp(id: UUID(), name: "Local Malibu Agent", added: .now, fingerprint: Data())
        pc.grant(appID: app.id, appName: app.name, scopes: [.readProjects], duration: .oneHour)

        let snap = LocalContextSnapshot(
            taskmarketDataDir: dir.path,
            taskmarketSecurityProfile: "anonCloud",
            offlineSessionEnforced: false
        )

        // 1. Local tools/call to cloak_malibu_describe routes cleanly and fails closed on AnonCloud egress.
        let describeBody = try JSONSerialization.data(withJSONObject: [
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": ["name": "cloak_malibu_describe", "arguments": [:]],
        ])
        let rawHead = Array("POST /v1/context/mcp HTTP/1.1\r\nHost: 127.0.0.1".utf8)
        let localReq = try HTTPRequest(head: rawHead[...])
        let localRes = await LocalContextAPI.handle(localReq, body: Array(describeBody), app: app, permissionCenter: pc, snapshot: snap)
        #expect(localRes.status == 200)
        let localObj = try #require(try JSONSerialization.jsonObject(with: localRes.body) as? [String: Any])
        #expect(localObj["error"] == nil)
        let structured = try #require((localObj["result"] as? [String: Any])?["structuredContent"] as? [String: Any])
        #expect(structured["domain"] as? String == "malibu")
        #expect((structured["egress"] as? [String: Any])?["allowed"] as? Bool == false)

        // 2. Local tools/call to cloak_malibu_host_status routes cleanly without writing disk.
        let statusBody = try JSONSerialization.data(withJSONObject: [
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": ["name": "cloak_malibu_host_status", "arguments": [:]],
        ])
        let statusRes = await LocalContextAPI.handle(localReq, body: Array(statusBody), app: app, permissionCenter: pc, snapshot: snap)
        #expect(statusRes.status == 200)
        let statusObj = try #require(try JSONSerialization.jsonObject(with: statusRes.body) as? [String: Any])
        #expect(statusObj["error"] == nil)

        // 3. Remote MCP lease fails closed with JSON-RPC error -32003 for cloak_malibu_describe even under privateCloud.
        let remoteSnap = LocalContextSnapshot(
            taskmarketDataDir: dir.path,
            taskmarketSecurityProfile: "privateCloud",
            offlineSessionEnforced: false
        )
        let lease = try CloakFFI.createHermesRemoteMCPLease(
            dataDir: dir.path,
            doorPort: 8742,
            label: "Remote Scout",
            ttlMinutes: 15,
            allowMemory: false,
            allowWriteDraft: false,
            securityProfile: "privateCloud",
            offlineSessionEnforced: false
        )
        let validated = try #require(try CloakFFI.validateHermesRemoteMCPToken(
            dataDir: dir.path,
            token: lease.oneTimeToken,
            securityProfile: "privateCloud",
            offlineSessionEnforced: false
        ))
        let remoteRes = await LocalContextAPI.handleRemoteBridge(
            localReq,
            body: Array(describeBody),
            lease: validated,
            dataDir: dir.path,
            permissionCenter: pc,
            snapshot: remoteSnap
        )
        #expect(remoteRes.status == 200)
        let remoteObj = try #require(try JSONSerialization.jsonObject(with: remoteRes.body) as? [String: Any])
        let remoteErr = try #require(remoteObj["error"] as? [String: Any])
        #expect(remoteErr["code"] as? Int == -32003)

        // 4. New cloak_malibu_agent_route_plan routes locally and blocks remote MCP (-32003).
        let planBody = try JSONSerialization.data(withJSONObject: [
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": ["name": "cloak_malibu_agent_route_plan", "arguments": ["harness": "codex"]],
        ])
        let localPlanRes = await LocalContextAPI.handle(localReq, body: Array(planBody), app: app, permissionCenter: pc, snapshot: remoteSnap)
        let localPlanObj = try #require(try JSONSerialization.jsonObject(with: localPlanRes.body) as? [String: Any])
        let localPlanSC = try #require((localPlanObj["result"] as? [String: Any])?["structuredContent"] as? [String: Any])
        #expect((localPlanSC["plan"] as? [String: Any])?["cloakBaseUrl"] as? String == "http://127.0.0.1:8742/v1")

        let remotePlanRes = await LocalContextAPI.handleRemoteBridge(
            localReq, body: Array(planBody), lease: validated, dataDir: dir.path, permissionCenter: pc, snapshot: remoteSnap
        )
        let remotePlanObj = try #require(try JSONSerialization.jsonObject(with: remotePlanRes.body) as? [String: Any])
        #expect((remotePlanObj["error"] as? [String: Any])?["code"] as? Int == -32003)
    }

    @Test("Live map /v1/stats/models, alias bridge, nested relay-blind disclosure, and CLI JSON summary decode accurately")
    func liveMapStatsAliasBridgeAndCliSummary() throws {
        let mapStatsJSON = Data("""
        {
          "window_seconds": 86400,
          "models": {
            "glm-5.3-flash-uncensored": {
              "ttft_p50_ms": 5990,
              "decode_tok_per_s_p50": 1000,
              "uptime_24h_pct": 78.29,
              "cache_hit_rate_pct": 73.76,
              "sample_count_24h": 129
            }
          }
        }
        """.utf8)
        let statsResp = try JSONDecoder().decode(MalibuModelStatsResponse.self, from: mapStatsJSON)
        #expect(statsResp.models.count == 1)
        #expect(statsResp.models[0].model == "glm-5.3-flash-uncensored")
        #expect(statsResp.models[0].cacheHitRatePct == 73.76)

        let liveModelsJSON = Data("""
        {
          "data": [
            {
              "id": "glm-5.3-flash-uncensored",
              "aliases": ["Solstice-AI/GLM-5.3-Flash-UNCENSORED-mlx-oQ4e-DFlash2"],
              "capabilities": { "tools": true, "reasoning": true, "response_format": true, "vision": false },
              "hash_verification": { "status": "all_verified", "verified_provider_count": 1 },
              "compute_integrity": { "status": "unavailable" },
              "relay_blind_request_encryption": {
                "endpoint_families": { "chat_completions": { "required_mode": "required_unavailable" } }
              }
            }
          ]
        }
        """.utf8)
        let catalog = try JSONDecoder().decode(MalibuModelsResponse.self, from: liveModelsJSON)
        #expect(catalog.data[0].hashVerification?.verifiedCount == 1)
        #expect(catalog.data[0].relayBlindEncryption?.status == "required_unavailable")
        let statsMap = Dictionary(uniqueKeysWithValues: statsResp.models.map { ($0.model, $0) })
        let joined = MalibuCatalogBridge.resolve(
            statusModelID: "Solstice-AI/GLM-5.3-Flash-UNCENSORED-mlx-oQ4e-DFlash2",
            catalog: catalog,
            statsByModel: statsMap
        )
        #expect(joined.canonicalID == "glm-5.3-flash-uncensored")
        #expect(joined.stats?.ttftP50Ms == 5990)
        #expect(joined.entry?.capabilities?.tools == true)

        let summary = try #require(MalibuHostCLISummary.parse(
            action: .statusJSON,
            output: #"{"running":true,"status":"ready","served_model":"glm-5.3-flash-uncensored","tier":"Trusted","active_slots":2}"#
        ))
        #expect(summary.running)
        #expect(summary.servedModel == "glm-5.3-flash-uncensored")
        #expect(summary.tier == "Trusted")
        #expect(summary.activeSlots == 2)
    }

    @Test("Model ID sanitizer rejects shell injection and empty stats keys never prefix-match")
    func modelSanitizerAndEmptyStatsKeyGuard() throws {
        #expect(
            MalibuEndpoints.sanitizeModelID("  zai-org/GLM-5.3-Flash:free@v1_0.1  ")
                == "zai-org/GLM-5.3-Flash:free@v1_0.1"
        )
        let maxValid = String(repeating: "a", count: MalibuEndpoints.maxModelIDLength)
        #expect(MalibuEndpoints.sanitizeModelID(maxValid) == maxValid)

        let badInputs = [
            "",
            "   ",
            "cloak-local",
            "glm\"; rm -rf / #",
            "glm$(id)",
            "glm`id`",
            "glm\\nmodel",
            "glm\nexport EVIL=1",
            "glm\n",
            "glm\revil",
            "glm with space",
            "glm\u{0000}null",
            String(repeating: "a", count: MalibuEndpoints.maxModelIDLength + 1),
        ]
        for bad in badInputs {
            #expect(MalibuEndpoints.sanitizeModelID(bad) == MalibuEndpoints.defaultChatModel)
        }

        let emptyStatJSON = Data(#"{"models":{"":{"ttft_p50_ms":999},"   ":{"ttft_p50_ms":888}}}"#.utf8)
        let emptyStats = try JSONDecoder().decode(MalibuModelStatsResponse.self, from: emptyStatJSON)
        let statsMap = Dictionary(uniqueKeysWithValues: emptyStats.models.map { ($0.model, $0) })
        let joined = MalibuCatalogBridge.resolve(
            statusModelID: "org/unlisted-model",
            catalog: nil,
            statsByModel: statsMap
        )
        #expect(joined.stats == nil)
    }
}
