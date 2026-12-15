@testable import CloakChat
@testable import CloakControl
@testable import CloakDoor
import CloakFFI
@testable import CloakSupervisor
import CryptoKit
import Foundation
import Testing

@Suite("Personal Agent Home Stage 1–2: Canonical 8 Objects, Local AI Auth Fix, and LocalOnly Two-Agent Handoff")
struct PersonalAgentHomeStage12Tests {
    @Test("Canonical 8 CloakControl DTOs strip hard-blocked scopes and round-trip cleanly with Rust cloak-ffi")
    func canonicalEightObjectsAndFFIRoundTrip() async throws {
        let root = FileManager.default.temporaryDirectory.appending(path: "cloak-agent-home-dto-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        // 1. AgentGrant strips hard-blocked scopes on both init and JSON decode.
        let appID = UUID()
        let constructed = AgentGrant(
            principalId: appID,
            scopes: [.readProjects, .readFinancialInfo, .externalPublication, .modifySecurityPosture]
        )
        #expect(constructed.scopes == [.readProjects])

        let poisonedJSON = """
        {
          "grantId": "\(UUID().uuidString)",
          "principalId": "\(appID.uuidString)",
          "scopes": ["readProjects", "modifySecurityPosture", "readFinancialInfo", "externalPublication"],
          "maxSteps": 8,
          "maxConcurrency": 1
        }
        """
        let decodedGrant = try JSONDecoder().decode(AgentGrant.self, from: Data(poisonedJSON.utf8))
        #expect(decodedGrant.scopes == [.readProjects])

        // 2. PolicySnapshot / RuntimePosture monotonic policyEpoch across Rust FFI.
        let p1: RuntimePosture = try await PersonalAgentHomeClient.observePolicy(
            dataDir: root.path,
            dimensions: PolicyDimensions(securityProfile: "localOnly", offlineSessionEnforced: true)
        )
        #expect(p1.policyEpoch == 1)
        #expect(!p1.allowsNetwork(.torRequired))
        #expect(!p1.allowsNetwork(.externalAllowed))
        #expect(!p1.allowsRemoteBridge)
        #expect(p1.hardBlockedScopes.contains(.modifySecurityPosture))

        let p2 = try await PersonalAgentHomeClient.observePolicy(
            dataDir: root.path,
            dimensions: PolicyDimensions(securityProfile: "anonCloud", offlineSessionEnforced: false, torRunning: true)
        )
        #expect(p2.policyEpoch == 2)
        #expect(p2.postureHash != p1.postureHash)
        #expect(p2.allowsNetwork(.torRequired))
        #expect(!p2.allowsNetwork(.externalAllowed))
        #expect(!p2.allowsRemoteBridge)

        // 3. DurableJob + checkpointJSON round-trip through Rust JobJournal via detached FFI.
        let checkpoint = try JSONSerialization.data(withJSONObject: ["cursor": "page-2", "step": 3], options: [.sortedKeys])
        let job = DurableJob(
            principalId: appID,
            opId: "antseed.serving.yield",
            state: .suspendedOnSleep,
            checkpointJSON: checkpoint
        )
        let saved = try await PersonalAgentHomeClient.upsertJob(dataDir: root.path, job: job)
        #expect(saved.jobId == job.jobId)
        #expect(saved.state == .suspendedOnSleep)
        let savedCheckpoint = try #require(saved.checkpointJSON)
        let parsedCheckpoint = try #require(try JSONSerialization.jsonObject(with: savedCheckpoint) as? [String: Any])
        #expect(parsedCheckpoint["cursor"] as? String == "page-2")
        #expect(parsedCheckpoint["step"] as? Int == 3)
        let listed = try await PersonalAgentHomeClient.listJobs(dataDir: root.path)
        #expect(listed.contains { $0.jobId == job.jobId })
    }

    @Test("Stage 1: Door enforces PermissionCenter on Local AI MCP tools and hard-blocks /v1/context/posture")
    @MainActor
    func stage1DoorClosesLocalAIMcpBypassAndBlocksPostureMutation() async throws {
        let root = FileManager.default.temporaryDirectory.appending(path: "cloak-stage1-door-\(UUID().uuidString)")
        let permDir = root.appending(path: "permissions", directoryHint: .isDirectory)
        let walletDir = root.appending(path: "wallet", directoryHint: .isDirectory)
        let agentsFile = root.appending(path: "agents")
        try FileManager.default.createDirectory(at: walletDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let sealingKey = SymmetricKey(size: .bits256)
        let permCenter = PermissionCenter(folder: permDir)
        let snapshot = LocalContextSnapshot(
            taskmarketDataDir: root.path,
            taskmarketSecurityProfile: "localOnly",
            offlineSessionEnforced: true
        )
        let parts = Door.Parts(
            reword: { texts throws(RewriteStop) in texts },
            queue: PayQueue { _, _ in throw POSIXError(.EIO) },
            exchange: { _, _ in throw POSIXError(.EIO) },
            wallet: { nil },
            key: { Data() },
            sealing: { sealingKey },
            macRoute: { .local },
            routeAllowed: { $0 == .local ? nil : "Cloud blocked" },
            contextProvider: { _ in snapshot }
        )
        let door = Door(file: agentsFile, wallet: walletDir, parts: parts, permissionCenter: permCenter, port: { 0 })
        await door.open()
        defer { Task { await door.close() } }

        let apiKey = try #require(await door.add("Claude Code"))
        let app = try #require(door.apps.first { $0.name == "Claude Code" })

        // 1. /v1/context/posture is permanently hard-blocked (403) and cannot be granted.
        let attempted = permCenter.grant(appID: app.id, appName: app.name, scopes: [.modifySecurityPosture], duration: .untilRevoked)
        #expect(attempted.scopes.isEmpty)
        let postureResp = try await cloakTestSendHTTP(method: "POST", url: "\(door.contextBaseURL)/posture", apiKey: apiKey, body: Data("{}".utf8))
        #expect(postureResp.status == 403)

        // 2. Local AI MCP tool MUST fail closed (-32003) before PermissionCenter authorization!
        let ungrantedRes = try await cloakTestSendHTTP(
            method: "POST",
            url: door.contextMCPURL,
            apiKey: apiKey,
            body: try JSONSerialization.data(withJSONObject: [
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": ["name": "cloak_models_matrix", "arguments": ["platform": "macos", "ramGib": 16]],
            ])
        )
        let ungrantedJSON = try #require(try JSONSerialization.jsonObject(with: ungrantedRes.data) as? [String: Any])
        #expect((ungrantedJSON["error"] as? [String: Any])?["code"] as? Int == -32003)

        // 3. Granting .readProjects authorizes read-only cloak_models_matrix AND appends an audit entry,
        //    while mutating cloak_routines_manage(upsert) STILL fails closed until .writeDrafts is granted!
        permCenter.grant(appID: app.id, appName: app.name, scopes: [.readProjects], purpose: "Inspect model matrix", duration: .oneHour)
        let grantedRes = try await cloakTestSendHTTP(
            method: "POST",
            url: door.contextMCPURL,
            apiKey: apiKey,
            body: try JSONSerialization.data(withJSONObject: [
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": ["name": "cloak_models_matrix", "arguments": ["platform": "macos", "ramGib": 16]],
            ])
        )
        let grantedJSON = try #require(try JSONSerialization.jsonObject(with: grantedRes.data) as? [String: Any])
        #expect(grantedJSON["error"] == nil)
        #expect((grantedJSON["result"] as? [String: Any])?["isError"] as? Bool == false)
        #expect(permCenter.auditLog.contains { $0.endpoint == "mcp:cloak_models_matrix" })

        let prepDenied = try await cloakTestSendHTTP(
            method: "POST",
            url: door.contextMCPURL,
            apiKey: apiKey,
            body: try JSONSerialization.data(withJSONObject: [
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": ["name": "cloak_routines_manage", "arguments": ["action": "upsert", "routine": ["id": "r1", "title": "Nightly"]]],
            ])
        )
        let prepDeniedJSON = try #require(try JSONSerialization.jsonObject(with: prepDenied.data) as? [String: Any])
        #expect((prepDeniedJSON["error"] as? [String: Any])?["code"] as? Int == -32003)
    }

    @Test("Stage 2: LocalOnly two-agent verified handoff demo (Claude Code -> Owner Approval -> Codex) + tamper fail-closed")
    @MainActor
    func stage2LocalOnlyTwoAgentHandoffDemoEndToEnd() async throws {
        let root = FileManager.default.temporaryDirectory.appending(path: "cloak-stage2-handoff-\(UUID().uuidString)")
        let repoDir = root.appending(path: "Workspace", directoryHint: .isDirectory)
        let permDir = root.appending(path: "permissions", directoryHint: .isDirectory)
        let walletDir = root.appending(path: "wallet", directoryHint: .isDirectory)
        let agentsFile = root.appending(path: "agents")
        try FileManager.default.createDirectory(at: repoDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: walletDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        // Owner sets up a LocalOnly Project Context Pack.
        let policy = try await PersonalAgentHomeClient.observePolicy(
            dataDir: root.path,
            dimensions: PolicyDimensions(securityProfile: "localOnly", offlineSessionEnforced: true)
        )
        let pack = try await PersonalAgentHomeClient.upsertPack(
            dataDir: root.path,
            pack: ProjectContextPack(
                name: "LocalOnly Handoff Demo",
                approvedFolders: [repoDir.path],
                privateTerms: ["ConfidentialPartnerAlpha"],
                localNotes: "Strict zero-network collaboration between Claude Code and Codex."
            )
        )

        let sealingKey = SymmetricKey(size: .bits256)
        let permCenter = PermissionCenter(folder: permDir)
        let snapshot = LocalContextSnapshot(
            approvedFolders: [repoDir.path],
            taskmarketDataDir: root.path,
            taskmarketSecurityProfile: "localOnly",
            offlineSessionEnforced: true
        )
        let parts = Door.Parts(
            reword: { texts throws(RewriteStop) in texts },
            queue: PayQueue { _, _ in throw POSIXError(.EIO) },
            exchange: { _, _ in throw POSIXError(.EIO) },
            wallet: { nil },
            key: { Data() },
            sealing: { sealingKey },
            macRoute: { .local },
            routeAllowed: { $0 == .local ? nil : "Cloud blocked" },
            contextProvider: { _ in snapshot }
        )
        let door = Door(file: agentsFile, wallet: walletDir, parts: parts, permissionCenter: permCenter, port: { 0 })
        await door.open()
        defer { Task { await door.close() } }

        let claudeKey = try #require(await door.add("Claude Code"))
        let codexKey = try #require(await door.add("Codex"))
        let claudeApp = try #require(door.apps.first { $0.name == "Claude Code" })
        let codexApp = try #require(door.apps.first { $0.name == "Codex" })

        // 1. Agent #1 (Claude Code) requires .writeDrafts before rehearsing a handoff.
        let handoffTitle = "API Audit Notes"
        let handoffContent = "# Findings\n- Reviewed ConfidentialPartnerAlpha boundary.\n- Ready for Codex tests.\n"
        let rehearseBody = try JSONSerialization.data(withJSONObject: [
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": [
                "name": "cloak_pack_rehearse_handoff",
                "arguments": [
                    "projectId": pack.projectId.uuidString,
                    "title": handoffTitle,
                    "content": handoffContent,
                ],
            ],
        ])
        let deniedRehearse = try await cloakTestSendHTTP(method: "POST", url: door.contextMCPURL, apiKey: claudeKey, body: rehearseBody)
        let deniedRehearseJSON = try #require(try JSONSerialization.jsonObject(with: deniedRehearse.data) as? [String: Any])
        #expect((deniedRehearseJSON["error"] as? [String: Any])?["code"] as? Int == -32003)

        // Grant Claude Code .writeDrafts and rehearse via live Door MCP.
        permCenter.grant(appID: claudeApp.id, appName: claudeApp.name, scopes: [.writeDrafts], purpose: "Rehearse handoff", duration: .oneHour)
        let rehearseRes = try await cloakTestSendHTTP(method: "POST", url: door.contextMCPURL, apiKey: claudeKey, body: rehearseBody)
        let rehearseRoot = try #require(try JSONSerialization.jsonObject(with: rehearseRes.data) as? [String: Any])
        let rehearseSC = try #require((rehearseRoot["result"] as? [String: Any])?["structuredContent"] as? [String: Any])
        let propDict = try #require(rehearseSC["proposal"] as? [String: Any])
        let proposalIDStr = try #require(propDict["proposalId"] as? String)
        let proposalID = try #require(UUID(uuidString: proposalIDStr))
        let proposalHash = try #require(propDict["proposalHash"] as? String)
        #expect(propDict["redactedTermCount"] as? Int == 1)

        // 2. Owner approves exact epoch + hash via CloakControl detached FFI client.
        let owner = AgentPrincipal(kind: .owner, label: "Sean (Owner)")
        let claudePrincipal = AgentPrincipal(principalId: claudeApp.id, kind: .localApp, label: claudeApp.name, harnessId: "claude-code")
        let commit = try await PersonalAgentHomeClient.commitHandoff(HandoffCommitRequest(
            dataDir: root.path,
            proposalId: proposalID,
            expectedProposalHash: proposalHash,
            approver: owner,
            proposer: claudePrincipal,
            livePolicy: policy,
            title: handoffTitle,
            content: handoffContent
        ))
        #expect(commit.job.state == .completed)
        #expect(!commit.receipt.signatureB64.isEmpty)

        // 3. Agent #2 (Codex) gets .readProjects and reads verified handoff via live Door MCP!
        permCenter.grant(appID: codexApp.id, appName: codexApp.name, scopes: [.readProjects], purpose: "Read verified handoff", duration: .oneHour)
        let getPackBody = try JSONSerialization.data(withJSONObject: [
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": [
                "name": "cloak_pack_get",
                "arguments": ["projectId": pack.projectId.uuidString, "includeLatestHandoff": true],
            ],
        ])
        let codexRes = try await cloakTestSendHTTP(method: "POST", url: door.contextMCPURL, apiKey: codexKey, body: getPackBody)
        let codexRoot = try #require(try JSONSerialization.jsonObject(with: codexRes.data) as? [String: Any])
        let codexSC = try #require((codexRoot["result"] as? [String: Any])?["structuredContent"] as? [String: Any])
        let latest = try #require(codexSC["latestHandoff"] as? [String: Any])
        #expect(latest["verifiedSha256"] as? String == commit.artifact.sha256)
        #expect((latest["content"] as? String)?.contains("Ready for Codex tests") == true)

        // 4. Out-of-band disk tamper causes Codex's MCP read to FAIL CLOSED (-32003)!
        let handoffPath = root
            .appending(path: "agent-home")
            .appending(path: "packs")
            .appending(path: pack.projectId.uuidString.lowercased())
            .appending(path: "handoffs")
            .appending(path: commit.artifact.fileName)
        try "TAMPERED BY EXTERNAL PROCESS".write(to: handoffPath, atomically: true, encoding: .utf8)

        let tamperedRes = try await cloakTestSendHTTP(method: "POST", url: door.contextMCPURL, apiKey: codexKey, body: getPackBody)
        let tamperedRoot = try #require(try JSONSerialization.jsonObject(with: tamperedRes.data) as? [String: Any])
        let errObj = try #require(tamperedRoot["error"] as? [String: Any])
        #expect(errObj["code"] as? Int == -32003)
    }

    @Test("Stage 3: Proposals Inbox staged-draft inspection, owner approve/deny, receipt verification & app_platform queue")
    @MainActor
    func stage3ProposalsInboxStagedApproveDenyAndReceipts() async throws {
        let root = FileManager.default.temporaryDirectory.appending(path: "cloak-stage3-inbox-\(UUID().uuidString)")
        let repoDir = root.appending(path: "Repo", directoryHint: .isDirectory)
        let permDir = root.appending(path: "permissions", directoryHint: .isDirectory)
        let walletDir = root.appending(path: "wallet", directoryHint: .isDirectory)
        let agentsFile = root.appending(path: "agents")
        try FileManager.default.createDirectory(at: repoDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: walletDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let policy = try await PersonalAgentHomeClient.observePolicy(
            dataDir: root.path,
            dimensions: PolicyDimensions(securityProfile: "localOnly", offlineSessionEnforced: true)
        )
        let pack = try await PersonalAgentHomeClient.upsertPack(
            dataDir: root.path,
            pack: ProjectContextPack(name: "Stage 3 Pack", approvedFolders: [repoDir.path], privateTerms: ["SecretTag9"])
        )

        let sealingKey = SymmetricKey(size: .bits256)
        let permCenter = PermissionCenter(folder: permDir)
        let snapshot = LocalContextSnapshot(
            approvedFolders: [repoDir.path],
            taskmarketDataDir: root.path,
            taskmarketSecurityProfile: "localOnly",
            offlineSessionEnforced: true
        )
        let parts = Door.Parts(
            reword: { texts throws(RewriteStop) in texts },
            queue: PayQueue { _, _ in throw POSIXError(.EIO) },
            exchange: { _, _ in throw POSIXError(.EIO) },
            wallet: { nil },
            key: { Data() },
            sealing: { sealingKey },
            macRoute: { .local },
            routeAllowed: { $0 == .local ? nil : "Cloud blocked" },
            contextProvider: { _ in snapshot }
        )
        let door = Door(file: agentsFile, wallet: walletDir, parts: parts, permissionCenter: permCenter, port: { 0 })
        await door.open()
        defer { Task { await door.close() } }

        let claudeKey = try #require(await door.add("Claude Code"))
        let claudeApp = try #require(door.apps.first { $0.name == "Claude Code" })
        permCenter.grant(appID: claudeApp.id, appName: claudeApp.name, scopes: [.writeDrafts], duration: .oneHour)

        // Agent rehearses handoff over live MCP -> staged draft stored & surfaced in listProposals + app_platform.pending_proposals.
        let rehearseBody = try JSONSerialization.data(withJSONObject: [
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": [
                "name": "cloak_pack_rehearse_handoff",
                "arguments": [
                    "projectId": pack.projectId.uuidString,
                    "title": "Stage 3 Handoff",
                    "content": "# Handoff\nContains SecretTag9 note for owner review.",
                ],
            ],
        ])
        _ = try await cloakTestSendHTTP(method: "POST", url: door.contextMCPURL, apiKey: claudeKey, body: rehearseBody)

        let proposals = try await PersonalAgentHomeClient.listProposals(dataDir: root.path)
        let prop = try #require(proposals.first)
        #expect(prop.status == .pending)
        #expect(prop.redactedTermCount == 1)

        // Verify staged draft preview directly through CloakControl FFI facade.
        let preview = try await PersonalAgentHomeClient.inspectStagedHandoff(dataDir: root.path, proposalId: prop.proposalId)
        #expect(preview.verified)
        #expect(preview.title == "Stage 3 Handoff")
        #expect(preview.content.contains("SecretTag9"))

        // Approve directly from staged draft without caller re-supplying content bytes!
        let owner = AgentPrincipal(kind: .owner, label: "Sean (Owner)")
        let committed = try await PersonalAgentHomeClient.approveStagedHandoff(StagedHandoffApproveRequest(
            dataDir: root.path,
            proposalId: prop.proposalId,
            expectedProposalHash: prop.proposalHash,
            approver: owner,
            livePolicy: policy
        ))
        #expect(committed.job.state == .completed)

        // Verify readVerifiedHandoff and Ed25519 listReceipts round-trip cleanly.
        let readBack = try await PersonalAgentHomeClient.readVerifiedHandoff(
            dataDir: root.path,
            projectId: pack.projectId,
            artifactId: committed.artifact.artifactId
        )
        #expect(readBack.verifiedSha256 == committed.artifact.sha256)
        let receipts = try await PersonalAgentHomeClient.listReceipts(dataDir: root.path, limit: 10)
        #expect(receipts.contains { $0.receipt.payload.receiptId == committed.receipt.payload.receiptId && $0.verified })

        // Rehearse a second handoff and deny it cleanly.
        _ = try await cloakTestSendHTTP(method: "POST", url: door.contextMCPURL, apiKey: claudeKey, body: rehearseBody)
        let second = try #require(try await PersonalAgentHomeClient.listProposals(dataDir: root.path).first { $0.status == .pending })
        let denied = try await PersonalAgentHomeClient.denyProposal(
            dataDir: root.path,
            proposalId: second.proposalId,
            approver: owner,
            reason: "Superseded"
        )
        #expect(denied.status == .rejected)

        // Pack listing & deletion.
        #expect(try await PersonalAgentHomeClient.listPacks(dataDir: root.path).count == 1)
        #expect(try await PersonalAgentHomeClient.deletePack(dataDir: root.path, projectId: pack.projectId))
        #expect(try await PersonalAgentHomeClient.listPacks(dataDir: root.path).isEmpty)
    }

    @Test("Tier A-3 + B-4: macOS cloak-ffi SIWA grant proposal list, JCS hash/epoch enforcement, approve, and deny round-trip")
    func siwaGrantProposalFFIApprovalAndDenyRoundTrip() async throws {
        let root = FileManager.default.temporaryDirectory.appending(path: "cloak-siwa-prop-ffi-\(UUID().uuidString)")
        let siwaDir = root.appending(path: "siwa")
        try FileManager.default.createDirectory(at: siwaDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let policy = try await PersonalAgentHomeClient.observePolicy(
            dataDir: root.path,
            dimensions: PolicyDimensions(securityProfile: "localOnly", offlineSessionEnforced: false)
        )
        #expect(policy.policyEpoch == 1)

        let agentId = UUID().uuidString.lowercased()
        let prop1Id = UUID().uuidString.lowercased()
        let prop2Id = UUID().uuidString.lowercased()
        func jcsHash(proposalId: String) -> String {
            let jcs = #"{"agentId":"\#(agentId)","allowedActions":["regents_check_in"],"allowedOrigins":["https://regents.sh"],"authenticatedCaller":{"kind":"nativeChat"},"maxCalls":3,"policyEpoch":1,"proposalId":"\#(proposalId)","serviceAudience":"regents","taskLabel":null,"ttlMinutes":30}"#
            return "sha256:" + SHA256.hash(data: Data(jcs.utf8)).map { String(format: "%02x", $0) }.joined()
        }
        let hash1 = jcsHash(proposalId: prop1Id)
        let hash2 = jcsHash(proposalId: prop2Id)
        let stateJSON = """
        {
          "version": 1,
          "agents": [{
            "agentId": "\(agentId)", "name": "macOS SIWA Bot", "custody": "localSealedVault",
            "custodyLabel": "Key managed locally in Cloak sealed vault",
            "secretBacking": "localKeyFile", "chainId": 8453,
            "address": "0x1111111111111111111111111111111111111111",
            "subject": "eip155:8453:0x1111111111111111111111111111111111111111",
            "status": "active", "pairings": [],
            "createdAt": "2026-12-14T20:00:00Z", "updatedAt": "2026-12-14T20:00:00Z"
          }],
          "grants": [],
          "grantProposals": [
            {
              "proposalId": "\(prop1Id)", "agentId": "\(agentId)", "agentName": "macOS SIWA Bot",
              "authenticatedCaller": {"kind": "nativeChat"}, "serviceAudience": "regents",
              "allowedOrigins": ["https://regents.sh"], "allowedActions": ["regents_check_in"],
              "maxCalls": 3, "ttlMinutes": 30, "taskLabel": null, "policyEpoch": 1,
              "proposalHash": "\(hash1)", "status": "pending", "createdAt": "2026-12-14T20:00:00Z"
            },
            {
              "proposalId": "\(prop2Id)", "agentId": "\(agentId)", "agentName": "macOS SIWA Bot",
              "authenticatedCaller": {"kind": "nativeChat"}, "serviceAudience": "regents",
              "allowedOrigins": ["https://regents.sh"], "allowedActions": ["regents_check_in"],
              "maxCalls": 3, "ttlMinutes": 30, "taskLabel": null, "policyEpoch": 1,
              "proposalHash": "\(hash2)", "status": "pending", "createdAt": "2026-12-14T20:01:00Z"
            }
          ],
          "receipts": []
        }
        """
        try Data(stateJSON.utf8).write(to: siwaDir.appending(path: "state.json"))

        let listed = try await PersonalAgentHomeClient.listSiwaGrantProposals(dataDir: root.path)
        #expect(listed.count == 2)

        // Wrong hash and epoch drift both fail closed across FFI.
        let pid1 = try #require(UUID(uuidString: prop1Id))
        await #expect(throws: Error.self) {
            _ = try await PersonalAgentHomeClient.approveSiwaGrantProposal(
                dataDir: root.path, proposalId: pid1, expectedProposalHash: "sha256:bad", livePolicyEpoch: 1, expectedPolicyEpoch: 1
            )
        }
        await #expect(throws: Error.self) {
            _ = try await PersonalAgentHomeClient.approveSiwaGrantProposal(
                dataDir: root.path, proposalId: pid1, expectedProposalHash: hash1, livePolicyEpoch: 2, expectedPolicyEpoch: 1
            )
        }

        // Exact hash + epoch approves cleanly and mints a live grant.
        let approved = try await PersonalAgentHomeClient.approveSiwaGrantProposal(
            dataDir: root.path, proposalId: pid1, expectedProposalHash: hash1, livePolicyEpoch: 1, expectedPolicyEpoch: 1
        )
        #expect(approved.proposal.status == .approved)
        #expect(approved.proposal.approvedGrantId == approved.grant.grantId)
        #expect(approved.grant.maxCalls == 3)

        // PolicyEpoch == 0 or omitted expectedPolicyEpoch is rejected fail-closed with policy_epoch_drift on pending pid2.
        let pid2 = try #require(UUID(uuidString: prop2Id))
        for (liveEpoch, expectedEpoch) in [(UInt64(0), Optional(UInt64(0))), (UInt64(1), Optional(UInt64(0))), (UInt64(1), nil)] {
            do {
                _ = try await PersonalAgentHomeClient.approveSiwaGrantProposal(
                    dataDir: root.path, proposalId: pid2, expectedProposalHash: hash2,
                    livePolicyEpoch: liveEpoch, expectedPolicyEpoch: expectedEpoch
                )
                Issue.record("Expected policy_epoch_drift for live=\(liveEpoch), expected=\(String(describing: expectedEpoch))")
            } catch let ffiErr as CloakFFIError {
                #expect(ffiErr.code == "policy_epoch_drift")
            }
        }

        // Deny transitions the second proposal to denied.
        let denied = try await PersonalAgentHomeClient.denySiwaGrantProposal(dataDir: root.path, proposalId: pid2, reason: "Not needed")
        #expect(denied.status == .denied)
        #expect(denied.denialReason == "Not needed")
    }

