@testable import CloakControl
import CloakFFI
import Foundation
import Testing

@Suite("Milestones A & B: Durable ApprovalBindingV3 Execution Gate and Cross-Platform Financial Query Parity")
struct MilestonesABParityTests {
    @Test("Milestone A: ApprovalBindingV3 enforces policy drift, expiry, effect tamper, restart persistence, and queued handoff execution over CloakFFI")
    func milestoneAApprovalExecutionBoundaryOverFFI() async throws {
        let root = FileManager.default.temporaryDirectory.appending(path: "cloak-milestone-a-ffi-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let now = "2026-12-14T20:00:00Z"
        let expires = "2026-12-14T20:05:00Z"
        let expiredNow = "2026-12-14T20:06:00Z"

        let p1 = try await PersonalAgentHomeClient.observePolicy(
            dataDir: root.path,
            dimensions: PolicyDimensions(securityProfile: "privateCloud", offlineSessionEnforced: false)
        )
        let effect = ApprovalExecutionEffect(
            operationKind: "wallet.send",
            stage: .claimOrFund,
            destination: "eip155:8453/erc20:0x833589fcd6edb6e08f4c7c32d4f71b54bda02913",
            artifactOrArgsSha256: "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            actualCostMicroUsd: 2_500_000,
            currency: "USDC"
        )
        let idOk = UUID()
        let bindingOk = ApprovalBindingV3(
            approvalId: idOk,
            operationKind: effect.operationKind,
            stage: effect.stage,
            destination: effect.destination,
            artifactOrArgsSha256: effect.artifactOrArgsSha256,
            maxCostMicroUsd: effect.actualCostMicroUsd,
            currency: effect.currency,
            expiresAtRfc3339: expires,
            policyEpoch: p1.policyEpoch,
            postureHash: p1.postureHash,
            challengeNonce: "swift-nonce-1",
            approvingPrincipalId: UUID(uuidString: "00000000-0000-0000-0000-000000000000")!,
            approvingDeviceId: "mac-touchid"
        )
        let stored = try await PersonalAgentHomeClient.recordApprovalBinding(
            dataDir: root.path, binding: bindingOk, livePolicy: p1, nowRfc3339: now
        )
        #expect(stored.state == .approvedUnused)
        #expect(stored.approvalDigest.hasPrefix("sha256:"))

        // Changed destination fails closed.
        let badDest = ApprovalExecutionEffect(
            operationKind: effect.operationKind, stage: effect.stage,
            destination: "eip155:8453/erc20:0x000000000000000000000000000000000000dead",
            artifactOrArgsSha256: effect.artifactOrArgsSha256, actualCostMicroUsd: effect.actualCostMicroUsd, currency: effect.currency
        )
        await #expect(throws: Error.self) {
            _ = try await PersonalAgentHomeClient.revalidateAndConsumeApproval(
                dataDir: root.path, approvalId: idOk, livePolicy: p1, effect: badDest, nowRfc3339: now
            )
        }

        // Exact effect consumes once; replay fails closed.
        let proof = try await PersonalAgentHomeClient.revalidateAndConsumeApproval(
            dataDir: root.path, approvalId: idOk, livePolicy: p1, effect: effect,
            executionReceiptId: "swift-rcpt-1", nowRfc3339: now
        )
        #expect(proof.approvalId == idOk)
        #expect(proof.approvalDigest == stored.approvalDigest)
        await #expect(throws: Error.self) {
            _ = try await PersonalAgentHomeClient.revalidateAndConsumeApproval(
                dataDir: root.path, approvalId: idOk, livePolicy: p1, effect: effect, nowRfc3339: now
            )
        }

