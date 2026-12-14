import CloakControl
import CloakFFI
import CloakSupervisor
import Foundation
import Observation

struct ArkhaiNetworkPostureDTO: Codable, Equatable, Sendable { let summary: String }

struct HardwareTruthReportDTO: Codable, Equatable, Sendable {
    let passed: Bool
    let promisedGpu: String
    let promisedCount: UInt32
    let promisedMinVramGb: UInt32
    let deliveredGpu: String
    let deliveredCount: UInt32
    let deliveredVramGb: UInt32
    let eccEnabled: Bool?
    let nvlinkGbps: UInt32?
    let tflops: UInt32?
    let failureReasons: [String]
}

struct DealReceiptDTO: Codable, Equatable, Sendable {
    let receiptSha256: String
    let shareableMarkdown: String
}

struct AlkahestDealDTO: Codable, Equatable, Sendable, Identifiable {
    let dealId: String
    let reference: String
    let gpu: String
    let gpuCount: UInt32
    let hours: UInt32
    let totalCents: UInt64
    let capU256Hex: String
    let reclaimDeadlineUtc: String
    let approvalDigestA: String
    let approvalDigestB: String
    let maxExposureAfterReclaimCents: UInt64
    let arbiterKind: String
    let stage: String
    let stepAApprovedAtUtc: String?
    let hardwareReport: HardwareTruthReportDTO?
    let receipt: DealReceiptDTO?
    let proposalSource: String?
    var id: String { dealId }
}

struct AgentDealProposalDTO: Codable, Equatable, Sendable, Identifiable {
    let proposalId: String
    let callerLabel: String
    let isRemote: Bool
    let reference: String
    let gpu: String
    let gpuCount: UInt32
    let hours: UInt32
    let totalCents: UInt64
    let rationale: String
    let status: String
    var id: String { proposalId }
}

struct ArkhaiSnapshotDTO: Codable, Equatable, Sendable {
    let posture: ArkhaiNetworkPostureDTO
    let activeDealCount: Int
    let reclaimableDealCount: Int
    let pendingProposalCount: Int
    let deals: [AlkahestDealDTO]
    let proposals: [AgentDealProposalDTO]
}

struct QuoteExtractionResultDTO: Codable, Equatable, Sendable {
    let canonicalQuotesText: String
    let scrubbedCount: Int
    let disclosureBlocked: Bool
    let disclosureFindings: [String]
    let injectionFlagged: Bool
    let injectionReasons: [String]
}

struct RailScoreCardDTO: Codable, Equatable, Sendable, Identifiable {
    let rail: String
    let title: String
    let eligible: Bool
    let recommended: Bool
    let estimatedTotalCents: UInt64
    let privacyPosture: String
    let summary: String
    let blockReason: String?
    var id: String { rail }
}

struct ComputeRouteRecommendationDTO: Codable, Equatable, Sendable {
    let recommendedRail: String
    let headline: String
    let rationale: String
    let rails: [RailScoreCardDTO]
}

struct EphemeralNodeSpecDTO: Codable, Equatable, Sendable {
    let engine: String
    let transport: String
    let leaseExpiresUtc: String
    let allowed: Bool
    let blockReason: String?
    let launchCommand: String
}

struct ShieldedFundingPlanDTO: Codable, Equatable, Sendable {
    let exactU256Hex: String
    let privacyRail: String
    let ephemeralBuyerNote: String
}

struct BountyMarginReportDTO: Codable, Equatable, Sendable {
    let withinSafeMargin: Bool
    let rationale: String
}

@MainActor
@Observable
final class ArkhaiStore {
    let settings: AppSettings
    let supervisor: Supervisor?

    var snapshot: ArkhaiSnapshotDTO?
    var routeRecommendation: ComputeRouteRecommendationDTO?
    var lastExtraction: QuoteExtractionResultDTO?
    var ephemeralNodeSpec: EphemeralNodeSpecDTO?
    var ephemeralSpecDealId: String?
    var shieldedFundingPlan: ShieldedFundingPlanDTO?
    var fundingPlanDealId: String?
    var bountyMargin: BountyMarginReportDTO?
    var signingDeal: AlkahestDealDTO?
    var statusMessage: String?
    var errorMessage: String?
    var isBusy = false
    private var activeTasks = 0