    @MainActor
    @Test("State-machine hardening: terminal jobs refuse requestStopJob and legacy pre-V3 handoffs upgrade over FFI")
    func terminalJobStopGuardAndLegacyHandoffUpgradeFFI() async throws {
        let root = FileManager.default.temporaryDirectory.appending(path: "cloak-sm-hardening-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let policy = try await PersonalAgentHomeClient.observePolicy(
            dataDir: root.path,
            dimensions: PolicyDimensions(securityProfile: "localOnly", offlineSessionEnforced: false)
        )
        let principal = AgentPrincipal(kind: .owner, label: "Sean")
        let running = try await PersonalAgentHomeClient.upsertJob(
            dataDir: root.path,
            job: DurableJob(principalId: principal.principalId, opId: "test.stop.guard", state: .running)
        )
        let stopReq = try await PersonalAgentHomeClient.requestStopJob(dataDir: root.path, jobId: running.jobId)
        #expect(stopReq.state == .stopRequested)
        let stopped = try await PersonalAgentHomeClient.confirmStopJob(dataDir: root.path, jobId: running.jobId)
        #expect(stopped.state == .stopped)
        // Terminal stopped job must reject further requestStopJob calls without mutating state.
        await #expect(throws: Error.self) {
            _ = try await PersonalAgentHomeClient.requestStopJob(dataDir: root.path, jobId: running.jobId)
        }
        let jobsAfter = try await PersonalAgentHomeClient.listJobs(dataDir: root.path)
        #expect(jobsAfter.first(where: { $0.jobId == running.jobId })?.state == .stopped)

