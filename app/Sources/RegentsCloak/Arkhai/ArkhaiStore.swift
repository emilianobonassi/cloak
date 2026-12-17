import CloakChat
import CloakControl
import CloakFFI
import CloakSupervisor
import Foundation
import Observation

struct ArkhaiUserConfigDTO: Codable, Equatable, Sendable {
    let network: String
    let liveMode: Bool
    let registryUrl: String?
    let customRpcUrl: String?
}

struct ArkhaiWalletStatusDTO: Codable, Equatable, Sendable {
    let network: String
    let ethBalanceDisplay: String
    let usdcBalanceMicro: UInt64
    let usdcBalanceDisplay: String
    let hasMinimumGas: Bool
}

struct LiveRegistryDescriptorDTO: Codable, Equatable, Sendable {
    let registryUrl: String
    let name: String?
}

struct LiveOrderbookListingDTO: Codable, Equatable, Sendable, Identifiable {
    let listingId: String
    let reference: String
    let gpu: String
    let gpuCount: UInt32
    let hourlyVmCents: UInt64
    let feesCents: UInt64
    let maxHours: UInt32
    let alkahestSupported: Bool
    let canonicalQuoteLine: String
    let warnings: [String]
    var id: String { listingId }
}

struct LiveOrderbookSnapshotDTO: Codable, Equatable, Sendable {
    let fromCache: Bool
    let descriptor: LiveRegistryDescriptorDTO?
    let listings: [LiveOrderbookListingDTO]
    let droppedInjectionCount: Int
}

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
    let hourlyVmCents: UInt64?
    let feesCents: UInt64?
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
    let network: String?
    let liveBroadcast: Bool?
    let escrowContract: String?
    let tokenAddress: String?
    let escrowUid: String?
    let approveTxHash: String?
    let escrowTxHash: String?
    let reclaimTxHash: String?
    let broadcastStatus: String?
    let lastReconciledAtUtc: String?
    var id: String { dealId }
    var isLive: Bool { liveBroadcast == true }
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
    let reclaimDeadlineUtc: String?
    let rationale: String
    let status: String
    let approvalBindingSha256: String?
    var id: String { proposalId }
}

struct ArkhaiClearSignFieldDTO: Codable, Equatable, Sendable {
    let label: String
    let value: String
}

struct ArkhaiClearSignStepDTO: Codable, Equatable, Sendable, Identifiable {
    let stepLabel: String
    let contractName: String
    let contractAddress: String
    let methodSignature: String
    let selectorHex: String
    let calldataSha256: String
    let estimatedGasLimit: UInt64
    let fields: [ArkhaiClearSignFieldDTO]
    var id: String { "\(stepLabel):\(selectorHex):\(calldataSha256)" }
}

struct ArkhaiApprovalBindingV3DTO: Codable, Equatable, Sendable {
    let schemaVersion: UInt32
    let approvalId: String
    let operationKind: String
    let stage: String
    let destination: String
    let artifactOrArgsSha256: String
    let maxCostMicroUsd: UInt64
    let currency: String
    let expiresAtRfc3339: String
    let policyEpoch: UInt64
    let postureHash: String
    let challengeNonce: String
    let approvingPrincipalId: String
    let approvingDeviceId: String
}

struct ArkhaiClearSignPreviewDTO: Codable, Equatable, Sendable {
    let dealId: String
    let actionKind: String
    let liveBroadcast: Bool
    let walletBound: Bool
    let network: String
    let chainId: UInt64
    let escrowContract: String?
    let tokenContract: String?
    let arbiterContract: String?
    let exactUsdcDisplay: String
    let maxCostMicroUsd: UInt64
    let reclaimDeadlineUtc: String
    let steps: [ArkhaiClearSignStepDTO]
    let clearSigningDigestHex: String
    let approvalBindingV3: ArkhaiApprovalBindingV3DTO
    let approvalBindingSha256: String
    let warnings: [String]
}

struct ArkhaiBatchReconcileDTO: Codable, Equatable, Sendable {
    let checked: Int
    let confirmed: Int
    let reverted: Int
    let stillPending: Int
    let failed: Int
    let deadlineTransitioned: Int
}

struct ArkhaiActionBlockerDTO: Codable, Equatable, Sendable, Identifiable {
    let code: String
    let summary: String
    let humanAction: String
    var id: String { code }
}

struct ArkhaiActionGraphDTO: Codable, Equatable, Sendable {
    let blockedAgentTools: [ArkhaiActionBlockerDTO]
}

struct ArkhaiSnapshotDTO: Codable, Equatable, Sendable {
    let honestyNotice: String?
    let config: ArkhaiUserConfigDTO?
    let activeDealCount: Int
    let reclaimableDealCount: Int
    let pendingProposalCount: Int
    let deals: [AlkahestDealDTO]
    let proposals: [AgentDealProposalDTO]
    let actionGraph: ArkhaiActionGraphDTO?
}

struct QuoteExtractionResultDTO: Codable, Equatable, Sendable {
    let canonicalQuotesText: String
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

enum ArkhaiSigningWalletKind: String, Sendable {
    case arkhai = "Arkhai Wallet"

    func loadKey() throws -> Data {
        try ArkhaiWalletKeychain.key()
    }
}

struct ArkhaiInlineFeedback: Equatable, Sendable {
    let text: String
    let tone: Tone
    var offerPrivacySettings = false
    var offerExampleFallback = false
    var offerWalletTerms = false
}

private struct ArkhaiSnapshotEnvelope<R: Decodable & Sendable>: Decodable, Sendable {
    let result: R
    let snapshot: ArkhaiSnapshotDTO
}

@MainActor
@Observable
final class ArkhaiStore {
    static let defaultRegistryUrl = "https://registry.arkhai.io"

