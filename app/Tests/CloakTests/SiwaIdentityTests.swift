import CloakChat
import CloakFFI
import Foundation
import Testing

@Suite("SIWA Steps 3–4 Lifecycle, Grants & Approval Model")
struct SiwaIdentityTests {
    @Test("SiwaIdentityBridge round-trips snapshot, lifecycle, Step 4 multi-product grants, and fail-closed refusals")
    func siwaBridgeEndToEndFFI() async throws {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("cloak-siwa-swift-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let emptySnap = try await SiwaIdentityBridge.snapshot(dataDir: dir.path)
        #expect(emptySnap.agents.isEmpty)
        let products = Set(emptySnap.actionCatalog.map(\.product))
        #expect(products == Set(["regents", "techtree", "keyfleet", "patchbay"]))

        let agent = try await SiwaIdentityBridge.createIdentity(dataDir: dir.path, name: "Swift Test Agent")
        #expect(agent.isActive)
        #expect(!agent.isPairedOnRegents)
        #expect(agent.address.hasPrefix("0x") && agent.address.count == 42)
        #expect(agent.custodyLabel.contains("Key managed locally in Cloak sealed vault"))

        // Owner-only pairing action cannot be delegated via grant
        await #expect(throws: CloakFFIError.self) {
            _ = try await SiwaIdentityBridge.createGrant(
                dataDir: dir.path,
                agentId: agent.agentId,
                actions: ["regents_pair_with_code"],
                maxCalls: 5,
                ttlMinutes: 30,
                taskLabel: nil
            )
        }

        // Approve multi-product Step 4 read grant
        let grant = try await SiwaIdentityBridge.createGrant(
            dataDir: dir.path,
            agentId: agent.agentId,
            actions: ["regents_check_in", "techtree_list_projects", "keyfleet_read_profile", "patchbay_read_inbox"],
            maxCalls: 10,
            ttlMinutes: 60,
            taskLabel: "Morning research sweep"
        )
        #expect(grant.isActive())
        #expect(grant.remainingCalls == 10)
        #expect(grant.allowedActions.count == 4)

        // Executing an action outside the grant fails closed with action_not_permitted
        do {
            _ = try await SiwaIdentityBridge.executeAction(
                dataDir: dir.path,
                agentId: agent.agentId,
                grantId: grant.grantId,
                action: "techtree_create_order",
                bodyJson: #"{"kind":"skill_uplift"}"#,
                securityProfile: "privateCloud",
                offlineSessionEnforced: false,
                viaTor: false,
                torSocksProxy: nil
            )
            Issue.record("Expected action_not_permitted refusal")
        } catch let err as CloakFFIError {
            #expect(err.code == "action_not_permitted")
        }

        // Offline session fails closed before signing
        do {
            _ = try await SiwaIdentityBridge.executeAction(
                dataDir: dir.path,
                agentId: agent.agentId,
                grantId: grant.grantId,
                action: "techtree_list_projects",
                securityProfile: "privateCloud",
                offlineSessionEnforced: true,
                viaTor: false,
                torSocksProxy: nil
            )
            Issue.record("Expected offline_session refusal")
        } catch let err as CloakFFIError {
            #expect(err.code == "offline_session")
        }

        // Single grant revocation + pause / resume / permanent revoke
        let revokedGrant = try await SiwaIdentityBridge.revokeGrant(dataDir: dir.path, grantId: grant.grantId)
        #expect(revokedGrant.isRevoked)
        #expect(!revokedGrant.isActive())

        let paused = try await SiwaIdentityBridge.pauseIdentity(dataDir: dir.path, agentId: agent.agentId)
        #expect(paused.isPaused)
        let resumed = try await SiwaIdentityBridge.resumeIdentity(dataDir: dir.path, agentId: agent.agentId)
        #expect(resumed.isActive)
        let revoked = try await SiwaIdentityBridge.revokeIdentity(dataDir: dir.path, agentId: agent.agentId)
        #expect(revoked.isRevoked)

        let finalSnap = try await SiwaIdentityBridge.snapshot(dataDir: dir.path)
        #expect(finalSnap.agents.count == 1)
        #expect(finalSnap.grants.count == 1)
        #expect(!finalSnap.auditEntries.isEmpty)
        #expect(finalSnap.lifecycleEvents.count >= 6)

        let allRows = finalSnap.activityRows(for: agent.agentId, filter: .all)
        let refusalRows = finalSnap.activityRows(for: agent.agentId, filter: .refusals)
        let lifecycleRows = finalSnap.activityRows(for: agent.agentId, filter: .lifecycle)
        #expect(!refusalRows.isEmpty)
        #expect(refusalRows.contains { $0.refusalCode == "action_not_permitted" })
        #expect(lifecycleRows.count >= 6)
        #expect(allRows.count >= refusalRows.count + lifecycleRows.count)
    }

    @Test("SiwaGrantDraft detects consequential writes for Touch ID and builds honest approval summary")
    func grantDraftApprovalSummaryAndBiometricGating() {
        let catalog = [
            SiwaServiceActionInfoDTO(
                id: "techtree_list_projects", code: "techtree_list_projects", product: "techtree", productTitle: "Techtree",
                title: "List delivered projects", method: "GET", path: "/api/v1/techtree/account/projects",
                audience: "regents", consequential: false, requiresBody: false, defaultBodyTemplate: nil,
                summary: "Read delivered projects"
            ),
            SiwaServiceActionInfoDTO(
                id: "patchbay_create_thread", code: "patchbay_create_thread", product: "patchbay", productTitle: "Patchbay",
                title: "Create Patchbay thread", method: "POST", path: "/api/agent/v1/patchbay/forum/threads",
                audience: "regents", consequential: true, requiresBody: true, defaultBodyTemplate: "{}",
                summary: "Post a community thread"
            ),
        ]

        var draft = SiwaGrantDraft(selectedActionCodes: ["techtree_list_projects"], maxCalls: 5, ttlMinutes: 60)
        #expect(draft.canApprove(in: catalog))
        #expect(!draft.hasConsequentialWrites(in: catalog))
        #expect(draft.approvalHeadline(agentName: "Atlas", catalog: catalog) == "Atlas wants to act on Techtree")
        let readLines = draft.approvalSummaryLines(agentName: "Atlas", catalog: catalog)
        #expect(readLines.contains { $0.contains("Allowed reads: List delivered projects") })
        #expect(readLines.contains { $0.contains("Requires another approval") })

        draft.toggle("patchbay_create_thread")
        #expect(draft.hasConsequentialWrites(in: catalog))
        #expect(draft.productTitles(in: catalog) == ["Techtree", "Patchbay"])
        #expect(draft.biometricReason(agentName: "Atlas", catalog: catalog).contains("Create Patchbay thread"))

        draft.selectedActionCodes.removeAll()
        #expect(!draft.canApprove(in: catalog))
    }

    @Test("SiwaHonestyCopy keeps pairing, pause, and revocation boundaries explicit")
    func honestyCopyBoundaries() {
        #expect(SiwaHonestyCopy.pairedBadge == "Paired with a Regents account")
        #expect(SiwaHonestyCopy.pairingNonConsentNote.localizedCaseInsensitiveContains("does not approve"))
        #expect(SiwaHonestyCopy.pauseExplanation.localizedCaseInsensitiveContains("remote"))
        #expect(SiwaHonestyCopy.revokeExplanation.localizedCaseInsensitiveContains("erases"))
    }
}