        // Create a pack, stage a handoff via live MCP, strip approvalBindingV3 to simulate pre-V3 legacy draft, and upgrade via FFI.
        let repoDir = root.appending(path: "repo")
        let walletDir = root.appending(path: "wallet")
        let permDir = root.appending(path: "perms")
        let agentsFile = root.appending(path: "agents")
        try FileManager.default.createDirectory(at: repoDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: walletDir, withIntermediateDirectories: true)
        let pack = try await PersonalAgentHomeClient.upsertPack(
            dataDir: root.path,
            pack: ProjectContextPack(name: "Legacy Upgrade Pack", approvedFolders: [repoDir.path], localNotes: "Test")
        )
        let sealingKey = SymmetricKey(size: .bits256)
        let permCenter = PermissionCenter(folder: permDir)
        let snapshot = LocalContextSnapshot(
            approvedFolders: [repoDir.path],
            taskmarketDataDir: root.path,
            taskmarketSecurityProfile: "localOnly",
            offlineSessionEnforced: false
        )
        let parts = Door.Parts(
            reword: { texts throws(RewriteStop) in texts },
            queue: PayQueue { _, _ in throw POSIXError(.EIO) },
            exchange: { _, _ in throw POSIXError(.EIO) },
            wallet: { nil },
            key: { Data() },
            sealing: { sealingKey },
            macRoute: { .local },
            routeAllowed: { $0 == .local ? nil : "Cloud blocked" },
            contextProvider: { _ in snapshot }
        )
        let door = Door(file: agentsFile, wallet: walletDir, parts: parts, permissionCenter: permCenter, port: { 0 })
        await door.open()
        defer { Task { await door.close() } }
        let claudeKey = try #require(await door.add("Claude Code"))
        let claudeApp = try #require(door.apps.first { $0.name == "Claude Code" })
        permCenter.grant(appID: claudeApp.id, appName: claudeApp.name, scopes: [.writeDrafts], duration: .oneHour)
        let rehearseBody = try JSONSerialization.data(withJSONObject: [
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": ["name": "cloak_pack_rehearse_handoff", "arguments": [
                "projectId": pack.projectId.uuidString, "title": "Legacy Note", "content": "Preserve me."
            ]]
        ])
        _ = try await cloakTestSendHTTP(method: "POST", url: door.contextMCPURL, apiKey: claudeKey, body: rehearseBody)
        let staged = try #require(try await PersonalAgentHomeClient.listProposals(dataDir: root.path).first)
        #expect(staged.approvalBindingV3 != nil)

        let packsURL = root.appending(path: "agent-home/packs.json")
        var packsJSON = try #require(try JSONSerialization.jsonObject(with: Data(contentsOf: packsURL)) as? [String: Any])
        var propArray = try #require(packsJSON["proposals"] as? [[String: Any]])
        propArray[0].removeValue(forKey: "approvalBindingV3")
        packsJSON["proposals"] = propArray
        try JSONSerialization.data(withJSONObject: packsJSON, options: [.prettyPrinted]).write(to: packsURL)

        let upgraded = try await PersonalAgentHomeClient.upgradeLegacyHandoffProposal(
            dataDir: root.path, proposalId: staged.proposalId, livePolicy: policy
        )
        #expect(upgraded.proposalId != staged.proposalId)
        #expect(upgraded.status == .pending)
        #expect(upgraded.approvalBindingV3 != nil)
        let allProps = try await PersonalAgentHomeClient.listProposals(dataDir: root.path)
        #expect(allProps.first(where: { $0.proposalId == staged.proposalId })?.status == .stale)
        // Replaying upgrade on the same legacy proposal_id must fail and must not mint duplicate pending proposals.
        await #expect(throws: Error.self) {
            _ = try await PersonalAgentHomeClient.upgradeLegacyHandoffProposal(
                dataDir: root.path, proposalId: staged.proposalId, livePolicy: policy
            )
        }
        let afterReplay = try await PersonalAgentHomeClient.listProposals(dataDir: root.path)
        #expect(afterReplay.filter { $0.status == .pending }.count == 1)
    }
}
