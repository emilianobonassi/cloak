import CloakChat
import CloakControl
@testable import CloakDoor
import CloakFFI
import CoreGraphics
import Foundation
import Testing

@Suite("App Platform & Gallery Primitives")
struct AppPlatformTests {
    @Test("AppPostureSupport computes accurate runnability across SecurityProfiles and Offline mode")
    func postureSupportRunnability() {
        #expect(AppPostureSupport.localFirst.isRunnable(profileRaw: SecurityProfile.localOnly.rawValue, offline: true))
        #expect(!AppPostureSupport.torSupported.isRunnable(profileRaw: SecurityProfile.localOnly.rawValue, offline: false))
        #expect(AppPostureSupport.torSupported.isRunnable(profileRaw: SecurityProfile.anonCloud.rawValue, offline: false))
        #expect(!AppPostureSupport.torSupported.isRunnable(profileRaw: SecurityProfile.privateCloud.rawValue, offline: true))

        #expect(!AppPostureSupport.privateCloudOnly.isRunnable(profileRaw: SecurityProfile.anonCloud.rawValue, offline: false))
        #expect(AppPostureSupport.privateCloudOnly.isRunnable(profileRaw: SecurityProfile.privateCloud.rawValue, offline: false))
        #expect(!AppPostureSupport.privateCloudOnly.isRunnable(profileRaw: SecurityProfile.privateCloud.rawValue, offline: true))
    }

    @Test("DeadlineSchedule deduplicates, sorts future dates, drops past dates, and honors cap")
    func deadlineScheduleBoundedAndDeduplicated() {
        let now = Date(timeIntervalSince1970: 1_700_000_000)
        let past = now.addingTimeInterval(-60)
        let t2 = now.addingTimeInterval(120)
        let t1 = now.addingTimeInterval(30)
        let out = DeadlineSchedule.dates(from: [nil, past, t2, t1, t1], now: now)
        #expect(out == [t1, t2])

        let many = (1...400).map { now.addingTimeInterval(Double($0)) }
        #expect(DeadlineSchedule.dates(from: many, now: now).count == DeadlineSchedule.defaultCap)
    }

    @Test("RateLimitGate tracks backoff, clamps Retry-After, and clears cleanly")
    func rateLimitGateBackoff() {
        let t0 = Date(timeIntervalSince1970: 1_700_000_000)
        var gate = RateLimitGate()
        #expect(!gate.isLimited(at: t0))
        gate.apply(retryAfterSeconds: 45, at: t0)
        #expect(gate.isLimited(at: t0.addingTimeInterval(10)))
        #expect(gate.remainingSeconds(at: t0.addingTimeInterval(10)) == 35)
        gate.clearIfExpired(at: t0.addingTimeInterval(46))
        #expect(!gate.isLimited(at: t0.addingTimeInterval(46)))
        #expect(gate.retryAfter == nil)
    }

    @Test("DoorAttributionSummary requires verified TEE evidence and saturates spend/token counters")
    func doorAttributionSummaryHonesty() {
        let empty = DoorAttributionSummary.summarize([])
        #expect(empty.requestCount == 0)
        #expect(empty.modelSummary == "Actual model: Unknown")
        #expect(empty.teeVerifiedCount == 0)

        let prepared = PreparedCloudRequest(
            conversationID: UUID(),
            turnID: UUID(),
            providerName: "OpenRouter",
            modelName: "qwen3.5",
            destination: "openrouter.ai",
            transport: "HTTPS",
            outgoingText: "hi",
            wireMessages: [],
            replacements: [],
            replacementCount: 0,
            includedContext: CloudIncludedContext(priorTurnCount: 0),
            spending: CloudSpendingSummary(method: "API key", detail: "test"),
            rewrittenLocally: false,
            restoresInReply: false
        )

        // Non-TEE cloud receipt and gateway-only signature MUST NOT count as TEE-verified.
        var rClearnet = AgentRequest(sender: .agent, senderName: "Claude Code")
        rClearnet.model = "qwen3.5"
        rClearnet.promptTokens = Int.max - 2
        rClearnet.completionTokens = 10
        rClearnet.chargedMicroUSD = UInt64.max - 5
        rClearnet.sentReceipt = SentCloudReceipt(from: prepared)

        var rGateway = AgentRequest(sender: .agent, senderName: "Codex")
        rGateway.model = "qwen3.5"
        rGateway.promptTokens = 50
        rGateway.completionTokens = Int.max - 1
        rGateway.chargedMicroUSD = 100
        rGateway.sentReceipt = SentCloudReceipt(
            from: prepared,
            nearSignature: NearResponseSignature(status: .verified, kind: .gateway)
        )

        let nonTeeSummary = DoorAttributionSummary.summarize([rClearnet, rGateway])
        #expect(nonTeeSummary.requestCount == 2)
        #expect(nonTeeSummary.modelSummary == "qwen3.5")
        #expect(nonTeeSummary.teeVerifiedCount == 0)
        #expect(nonTeeSummary.totalPromptTokens == Int.max)
        #expect(nonTeeSummary.totalCompletionTokens == Int.max)
        #expect(nonTeeSummary.totalChargedMicroUSD == UInt64.max)

        // Verified provider TEE signature counts cleanly.
        var rTee = AgentRequest(sender: .agent, senderName: "Claude Code")
        rTee.model = "near-tee"
        rTee.sentReceipt = SentCloudReceipt(
            from: prepared,
            nearSignature: NearResponseSignature(status: .verified, kind: .providerTee)
        )
        let teeSummary = DoorAttributionSummary.summarize([rClearnet, rTee])
        #expect(teeSummary.teeVerifiedCount == 1)
    }