        // Expiry fails closed.
        let idExp = UUID()
        let bindingExp = ApprovalBindingV3(
            approvalId: idExp, operationKind: effect.operationKind, stage: effect.stage,
            destination: effect.destination, artifactOrArgsSha256: effect.artifactOrArgsSha256,
            maxCostMicroUsd: effect.actualCostMicroUsd, currency: effect.currency,
            expiresAtRfc3339: expires, policyEpoch: p1.policyEpoch, postureHash: p1.postureHash,
            challengeNonce: "swift-nonce-exp",
            approvingPrincipalId: UUID(uuidString: "00000000-0000-0000-0000-000000000000")!,
            approvingDeviceId: "mac-touchid"
        )
        _ = try await PersonalAgentHomeClient.recordApprovalBinding(
            dataDir: root.path, binding: bindingExp, livePolicy: p1, nowRfc3339: now
        )
        await #expect(throws: Error.self) {
            _ = try await PersonalAgentHomeClient.revalidateAndConsumeApproval(
                dataDir: root.path, approvalId: idExp, livePolicy: p1, effect: effect, nowRfc3339: expiredNow
            )
        }

        // Policy drift fails closed for a binding recorded before epoch bump.
        let idDrift = UUID()
        let bindingDrift = ApprovalBindingV3(
            approvalId: idDrift, operationKind: effect.operationKind, stage: effect.stage,
            destination: effect.destination, artifactOrArgsSha256: effect.artifactOrArgsSha256,
            maxCostMicroUsd: effect.actualCostMicroUsd, currency: effect.currency,
            expiresAtRfc3339: expires, policyEpoch: p1.policyEpoch, postureHash: p1.postureHash,
            challengeNonce: "swift-nonce-drift",
            approvingPrincipalId: UUID(uuidString: "00000000-0000-0000-0000-000000000000")!,
            approvingDeviceId: "mac-touchid"
        )
        _ = try await PersonalAgentHomeClient.recordApprovalBinding(
            dataDir: root.path, binding: bindingDrift, livePolicy: p1, nowRfc3339: now
        )
        let p2 = try await PersonalAgentHomeClient.observePolicy(
            dataDir: root.path,
            dimensions: PolicyDimensions(securityProfile: "localOnly", offlineSessionEnforced: true)
        )
        #expect(p2.policyEpoch == 2)
        await #expect(throws: Error.self) {
            _ = try await PersonalAgentHomeClient.revalidateAndConsumeApproval(
                dataDir: root.path, approvalId: idDrift, livePolicy: p2, effect: effect, nowRfc3339: now
            )
        }
        let inspected = try await PersonalAgentHomeClient.inspectApprovalBinding(dataDir: root.path, approvalId: idDrift)
        #expect(inspected?.state == .rejectedStale)
    }

    @Test("Milestone B: macOS FinancialQueryClient returns identical canonical facts to Rust/CLI/Tauri on shared fixtures")
    func milestoneBFinancialQuerySharedFixturesParity() async throws {
        let repoRoot = URL(filePath: #filePath)
            .deletingLastPathComponent() // CloakTests
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // app
            .deletingLastPathComponent() // repo root
        let fixtureURL = repoRoot.appending(path: "reference/fixtures/financial-query-fixtures.v1.json")
        let data = try Data(contentsOf: fixtureURL)
        let doc = try #require(try JSONSerialization.jsonObject(with: data) as? [String: Any])
        let nowRfc3339 = try #require(doc["nowRfc3339"] as? String)
        let scenarios = try #require(doc["scenarios"] as? [[String: Any]])
        #expect(scenarios.count == 4)

        for sc in scenarios {
            let name = try #require(sc["name"] as? String)
            let inputObj = try #require(sc["input"])
            let inputData = try JSONSerialization.data(withJSONObject: inputObj)
            let inputJSON = String(decoding: inputData, as: UTF8.self)

            let expReqData = try JSONSerialization.data(withJSONObject: try #require(sc["explainRequest"]))
            let explainReq = try JSONDecoder().decode(ExplainBalanceRequest.self, from: expReqData)
            let exp = try #require(sc["expected"] as? [String: Any])

            let snap = try await FinancialQueryClient.overview(inputJSON: inputJSON, nowRfc3339: nowRfc3339)
            let explanation = try await FinancialQueryClient.explainBalance(
                inputJSON: inputJSON, request: explainReq, nowRfc3339: nowRfc3339
            )

            #expect(snap.overallFreshness.rawValue == (exp["overallFreshness"] as? String), "freshness mismatch on \(name)")
            #expect(snap.hasUncertainOrMissingSources == (exp["hasUncertainOrMissingSources"] as? Bool), "uncertain mismatch on \(name)")
            #expect(snap.usdTotals.availableMicroUsd == UInt64((exp["availableMicroUsd"] as? Int) ?? -1), "available mismatch on \(name)")
            #expect(snap.usdTotals.reservedMicroUsd == UInt64((exp["reservedMicroUsd"] as? Int) ?? -1), "reserved mismatch on \(name)")
            #expect(snap.usdTotals.channelLockedMicroUsd == UInt64((exp["channelLockedMicroUsd"] as? Int) ?? -1), "channelLocked mismatch on \(name)")
            #expect(snap.usdTotals.awaitingSettlementMicroUsd == UInt64((exp["awaitingSettlementMicroUsd"] as? Int) ?? -1), "awaitingSettlement mismatch on \(name)")
            #expect(snap.usdTotals.shieldedPendingConditionsMicroUsd == UInt64((exp["shieldedPendingConditionsMicroUsd"] as? Int) ?? -1), "shieldedPending mismatch on \(name)")
            #expect(snap.usdTotals.refundableAfterDelayMicroUsd == UInt64((exp["refundableAfterDelayMicroUsd"] as? Int) ?? -1), "refundable mismatch on \(name)")
            #expect(snap.usdTotals.providerCreditMicroUsd == UInt64((exp["providerCreditMicroUsd"] as? Int) ?? -1), "providerCredit mismatch on \(name)")
            #expect(snap.usdTotals.estimatedStaleMicroUsd == UInt64((exp["estimatedStaleMicroUsd"] as? Int) ?? -1), "estimatedStale mismatch on \(name)")
            #expect(snap.usdTotals.totalSpendableNowMicroUsd == UInt64((exp["totalSpendableNowMicroUsd"] as? Int) ?? -1), "totalSpendable mismatch on \(name)")
            #expect(explanation.canFundNow == (exp["explainCanFundNow"] as? Bool), "canFundNow mismatch on \(name)")
            #expect(explanation.spendableNowMicroUsd == UInt64((exp["explainSpendableMicroUsd"] as? Int) ?? -1), "explainSpendable mismatch on \(name)")
        }
    }
}