    init(settings: AppSettings, supervisor: Supervisor? = nil) {
        self.settings = settings
        self.supervisor = supervisor
    }

    private func call<R: Decodable & Sendable>(_ op: String, extra: [String: Any] = [:]) async throws -> R {
        var params: [String: Any] = [
            "dataDir": Launch.layout.support.path,
            "securityProfile": settings.effectiveSecurityProfile.rawValue,
            "offlineSessionEnforced": settings.offlineSessionEnforced,
        ]
        if let tor = supervisor?.torSocket, !tor.isEmpty {
            params["torSocksUnixPath"] = tor
            params["hasTorSocket"] = true
        }
        for (k, v) in extra { params[k] = v }
        let raw = String(data: try JSONSerialization.data(withJSONObject: params), encoding: .utf8) ?? "{}"
        let out = try await Task.detached(priority: .userInitiated) {
            try CloakFFI.invokeRawJSONData(op, rawParamsJSON: raw)
        }.value
        return try JSONDecoder().decode(R.self, from: out)
    }

    private func runBusy(_ work: () async throws -> Void) async {
        activeTasks += 1
        isBusy = true
        defer {
            activeTasks -= 1
            isBusy = activeTasks > 0
        }
        do {
            errorMessage = nil
            try await work()
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    private func runSnapshot<R: Decodable & Sendable>(_ op: String, extra: [String: Any] = [:], onSuccess: (R) -> String) async {
        await runBusy {
            let result: R = try await call(op, extra: extra)
            snapshot = try await call("arkhai.snapshot")
            statusMessage = onSuccess(result)
        }
    }

    func refresh() async { await runBusy { snapshot = try await call("arkhai.snapshot") } }

    func routeIntent(vramGb: Int, hours: Int, budgetCents: Int, privateWeights: Bool, dedicatedVm: Bool) async {
        await runBusy {
            routeRecommendation = try await call("arkhai.route_intent", extra: [
                "requiredVramGb": max(1, vramGb), "hours": max(1, hours), "maxBudgetCents": max(0, budgetCents),
                "preferPrivateWeights": privateWeights, "needsDedicatedVm": dedicatedVm, "hostRamGb": MacHardwareProfile.current.memoryGiB,
            ])
        }
    }

    func extractAndScrub(rawInput: String, gpu: ArkhaiDraft.GPU, count: Int, hours: Int) async -> QuoteExtractionResultDTO? {
        var out: QuoteExtractionResultDTO?
        await runBusy {
            var extra: [String: Any] = ["rawInput": rawInput, "defaultGpu": gpu.rawValue, "defaultCount": max(1, count), "defaultHours": max(1, hours)]
            if let terms = settings.activeProjectProfile?.privateTerms, !terms.isEmpty {
                extra["privateTerms"] = terms.components(separatedBy: CharacterSet(charactersIn: ",\n"))
                    .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
            }
            let extracted: QuoteExtractionResultDTO = try await call("arkhai.extract_quotes", extra: extra)
            lastExtraction = extracted
            out = extracted
        }
        return out
    }

    func stageDeal(quote: ArkhaiDraft.Quote, draft: ArkhaiDraft) async {
        guard let rate = quote.rateCents else { return }
        await runSnapshot("arkhai.create_deal", extra: [
            "reference": quote.reference.isEmpty ? "quote-\(quote.id)" : quote.reference,
            "gpu": (quote.gpuModel ?? draft.gpu).rawValue, "gpuCount": max(1, quote.gpuCount ?? (draft.countValue ?? 1)),
            "hours": max(1, quote.termHours ?? (draft.hoursValue ?? 1)),
            "hourlyVmCents": max(1, rate), "feesCents": max(0, quote.feeCents ?? 0), "liveBroadcast": false,
        ]) { (deal: AlkahestDealDTO) in
            signingDeal = deal
            return "Staged Alkahest demand \(deal.dealId) (local simulation)."
        }
    }

    func approveStepA(deal: AlkahestDealDTO) async {
        await runSnapshot("arkhai.approve_step_a", extra: ["dealId": deal.dealId, "expectedDigestA": deal.approvalDigestA]) { (updated: AlkahestDealDTO) in
            signingDeal = updated
            return "Step A demand digest verified (zero funds moved)."
        }
    }

    func authenticateAndApproveStepB(deal: AlkahestDealDTO) async {
        await runBusy {
            let amount = ArkhaiDraft.usd(Int(clamping: deal.totalCents))
            try await OwnerAuth.authenticateForSigning(reason: "Approve Arkhai simulated escrow cap \(amount) for \(deal.dealId)", bypassGrace: true)
            let updated: AlkahestDealDTO = try await call("arkhai.approve_step_b", extra: [
                "dealId": deal.dealId, "expectedDigestB": deal.approvalDigestB, "ownerAuthVerified": true, "liveBroadcast": false,
            ])
            signingDeal = nil
            snapshot = try await call("arkhai.snapshot")
            statusMessage = "Simulated escrow locked (\(updated.dealId)). Zero on-chain funds moved."
        }
    }

    func verifyHardware(dealId: String, rawText: String) async {
        await runSnapshot("arkhai.verify_hardware", extra: ["dealId": dealId, "rawText": rawText]) { (updated: AlkahestDealDTO) in
            updated.hardwareReport?.passed == true
                ? "Hardware Truth PASS — JCS receipt & redacted Keyfleet proof minted."
                : "Hardware Truth FAIL — deal moved to Disputed and eligible for reclaim."
        }
    }

    func settleOrReclaim(dealId: String, action: String) async {
        await runSnapshot("arkhai.settle_or_reclaim", extra: ["dealId": dealId, "action": action]) { (u: AlkahestDealDTO) in
            "Deal \(u.dealId) transitioned to \(u.stage)."
        }
    }

    func resolveProposal(proposalId: String, approve: Bool) async {
        struct ResolveResp: Decodable, Sendable { let deal: AlkahestDealDTO? }
        await runSnapshot("arkhai.resolve_proposal", extra: ["proposalId": proposalId, "approve": approve]) { (resp: ResolveResp) in
            if let deal = resp.deal {
                signingDeal = deal
                return "Proposal staged as \(deal.dealId). Review Step A & Step B before locking."
            }
            return "Agent proposal rejected."
        }
    }

    func loadEphemeralNodeSpec(dealId: String) async {
        await runBusy {
            ephemeralNodeSpec = try await call("arkhai.ephemeral_node_spec", extra: ["dealId": dealId, "modelId": "Qwen/Qwen3-32B-FP8", "engine": "vllm"])
            ephemeralSpecDealId = dealId
        }
    }

    func loadShieldedFundingPlan(dealId: String) async {
        await runBusy {
            shieldedFundingPlan = try await call("arkhai.shielded_funding_plan", extra: ["dealId": dealId])
            fundingPlanDealId = dealId
        }
    }

    func evaluateBountyMargin(payoutCents: Int, costCents: Int) async {
        await runBusy { bountyMargin = try await call("arkhai.check_bounty_margin", extra: ["bountyId": "regents-bounty", "bountyPayoutCents": max(1, payoutCents), "computeCostCents": max(0, costCents)]) }
    }

    func clearJournal() async {
        struct ClearResp: Decodable, Sendable { let cleared: Bool }
        await runSnapshot("arkhai.clear_journal") { (_: ClearResp) in
            ephemeralNodeSpec = nil
            ephemeralSpecDealId = nil
            shieldedFundingPlan = nil
            fundingPlanDealId = nil
            return "Local Alkahest simulation journal cleared."
        }
    }
}