    @Test("RegentsCrownGeometry encodes the authentic 13-block 5x3 pixel-grid crown")
    func regentsCrownGeometry() {
        #expect(RegentsCrownGeometry.blocks.count == 13)
        let (rects, rx) = RegentsCrownGeometry.blockRects(in: CGRect(x: 0, y: 0, width: 19, height: 11.4))
        #expect(rects.count == 13)
        #expect(rx >= 0.45)
        let topRowCount = RegentsCrownGeometry.blocks.filter { $0.row == 0 }.count
        #expect(topRowCount == 3)
        for rect in rects {
            #expect(rect.width > 2.5 && rect.height > 2.5)
            #expect(rect.minX >= 0 && rect.maxX <= 19.01)
            #expect(rect.minY >= 0 && rect.maxY <= 11.41)
        }
    }

    @Test("PendingProposalsSnapshotDTO decodes Rust app_platform.pending_proposals payload")
    func pendingProposalsSnapshotDecoding() throws {
        let json = """
        {
          "policyEpoch": 5,
          "postureHash": "sha256:abc",
          "pendingCount": 1,
          "staleCount": 0,
          "countsByDomain": { "taskmarket": 1 },
          "items": [
            {
              "id": "op-1",
              "domainId": "taskmarket",
              "domainTitle": "Taskmarket",
              "sphere": "localWork",
              "tabId": "taskmarket",
              "targetId": "task-42",
              "title": "Claim task #42",
              "exactEffect": "Claim bounty on Base",
              "proposedBy": "Claude Code",
              "status": "pending",
              "createdAt": "2026-12-13T20:00:00Z",
              "costMicroUsd": 1000000
            }
          ]
        }
        """
        let snap = try JSONDecoder().decode(PendingProposalsSnapshotDTO.self, from: Data(json.utf8))
        #expect(snap.policyEpoch == 5)
        #expect(snap.pendingCount == 1)
        #expect(snap.items.first?.domainId == "taskmarket")
        #expect(snap.items.first?.costMicroUsd == 1_000_000)
    }

    @Test("State-machine hardening: fail-closed posture, monotonic RateLimitGate, and finite DeadlineSchedule")
    func stateMachineHardeningRegressions() {
        // SM-2: Unknown or empty SecurityProfile strings MUST fail closed for torSupported.
        #expect(!AppPostureSupport.torSupported.isRunnable(profileRaw: "", offline: false))
        #expect(!AppPostureSupport.torSupported.isRunnable(profileRaw: "unknownMode", offline: false))
        #expect(!AppPostureSupport.torSupported.isRunnable(profileRaw: "LOCALONLY", offline: false))

        // SM-3A/3B: RateLimitGate never shortens active backoff, handles NaN/Inf/0, and never overflows remainingSeconds.
        let t0 = Date(timeIntervalSince1970: 1_700_000_000)
        var gate = RateLimitGate()
        gate.apply(retryAfterSeconds: 120, at: t0)
        gate.apply(retryAfterSeconds: 5, at: t0.addingTimeInterval(10))
        #expect(gate.remainingSeconds(at: t0.addingTimeInterval(10)) == 110)

        var nanGate = RateLimitGate()
        nanGate.apply(retryAfterSeconds: .nan, at: t0)
        #expect(nanGate.remainingSeconds(at: t0) == 60)

        var infGate = RateLimitGate()
        infGate.apply(retryAfterSeconds: .infinity, at: t0)
        #expect(infGate.remainingSeconds(at: t0) == 3600)

        let distantGate = RateLimitGate(retryAfter: .distantFuture)
        #expect(distantGate.remainingSeconds(at: t0) > 0)

        // SM-4: DeadlineSchedule drops Date.distantFuture.
        let sched = DeadlineSchedule.dates(from: [.distantFuture, t0.addingTimeInterval(30)], now: t0)
        #expect(sched == [t0.addingTimeInterval(30)])
    }

    @Test("DomainCatalogDTO and RemoteMCPDomainGrantDTO enforce remoteProposeSafe and round-trip cleanly")
    func domainCatalogAndRemoteGrantRoundTrip() throws {
        let json = """
        {
          "domains": [
            {
              "domainId": "arkhai",
              "displayName": "Arkhai SCM",
              "sphere": "localWork",
              "tabId": "arkhai",
              "postureSupport": "torSupported",
              "toolCount": 5,
              "readToolCount": 4,
              "proposeToolCount": 1,
              "remoteSafe": true,
              "remoteProposeSafe": true
            },
            {
              "domainId": "pearl",
              "displayName": "Pearl Inference",
              "sphere": "localWork",
              "tabId": "pearl",
              "postureSupport": "privateCloudOnly",
              "toolCount": 4,
              "readToolCount": 3,
              "proposeToolCount": 1,
              "remoteSafe": true,
              "remoteProposeSafe": false
            }
          ]
        }
        """
        let catalog = try JSONDecoder().decode(DomainCatalogDTO.self, from: Data(json.utf8))
        #expect(catalog.domains.count == 2)
        #expect(catalog.domains[0].id == "arkhai")
        #expect(catalog.domains[0].allowsRemotePropose)
        #expect(catalog.domains[1].id == "pearl")
        #expect(!catalog.domains[1].allowsRemotePropose)

        let grants: [String: RemoteMCPDomainGrantDTO] = [
            "arkhai": RemoteMCPDomainGrantDTO(read: true, propose: true),
            "pearl": RemoteMCPDomainGrantDTO(read: true, propose: false),
        ]
        let encoded = try JSONEncoder().encode(grants)
        let decoded = try JSONDecoder().decode([String: RemoteMCPDomainGrantDTO].self, from: encoded)
        #expect(decoded == grants)
    }
}