    let settings: AppSettings
    let supervisor: Supervisor?

    var snapshot: ArkhaiSnapshotDTO?
    var routeRecommendation: ComputeRouteRecommendationDTO?
    var lastExtraction: QuoteExtractionResultDTO?
    var liveOrderbook: LiveOrderbookSnapshotDTO?
    var walletStatus: ArkhaiWalletStatusDTO?
    var activeWalletLabel: String?
    var activeWalletAddress: String?
    var ephemeralNodeSpec: EphemeralNodeSpecDTO?
    var ephemeralSpecDealId: String?
    var shieldedFundingPlan: ShieldedFundingPlanDTO?
    var fundingPlanDealId: String?
    var bountyMargin: BountyMarginReportDTO?
    var signingDeal: AlkahestDealDTO?
    var signingActionKind = "lock"
    var clearSignPreview: ArkhaiClearSignPreviewDTO?
    var isLoadingClearSign = false
    var clearSignError: String?
    var isReconcilingAll = false
    var statusMessage: String?
    var errorMessage: String?
    var isBusy = false
    var isSubmittingEscrow = false
    var isCreatingWallet = false
    var isRefreshingWallet = false
    var isFetchingListings = false
    var isComparingOffers = false
    var isRouting = false
    var isSavingConfig = false
    var isCheckingMargin = false
    var stagingReference: String?
    var busyDealIds: Set<String> = []
    var walletFeedback: ArkhaiInlineFeedback?
    var registryFeedback: ArkhaiInlineFeedback?
    var compareFeedback: ArkhaiInlineFeedback?
    var configFeedback: ArkhaiInlineFeedback?
    var marginFeedback: ArkhaiInlineFeedback?
    var dealFeedbackById: [String: ArkhaiInlineFeedback] = [:]
    private var activeTasks = 0
    private var activeEscrowTasks = 0
    private var epochs = ArkhaiEpochGate()

    init(settings: AppSettings, supervisor: Supervisor? = nil) {
        self.settings = settings
        self.supervisor = supervisor
    }

    var selectedNetwork: String { snapshot?.config?.network ?? "ethereumMainnet" }
    var liveModeEnabled: Bool { snapshot?.config?.liveMode ?? false }

    static func networkTitle(_ net: String?) -> String {
        switch net {
        case "baseSepolia": "Base Sepolia"
        case "baseMainnet": "Base Mainnet (Read-Only)"
        default: "Ethereum Mainnet"
        }
    }

    static func chainId(for net: String) -> UInt64 {
        switch net {
        case "baseSepolia": 84532
        case "baseMainnet": 8453
        default: 1
        }
    }

    static func liveEscrowSupported(for net: String) -> Bool {
        net == "ethereumMainnet" || net == "baseSepolia"
    }

    static func broadcastStatusDisplay(_ status: String) -> String {
        switch status {
        case "stagedLive": "Ready to lock"
        case "approvePending": "Approval pending"
        case "approveConfirmed": "Approval confirmed"
        case "approveReverted": "Approval reverted"
        case "pendingReceipt": "Confirming…"
        case "confirmed": "Confirmed"
        case "reverted": "Reverted"
        case "reclaimPending": "Reclaim pending"
        case "reclaimed": "Reclaimed"
        case "reclaimReverted": "Reclaim reverted"
        case "simulated": "Simulated"
        default: status
        }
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
        return try await ScienceFFI.call(op, params)
    }

    private func runBusy(clearError: Bool = true, _ work: () async throws -> Void) async {
        activeTasks += 1
        isBusy = true
        defer {
            activeTasks -= 1
            isBusy = activeTasks > 0
        }
        do {
            if clearError { errorMessage = nil }
            try await work()
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    private func runEscrowBusy(_ work: () async throws -> Void) async {
        activeEscrowTasks += 1
        isSubmittingEscrow = true
        defer {
            activeEscrowTasks -= 1
            isSubmittingEscrow = activeEscrowTasks > 0
        }
        await runBusy(clearError: true, work)
    }

    /// Invalidates stale in-flight requests and clears online/network-bound caches when SecurityProfile or Offline changes.
    func handleEnvironmentChange(profile: SecurityProfile, offline: Bool) {
        epochs.invalidateAll()
        clearSignPreview = nil
        clearSignError = nil
        if profile != .privateCloud || offline {
            walletStatus = nil
            liveOrderbook = nil
            if signingDeal?.isLive == true {
                signingDeal = nil
                signingActionKind = "lock"
                isLoadingClearSign = false
                return
            }
        }
        isLoadingClearSign = signingDeal != nil
    }

    func beginSigning(deal: AlkahestDealDTO, actionKind: String = "lock") {
        _ = epochs.beginToken(.clearSign)
        signingActionKind = actionKind
        clearSignPreview = nil
        clearSignError = nil
        isLoadingClearSign = true
        errorMessage = nil
        signingDeal = deal
    }

    func closeSigningSheet() {
        _ = epochs.beginToken(.clearSign)
        signingDeal = nil
        signingActionKind = "lock"
        clearSignPreview = nil
        clearSignError = nil
        isLoadingClearSign = false
    }

    func loadClearSignPreview(deal: AlkahestDealDTO, actionKind: String = "lock") async {
        let tok = epochs.beginToken(.clearSign)
        isLoadingClearSign = true
        clearSignError = nil
        defer {
            if epochs.isCurrent(tok, for: .clearSign) { isLoadingClearSign = false }
        }
        var extra: [String: Any] = ["dealId": deal.dealId, "actionKind": actionKind]
        let resolvedAddr: String?
        if let cached = activeWalletAddress {
            resolvedAddr = cached
        } else {
            resolvedAddr = await resolveSigningWallet()?.address
        }
        if let addr = resolvedAddr {
            extra["walletAddress"] = addr
        }
        do {
            let preview: ArkhaiClearSignPreviewDTO = try await call("arkhai.prepare_clear_sign", extra: extra)
            guard epochs.isCurrent(tok, for: .clearSign) else { return }
            clearSignPreview = preview
        } catch {
            guard epochs.isCurrent(tok, for: .clearSign) else { return }
            clearSignPreview = nil
            clearSignError = error.localizedDescription
        }
    }

    private func requireClearSignParams(
        for deal: AlkahestDealDTO,
        actionKind: String
    ) throws -> (params: [String: Any], bindingSha: String) {
        guard let preview = clearSignPreview,
              preview.dealId == deal.dealId,
              preview.actionKind == actionKind,
              !preview.clearSigningDigestHex.isEmpty,
              !preview.approvalBindingSha256.isEmpty else {
            throw NSError(
                domain: "Arkhai",
                code: 6,
                userInfo: [
                    NSLocalizedDescriptionKey: "Clear-sign preview is missing or stale. Refresh the preview before signing.",
                ]
            )
        }
        let encoded = try JSONEncoder().encode(preview.approvalBindingV3)
        let bindingObj = try JSONSerialization.jsonObject(with: encoded)
        guard bindingObj is [String: Any] else {
            throw NSError(
                domain: "Arkhai",
                code: 7,
                userInfo: [NSLocalizedDescriptionKey: "Could not encode approval binding. Refresh the preview."]
            )
        }
        let params: [String: Any] = [
            "expectedClearSigningDigest": preview.clearSigningDigestHex,
            "approvalBindingV3": bindingObj,
        ]
        return (params, preview.approvalBindingSha256)
    }

    func reconcileAllPending(silent: Bool = false) async {
        guard !isReconcilingAll else { return }
        guard settings.effectiveSecurityProfile == .privateCloud,
              !settings.offlineSessionEnforced else { return }
        let tok = epochs.beginToken(.snapshot)
        isReconcilingAll = true
        defer { isReconcilingAll = false }
        do {
            let env: ArkhaiSnapshotEnvelope<ArkhaiBatchReconcileDTO> = try await call(
                "arkhai.reconcile_all_pending",
                extra: ["includeSnapshot": true]
            )
            guard epochs.isCurrent(tok, for: .snapshot) else { return }
            snapshot = env.snapshot
            let r = env.result
            if !silent || r.confirmed > 0 || r.reverted > 0 || r.deadlineTransitioned > 0 {
                let parts = [
                    r.confirmed > 0 ? "\(r.confirmed) confirmed" : nil,
                    r.reverted > 0 ? "\(r.reverted) reverted" : nil,
                    r.stillPending > 0 ? "\(r.stillPending) still pending" : nil,
                    r.failed > 0 ? "\(r.failed) RPC error" : nil,
                ].compactMap { $0 }
                statusMessage = parts.isEmpty
                    ? "All pending transactions are up to date."
                    : "Checked \(ArkhaiDraft.plural(r.checked, singular: "tx")): \(parts.joined(separator: " · "))."
            }
        } catch {
            guard epochs.isCurrent(tok, for: .snapshot), !silent else { return }
            errorMessage = error.localizedDescription
        }
    }

    func isDealBusy(_ dealId: String) -> Bool { busyDealIds.contains(dealId) }

    @discardableResult
    private func runDealMutation<R: Decodable & Sendable>(
        dealId: String,
        op: String,
        extra: [String: Any] = [:],
        onSuccess: (R) -> String
    ) async -> Bool {
        let tok = epochs.beginToken(.snapshot)
        busyDealIds.insert(dealId)
        defer { busyDealIds.remove(dealId) }
        do {
            var params = extra
            params["includeSnapshot"] = true
            let env: ArkhaiSnapshotEnvelope<R> = try await call(op, extra: params)
            guard epochs.isCurrentEnv(tok.generation) else { return false }
            if epochs.isCurrent(tok, for: .snapshot) {
                snapshot = env.snapshot
            }
            let msg = onSuccess(env.result)
            statusMessage = msg.isEmpty ? nil : msg
            return true
        } catch {
            guard epochs.isCurrentEnv(tok.generation) else { return false }
            let msg = error.localizedDescription
            let needsPrivacy = msg.localizedCaseInsensitiveContains("Private Cloud")
                || msg.localizedCaseInsensitiveContains("Offline")
            dealFeedbackById[dealId] = ArkhaiInlineFeedback(
                text: msg,
                tone: .blocked,
                offerPrivacySettings: needsPrivacy
            )
            errorMessage = msg
            return false
        }
    }

    @discardableResult
    func dismissDeal(dealId: String) async -> Bool {
        struct DismissResp: Decodable, Sendable { let dismissed: Bool }
        return await runDealMutation(
            dealId: dealId,
            op: "arkhai.dismiss_deal",
            extra: ["dealId": dealId]
        ) { (_: DismissResp) in
            if signingDeal?.dealId == dealId { closeSigningSheet() }
            dealFeedbackById.removeValue(forKey: dealId)
            return "Draft deal dismissed."
        }
    }

    func restageDeal(_ deal: AlkahestDealDTO, liveBroadcast: Bool? = nil) async {
        let fallbackRate = max(1, deal.totalCents / UInt64(max(1, deal.hours)))
        let rate = Int(clamping: deal.hourlyVmCents ?? fallbackRate)
        let fees = Int(clamping: deal.feesCents ?? 0)
        let useLive = ArkhaiDraft.resolvedRestageLiveMode(
            requestedLive: liveBroadcast,
            liveModeEnabled: liveModeEnabled,
            network: selectedNetwork
        )
        let dismissible = ArkhaiDraft.canDismissDeal(
            stage: deal.stage,
            approveTxHash: deal.approveTxHash,
            escrowTxHash: deal.escrowTxHash,
            reclaimTxHash: deal.reclaimTxHash,
            escrowUid: deal.escrowUid,
            broadcastStatus: deal.broadcastStatus
        )
        if dismissible {
            guard await dismissDeal(dealId: deal.dealId) else { return }
        }
        await stageDeal(
            reference: deal.reference,
            gpu: deal.gpu,
            count: Int(deal.gpuCount),
            hours: Int(deal.hours),
            hourlyVmCents: max(1, rate),
            feesCents: fees,
            liveBroadcast: useLive
        )
    }

    /// Single-call mutation + snapshot refresh (Phase 3B: eliminates double FFI round-trips).
    private func runSnapshot<R: Decodable & Sendable>(_ op: String, extra: [String: Any] = [:], onSuccess: (R) -> String) async {
        let tok = epochs.beginToken(.snapshot)
        await runBusy {
            var params = extra
            params["includeSnapshot"] = true
            let env: ArkhaiSnapshotEnvelope<R> = try await call(op, extra: params)
            guard epochs.isCurrent(tok, for: .snapshot) else { return }
            snapshot = env.snapshot
            let msg = onSuccess(env.result)
            statusMessage = msg.isEmpty ? nil : msg
        }
    }

    func resolveSigningWallet() async -> (kind: ArkhaiSigningWalletKind, address: String)? {
        if let addr = try? await ArkhaiWalletKeychain.address(), !addr.isEmpty {
            activeWalletLabel = ArkhaiSigningWalletKind.arkhai.rawValue
            activeWalletAddress = addr
            return (.arkhai, addr)
        }
        activeWalletLabel = nil
        activeWalletAddress = nil
        return nil
    }

    func createArkhaiWallet() async {
        guard !isCreatingWallet else { return }
        if let block = ArkhaiWalletPolicy.createWalletBlockReason(walletTermsAccepted: settings.walletTermsAccepted) {
            walletFeedback = ArkhaiInlineFeedback(text: block, tone: .attention, offerWalletTerms: true)
            return
        }
        isCreatingWallet = true
        walletFeedback = nil
        defer { isCreatingWallet = false }
        if let existing = await resolveSigningWallet() {
            walletFeedback = ArkhaiInlineFeedback(
                text: "Arkhai Wallet ready (\(existing.address.prefix(6))…\(existing.address.suffix(4))).",
                tone: .ready
            )
            return
        }
        do {
            let addr = try await ArkhaiWalletKeychain.provision(.create)
            activeWalletLabel = ArkhaiSigningWalletKind.arkhai.rawValue
            activeWalletAddress = addr
            walletStatus = nil
            let createdMsg = "Arkhai Wallet created (\(addr.prefix(6))…\(addr.suffix(4))). Fund with USDC + ETH on \(Self.networkTitle(selectedNetwork)) to lock live escrow."
            walletFeedback = ArkhaiInlineFeedback(text: createdMsg, tone: .ready)
            if settings.effectiveSecurityProfile == .privateCloud, !settings.offlineSessionEnforced {
                await refreshWalletStatus(creationPrefix: "Arkhai Wallet created (\(addr.prefix(6))…\(addr.suffix(4)))")
            }
        } catch {
            walletFeedback = ArkhaiInlineFeedback(text: error.localizedDescription, tone: .blocked)
        }
    }

    func refresh() async {
        let tok = epochs.beginToken(.snapshot)
        await runBusy(clearError: false) {
            let next: ArkhaiSnapshotDTO = try await call("arkhai.snapshot")
            guard epochs.isCurrent(tok, for: .snapshot) else { return }
            snapshot = next
            _ = await resolveSigningWallet()
        }
    }

    func updateConfig(network: String? = nil, liveMode: Bool? = nil, registryUrl: String? = nil, customRpcUrl: String? = nil) async {
        isSavingConfig = true
        defer { isSavingConfig = false }
        var extra: [String: Any] = [:]
        if let network {
            extra["network"] = network
            _ = epochs.begin(.wallet)
            walletStatus = nil
            walletFeedback = nil
        }
        if let liveMode { extra["liveMode"] = liveMode }
        if let registryUrl {
            extra["registryUrl"] = registryUrl
            _ = epochs.begin(.orderbook)
            liveOrderbook = nil
        }
        if let customRpcUrl {
            extra["customRpcUrl"] = customRpcUrl
            _ = epochs.begin(.wallet)
            walletStatus = nil
            configFeedback = nil
        }
        let tok = epochs.beginToken(.snapshot)
        do {
            extra["includeSnapshot"] = true
            let env: ArkhaiSnapshotEnvelope<ArkhaiUserConfigDTO> = try await call("arkhai.update_config", extra: extra)
            guard epochs.isCurrent(tok, for: .snapshot) else { return }
            snapshot = env.snapshot
            if network != nil || customRpcUrl != nil { self.walletStatus = nil }
            if customRpcUrl != nil {
                let cleaned = customRpcUrl?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                configFeedback = ArkhaiInlineFeedback(
                    text: cleaned.isEmpty ? "Reset to default HTTPS RPC." : "Saved custom HTTPS RPC.",
                    tone: .ready
                )
            }
            statusMessage = env.result.liveMode
                ? "Live mode ready on \(Self.networkTitle(env.result.network))."
                : "Simulation mode active on \(Self.networkTitle(env.result.network))."
            errorMessage = nil
        } catch {
            guard epochs.isCurrent(tok, for: .snapshot) else { return }
            if customRpcUrl != nil {
                configFeedback = ArkhaiInlineFeedback(text: error.localizedDescription, tone: .blocked)
            }
            if registryUrl != nil {
                registryFeedback = ArkhaiInlineFeedback(text: error.localizedDescription, tone: .blocked)
            }
            errorMessage = error.localizedDescription
        }
    }

    func refreshWalletStatus(creationPrefix: String? = nil) async {
        let tok = epochs.beginToken(.wallet)
        let targetNetwork = selectedNetwork
        isRefreshingWallet = true
        if creationPrefix == nil { walletFeedback = nil }
        defer { isRefreshingWallet = false }
        guard let wallet = await resolveSigningWallet() else {
            guard epochs.isCurrent(tok, for: .wallet) else { return }
            walletStatus = nil
            walletFeedback = ArkhaiInlineFeedback(
                text: "No Arkhai Wallet set up yet. Select Create Arkhai Wallet to create an isolated key.",
                tone: .attention
            )
            return
        }
        guard settings.effectiveSecurityProfile == .privateCloud, !settings.offlineSessionEnforced else {
            walletStatus = nil
            if creationPrefix == nil {
                walletFeedback = ArkhaiInlineFeedback(
                    text: "Live balance checks use direct HTTPS in Private Cloud. Turn off Offline Session to check.",
                    tone: .attention,
                    offerPrivacySettings: true
                )
            }
            return
        }
        do {
            let status: ArkhaiWalletStatusDTO = try await call(
                "arkhai.wallet_status",
                extra: ["network": targetNetwork, "walletAddress": wallet.address]
            )
            guard epochs.isCurrent(tok, for: .wallet),
                  selectedNetwork == targetNetwork,
                  settings.effectiveSecurityProfile == .privateCloud,
                  !settings.offlineSessionEnforced else { return }
            walletStatus = status
            let netTitle = Self.networkTitle(targetNetwork)
            let bal = "\(status.usdcBalanceDisplay) · \(status.ethBalanceDisplay)"
            let text = creationPrefix.map { "\($0) · \(netTitle): \(bal). Fund with USDC + ETH to lock live." }
                ?? "Checked \(netTitle) · \(bal)"
            walletFeedback = ArkhaiInlineFeedback(text: text, tone: .ready)
        } catch {
            guard epochs.isCurrent(tok, for: .wallet) else { return }
            let netTitle = Self.networkTitle(targetNetwork)
            walletFeedback = creationPrefix.map {
                ArkhaiInlineFeedback(
                    text: "\($0). Couldn’t check \(netTitle) balance yet: \(error.localizedDescription)",
                    tone: .attention
                )
            } ?? ArkhaiInlineFeedback(
                text: "Couldn’t check \(netTitle): \(error.localizedDescription)",
                tone: .blocked
            )
        }
    }

    func fetchLiveListings(registryUrl: String, readApiKey: String, hours: Int, forceRefresh: Bool = false) async {
        let tok = epochs.beginToken(.orderbook)
        isFetchingListings = true
        registryFeedback = nil
        defer { isFetchingListings = false }
        guard settings.effectiveSecurityProfile == .privateCloud, !settings.offlineSessionEnforced else {
            registryFeedback = ArkhaiInlineFeedback(
                text: "Live registry reads use direct HTTPS in Private Cloud, or load example offers below.",
                tone: .attention,
                offerPrivacySettings: true,
                offerExampleFallback: true
            )
            return
        }
        let cleaned = registryUrl.trimmingCharacters(in: .whitespacesAndNewlines)
        let targetUrl = cleaned.isEmpty ? Self.defaultRegistryUrl : cleaned
        do {
            var extra: [String: Any] = [
                "registryUrl": targetUrl,
                "defaultHours": max(1, hours),
                "forceRefresh": forceRefresh,
            ]
            let key = readApiKey.trimmingCharacters(in: .whitespacesAndNewlines)
            if !key.isEmpty { extra["readApiKey"] = key }
            let book: LiveOrderbookSnapshotDTO = try await call("arkhai.fetch_live_listings", extra: extra)
            guard epochs.isCurrent(tok, for: .orderbook),
                  settings.effectiveSecurityProfile == .privateCloud,
                  !settings.offlineSessionEnforced else { return }
            liveOrderbook = book
            let dropNote = book.droppedInjectionCount > 0
                ? " (\(ArkhaiDraft.plural(book.droppedInjectionCount, singular: "unsafe row")) filtered)"
                : ""
            if book.listings.isEmpty {
                registryFeedback = ArkhaiInlineFeedback(
                    text: "Connected to \(targetUrl), but 0 open listings right now.\(dropNote) Try Example Offers.",
                    tone: .attention,
                    offerExampleFallback: true
                )
            } else {
                let countText = ArkhaiDraft.plural(book.listings.count, singular: "open listing")
                let cacheTag = book.fromCache ? " (cached)" : ""
                registryFeedback = ArkhaiInlineFeedback(
                    text: "Loaded \(countText) from \(targetUrl)\(cacheTag)\(dropNote).",
                    tone: .ready
                )
            }
        } catch {
            guard epochs.isCurrent(tok, for: .orderbook) else { return }
            registryFeedback = ArkhaiInlineFeedback(
                text: "\(error.localizedDescription). Enter another registry URL above, or load Example Offers.",
                tone: .attention,
                offerExampleFallback: true
            )
        }
    }

    func routeIntent(vramGb: Int, hours: Int, budgetCents: Int, privateWeights: Bool, dedicatedVm: Bool) async {
        let tok = epochs.beginToken(.route)
        isRouting = true
        defer { isRouting = false }
        await runBusy(clearError: false) {
            let rec: ComputeRouteRecommendationDTO = try await call("arkhai.route_intent", extra: [
                "requiredVramGb": max(1, vramGb), "hours": max(1, hours), "maxBudgetCents": max(0, budgetCents),
                "preferPrivateWeights": privateWeights, "needsDedicatedVm": dedicatedVm, "hostRamGb": MacHardwareProfile.current.memoryGiB,
            ])
            guard epochs.isCurrent(tok, for: .route) else { return }
            routeRecommendation = rec
        }
    }

    func extractAndScrub(rawInput: String, gpu: ArkhaiDraft.GPU, count: Int, hours: Int) async -> QuoteExtractionResultDTO? {
        isComparingOffers = true
        compareFeedback = nil
        defer { isComparingOffers = false }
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
        let live = liveModeEnabled && Self.liveEscrowSupported(for: selectedNetwork)
        await stageDeal(
            reference: quote.reference.isEmpty ? "quote-\(quote.id)" : quote.reference,
            gpu: (quote.gpuModel ?? draft.gpu).rawValue,
            count: max(1, quote.gpuCount ?? (draft.countValue ?? 1)),
            hours: max(1, quote.termHours ?? (draft.hoursValue ?? 1)),
            hourlyVmCents: max(1, rate),
            feesCents: max(0, quote.feeCents ?? 0),
            liveBroadcast: live
        )
    }

    func stageDeal(reference: String, gpu: String, count: Int, hours: Int, hourlyVmCents: Int, feesCents: Int, liveBroadcast: Bool) async {
        stagingReference = reference
        defer { stagingReference = nil }
        let net = selectedNetwork
        await runSnapshot("arkhai.create_deal", extra: [
            "reference": reference, "gpu": gpu, "gpuCount": max(1, count), "hours": max(1, hours),
            "hourlyVmCents": max(1, hourlyVmCents), "feesCents": max(0, feesCents),
            "chainId": Self.chainId(for: net), "liveBroadcast": liveBroadcast,
        ]) { (deal: AlkahestDealDTO) in
            beginSigning(deal: deal, actionKind: "lock")
            return deal.isLive
                ? "Ready to lock on \(Self.networkTitle(deal.network)). Review terms and approve with Touch ID."
                : "Escrow ready to review in simulation mode."
        }
    }

    func approveStepA(deal: AlkahestDealDTO) async {
        let tok = epochs.beginToken(.snapshot)
        await runEscrowBusy {
            let env: ArkhaiSnapshotEnvelope<AlkahestDealDTO> = try await call("arkhai.approve_step_a", extra: [
                "dealId": deal.dealId, "expectedDigestA": deal.approvalDigestA, "includeSnapshot": true,
            ])
            guard epochs.isCurrent(tok, for: .snapshot) else { return }
            snapshot = env.snapshot
            signingDeal = env.result
            statusMessage = "Compute terms confirmed. Approve with Touch ID to lock escrow."
        }
    }

    func authenticateAndApproveStepB(deal: AlkahestDealDTO) async {
        if deal.isLive {
            await authenticateAndLockLiveEscrow(deal: deal)
            return
        }
        let tok = epochs.beginToken(.snapshot)
        await runEscrowBusy {
            let captured = try requireClearSignParams(for: deal, actionKind: "lock")
            let amount = ArkhaiDraft.usd(Int(clamping: deal.totalCents))
            try await OwnerAuth.authenticateForSigning(
                reason: "Approve Arkhai simulated escrow cap \(amount) for \(deal.dealId)",
                bypassGrace: true
            )
            guard epochs.isCurrent(tok, for: .snapshot),
                  epochs.isCurrentEnv(tok.generation),
                  clearSignPreview?.approvalBindingSha256 == captured.bindingSha else {
                throw NSError(
                    domain: "Arkhai",
                    code: 8,
                    userInfo: [
                        NSLocalizedDescriptionKey: "Settings or escrow terms changed during verification. Review again.",
                    ]
                )
            }
            var extra: [String: Any] = [
                "dealId": deal.dealId,
                "expectedDigestB": deal.approvalDigestB,
                "ownerAuthVerified": true,
                "liveBroadcast": false,
                "includeSnapshot": true,
            ]
            for (k, v) in captured.params { extra[k] = v }
            let env: ArkhaiSnapshotEnvelope<AlkahestDealDTO> = try await call("arkhai.approve_step_b", extra: extra)
            guard epochs.isCurrent(tok, for: .snapshot) else { return }
            if signingDeal?.dealId == deal.dealId { closeSigningSheet() }
            snapshot = env.snapshot
            statusMessage = "Simulated escrow locked. No funds left your wallet."
        }
    }

    private func runAuthenticatedLiveWalletOp<R: Decodable & Sendable>(
        op: String,
        deal: AlkahestDealDTO,
        actionKind: String,
        authReason: String,
        baseExtra: [String: Any],
        onSuccess: (R) -> String?
    ) async {
        let tok = epochs.beginToken(.snapshot)
        await runEscrowBusy {
            let captured = try requireClearSignParams(for: deal, actionKind: actionKind)
            if let termsBlock = ArkhaiWalletPolicy.liveSigningBlockReason(walletTermsAccepted: settings.walletTermsAccepted) {
                walletFeedback = ArkhaiInlineFeedback(text: termsBlock, tone: .attention, offerWalletTerms: true)
                throw NSError(domain: "Arkhai", code: 1, userInfo: [NSLocalizedDescriptionKey: termsBlock])
            }
            guard settings.effectiveSecurityProfile == .privateCloud, !settings.offlineSessionEnforced else {
                throw NSError(domain: "Arkhai", code: 2, userInfo: [NSLocalizedDescriptionKey: "Live escrow uses regular internet in Private Cloud. Switch off Local only, Anon only, or Offline Session to continue."])
            }
            guard let wallet = await resolveSigningWallet() else {
                throw NSError(domain: "Arkhai", code: 3, userInfo: [NSLocalizedDescriptionKey: "Create a dedicated Arkhai Wallet in Network & Wallet before locking live escrow."])
            }
            try await OwnerAuth.authenticateForSigning(reason: authReason, bypassGrace: true)
            guard epochs.isCurrent(tok, for: .snapshot),
                  epochs.isCurrentEnv(tok.generation),
                  clearSignPreview?.approvalBindingSha256 == captured.bindingSha else {
                throw NSError(
                    domain: "Arkhai",
                    code: 8,
                    userInfo: [
                        NSLocalizedDescriptionKey: "Settings or escrow terms changed during verification. Review again.",
                    ]
                )
            }
            if let termsBlock = ArkhaiWalletPolicy.liveSigningBlockReason(walletTermsAccepted: settings.walletTermsAccepted) {
                throw NSError(domain: "Arkhai", code: 1, userInfo: [NSLocalizedDescriptionKey: termsBlock])
            }
            guard settings.effectiveSecurityProfile == .privateCloud, !settings.offlineSessionEnforced else {
                throw NSError(domain: "Arkhai", code: 4, userInfo: [NSLocalizedDescriptionKey: "Security profile changed during verification. Review again."])
            }
            guard let freshWallet = await resolveSigningWallet(),
                  freshWallet.address.caseInsensitiveCompare(wallet.address) == .orderedSame else {
                throw NSError(domain: "Arkhai", code: 5, userInfo: [NSLocalizedDescriptionKey: "Active EVM wallet changed during verification. Review again."])
            }
            var mergedExtra = baseExtra
            for (k, v) in captured.params { mergedExtra[k] = v }
            let dir = Launch.layout.support.path
            let profile = settings.effectiveSecurityProfile.rawValue
            let offline = settings.offlineSessionEnforced
            let addr = freshWallet.address
            let kind = freshWallet.kind
            let encodedExtra = try JSONSerialization.data(withJSONObject: mergedExtra)
            let outData: Data = try await Task.detached(priority: .userInitiated) {
                var keyData = try kind.loadKey()
                defer { Places.zeroize(&keyData) }
                var params = (try JSONSerialization.jsonObject(with: encodedExtra) as? [String: Any]) ?? [:]
                params["dataDir"] = dir
                params["securityProfile"] = profile
                params["offlineSessionEnforced"] = offline
                params["ownerAuthVerified"] = true
                params["walletAddress"] = addr
                params["privateKeyHex"] = keyData.cloakHexString
                params["includeSnapshot"] = true
                var rawData = try JSONSerialization.data(withJSONObject: params)
                defer { Places.zeroize(&rawData) }
                let raw = String(decoding: rawData, as: UTF8.self)
                return try CloakFFI.invokeRawJSONData(op, rawParamsJSON: raw)
            }.value
            let env = try JSONDecoder().decode(ArkhaiSnapshotEnvelope<R>.self, from: outData)
            guard epochs.isCurrent(tok, for: .snapshot) else { return }
            let msg = onSuccess(env.result)
            snapshot = env.snapshot
            statusMessage = (msg?.isEmpty == false) ? msg : nil
        }
    }

    func authenticateAndLockLiveEscrow(deal: AlkahestDealDTO) async {
        struct LiveLockResp: Decodable, Sendable {
            struct Broadcast: Decodable, Sendable { let status: String }
            let broadcast: Broadcast
        }
        let amount = ArkhaiDraft.usd(Int(clamping: deal.totalCents))
        let netLabel = Self.networkTitle(deal.network)
        await runAuthenticatedLiveWalletOp(
            op: "arkhai.live_lock_escrow",
            deal: deal,
            actionKind: "lock",
            authReason: "Lock \(amount) USDC in live Alkahest escrow on \(netLabel) for \(deal.dealId)",
            baseExtra: ["dealId": deal.dealId, "expectedDigestB": deal.approvalDigestB]
        ) { (resp: LiveLockResp) -> String? in
            if signingDeal?.dealId == deal.dealId { closeSigningSheet() }
            switch resp.broadcast.status {
            case "confirmed": return "Escrow locked on \(netLabel)."
            case "approvePending": return "USDC approval submitted on \(netLabel). Check status, then lock escrow once confirmed."
            case "approveReverted", "reverted":
                self.errorMessage = "Transaction reverted on \(netLabel). Your USDC remained in your wallet."
                return nil
            default: return "Transaction submitted on \(netLabel). Check status in a moment."
            }
        }
    }

    func authenticateAndReclaimLiveEscrow(deal: AlkahestDealDTO) async {
        struct LiveReclaimResp: Decodable, Sendable {
            struct Broadcast: Decodable, Sendable {
                let confirmed: Bool
                let status: String
            }
            let broadcast: Broadcast
        }
        busyDealIds.insert(deal.dealId)
        defer { busyDealIds.remove(deal.dealId) }
        await runAuthenticatedLiveWalletOp(
            op: "arkhai.live_reclaim_escrow",
            deal: deal,
            actionKind: "reclaim",
            authReason: "Reclaim expired Alkahest USDC escrow on \(Self.networkTitle(deal.network)) for \(deal.dealId)",
            baseExtra: ["dealId": deal.dealId]
        ) { (resp: LiveReclaimResp) -> String? in
            if signingDeal?.dealId == deal.dealId { closeSigningSheet() }
            if resp.broadcast.confirmed {
                dealFeedbackById[deal.dealId] = ArkhaiInlineFeedback(text: "USDC reclaimed to your Arkhai Wallet.", tone: .ready)
                return "USDC reclaimed to your Arkhai Wallet."
            }
            if resp.broadcast.status == "reclaimReverted" {
                let err = "Reclaim transaction reverted on \(Self.networkTitle(deal.network)). Confirm the deadline has passed and check status."
                self.errorMessage = err
                dealFeedbackById[deal.dealId] = ArkhaiInlineFeedback(text: err, tone: .blocked)
                return nil
            }
            dealFeedbackById[deal.dealId] = ArkhaiInlineFeedback(text: "Reclaim submitted. Select Check Status in a moment.", tone: .working)
            return "Reclaim submitted. Check status in a moment."
        }
    }

    func reconcileOnchain(dealId: String) async {
        struct RecResp: Decodable, Sendable {
            struct Rec: Decodable, Sendable { let txHash: String; let status: String; let escrowUid: String? }
            let receipt: Rec
        }
        await runDealMutation(dealId: dealId, op: "arkhai.reconcile_onchain", extra: ["dealId": dealId]) { (resp: RecResp) in
            let uidNote = resp.receipt.escrowUid.map { " · UID \($0.prefix(14))…" } ?? ""
            let msg = "Receipt \(resp.receipt.txHash.prefix(12))… is \(resp.receipt.status)\(uidNote)."
            dealFeedbackById[dealId] = ArkhaiInlineFeedback(text: msg, tone: resp.receipt.status == "reverted" ? .blocked : .ready)
            return msg
        }
    }

    func verifyHardware(dealId: String, rawText: String) async {
        await runDealMutation(
            dealId: dealId,
            op: "arkhai.verify_hardware",
            extra: ["dealId": dealId, "rawText": rawText]
        ) { (updated: AlkahestDealDTO) in
            let passed = updated.hardwareReport?.passed == true
            let msg = passed
                ? "Hardware verified. Proof and receipt are ready to copy."
                : "Hardware mismatch detected. Escrow is eligible for full reclaim."
            dealFeedbackById[dealId] = ArkhaiInlineFeedback(text: msg, tone: passed ? .ready : .blocked)
            return msg
        }
    }

    func settleOrReclaim(dealId: String, action: String) async {
        await runDealMutation(
            dealId: dealId,
            op: "arkhai.settle_or_reclaim",
            extra: ["dealId": dealId, "action": action]
        ) { (updated: AlkahestDealDTO) in
            let msg = updated.stage == "reclaimed"
                ? "Simulated escrow reclaimed ($0 loss)."
                : "Simulated escrow settled."
            dealFeedbackById[dealId] = ArkhaiInlineFeedback(text: msg, tone: .ready)
            return msg
        }
    }

    func resolveProposal(proposalId: String, approve: Bool) async {
        struct ResolveResp: Decodable, Sendable { let deal: AlkahestDealDTO? }
        await runSnapshot("arkhai.resolve_proposal", extra: ["proposalId": proposalId, "approve": approve]) { (resp: ResolveResp) in
            if let deal = resp.deal {
                beginSigning(deal: deal, actionKind: "lock")
                return "Proposal staged in simulation mode. Confirm terms and approve with Touch ID."
            }
            return "Proposal declined."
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
        isCheckingMargin = true
        marginFeedback = nil
        defer { isCheckingMargin = false }
        await runBusy {
            let report: BountyMarginReportDTO = try await call("arkhai.check_bounty_margin", extra: ["bountyId": "regents-bounty", "bountyPayoutCents": max(1, payoutCents), "computeCostCents": max(0, costCents)])
            bountyMargin = report
            marginFeedback = ArkhaiInlineFeedback(text: report.rationale, tone: report.withinSafeMargin ? .ready : .attention)
        }
    }

    func clearJournal() async {
        struct ClearResp: Decodable, Sendable { let cleared: Bool }
        epochs.invalidateNetworkBound()
        await runSnapshot("arkhai.clear_journal") { (_: ClearResp) in
            closeSigningSheet()
            lastExtraction = nil
            ephemeralNodeSpec = nil
            ephemeralSpecDealId = nil
            shieldedFundingPlan = nil
            fundingPlanDealId = nil
            bountyMargin = nil
            liveOrderbook = nil
            registryFeedback = nil
            compareFeedback = nil
            marginFeedback = nil
            dealFeedbackById.removeAll()
            return "Deals and history cleared."
        }
    }
}
