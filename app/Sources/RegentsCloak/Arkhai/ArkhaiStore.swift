import CloakChat
import CloakControl
import CloakFFI
import CloakSupervisor
import Foundation
import Observation

struct ArkhaiNetworkPostureDTO: Codable, Equatable, Sendable { let summary: String }

struct ArkhaiUserConfigDTO: Codable, Equatable, Sendable {
    let network: String
    let liveMode: Bool
    let registryUrl: String?
    let customRpcUrl: String?
}

struct ArkhaiWalletStatusDTO: Codable, Equatable, Sendable {
    let network: String
    let chainId: UInt64
    let rpcUrl: String
    let walletAddress: String
    let ethBalanceDisplay: String
    let usdcBalanceMicro: UInt64
    let usdcBalanceDisplay: String
    let usdcAllowanceDisplay: String
    let hasMinimumGas: Bool
    let escrowContract: String?
    let usdcContract: String
    let liveEscrowSupported: Bool
}

struct LiveRegistryDescriptorDTO: Codable, Equatable, Sendable {
    let registryUrl: String
    let name: String?
    let domains: [String]
    let admission: String?
    let verifiedDescriptor: Bool
}

struct LiveOrderbookListingDTO: Codable, Equatable, Sendable, Identifiable {
    let listingId: String
    let reference: String
    let storefrontUrl: String?
    let gpu: String
    let gpuCount: UInt32
    let hourlyVmCents: UInt64
    let feesCents: UInt64
    let maxHours: UInt32
    let settlementChains: [UInt64]
    let alkahestSupported: Bool
    let canonicalQuoteLine: String
    let warnings: [String]
    var id: String { listingId }
}

struct LiveOrderbookSnapshotDTO: Codable, Equatable, Sendable {
    let registryUrl: String
    let fetchedAtUtc: String
    let fromCache: Bool
    let descriptor: LiveRegistryDescriptorDTO?
    let listings: [LiveOrderbookListingDTO]
    let droppedInjectionCount: Int
    let scrubbedSecretCount: Int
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
    let arbiterAddress: String?
    let escrowUid: String?
    let approveTxHash: String?
    let escrowTxHash: String?
    let reclaimTxHash: String?
    let broadcastStatus: String?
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
    let rationale: String
    let status: String
    var id: String { proposalId }
}

struct ArkhaiSnapshotDTO: Codable, Equatable, Sendable {
    let honestyNotice: String?
    let posture: ArkhaiNetworkPostureDTO
    let config: ArkhaiUserConfigDTO?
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
    var busyDealId: String?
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
        let raw = String(data: try JSONSerialization.data(withJSONObject: params), encoding: .utf8) ?? "{}"
        let out = try await Task.detached(priority: .userInitiated) {
            try CloakFFI.invokeRawJSONData(op, rawParamsJSON: raw)
        }.value
        return try JSONDecoder().decode(R.self, from: out)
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
        if profile != .privateCloud || offline {
            walletStatus = nil
            liveOrderbook = nil
            if signingDeal?.isLive == true {
                signingDeal = nil
            }
        }
    }

    /// Single-call mutation + snapshot refresh (Phase 3B: eliminates double FFI round-trips).
    private func runSnapshot<R: Decodable & Sendable>(_ op: String, extra: [String: Any] = [:], onSuccess: (R) -> String) async {
        let tok = epochs.begin(.snapshot)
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
        let tok = epochs.begin(.snapshot)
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
        let tok = epochs.begin(.snapshot)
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
        let tok = epochs.begin(.wallet)
        let targetNetwork = selectedNetwork
        isRefreshingWallet = true
        if creationPrefix == nil { walletFeedback = nil }
        defer { isRefreshingWallet = false }
        guard let wallet = await resolveSigningWallet() else {
            guard epochs.isCurrent(tok, for: .wallet) else { return }
            walletStatus = nil
            walletFeedback = ArkhaiInlineFeedback(
                text: "No Arkhai Wallet set up yet. Select Create Arkhai Wallet to create an isolated key for Ethereum Mainnet and Base Sepolia.",
                tone: .attention
            )
            return
        }
        guard settings.effectiveSecurityProfile == .privateCloud, !settings.offlineSessionEnforced else {
            walletStatus = nil
            if creationPrefix == nil {
                walletFeedback = ArkhaiInlineFeedback(
                    text: "Live balance checks use direct HTTPS in Private Cloud. Switch off Local only, Anon only, or Offline Session to check balances.",
                    tone: .attention,
                    offerPrivacySettings: true
                )
            }
            return
        }
        do {
            let status: ArkhaiWalletStatusDTO = try await call("arkhai.wallet_status", extra: [
                "network": targetNetwork,
                "walletAddress": wallet.address,
            ])
            guard epochs.isCurrent(tok, for: .wallet),
                  selectedNetwork == targetNetwork,
                  settings.effectiveSecurityProfile == .privateCloud,
                  !settings.offlineSessionEnforced else { return }
            walletStatus = status
            let text = if let prefix = creationPrefix {
                "\(prefix) · \(Self.networkTitle(targetNetwork)): \(status.usdcBalanceDisplay) · \(status.ethBalanceDisplay). Fund with USDC + ETH to lock live escrow."
            } else {
                "Checked \(Self.networkTitle(targetNetwork)) · \(status.usdcBalanceDisplay) · \(status.ethBalanceDisplay)"
            }
            walletFeedback = ArkhaiInlineFeedback(text: text, tone: .ready)
        } catch {
            guard epochs.isCurrent(tok, for: .wallet) else { return }
            if let prefix = creationPrefix {
                walletFeedback = ArkhaiInlineFeedback(
                    text: "\(prefix). Couldn’t check \(Self.networkTitle(targetNetwork)) balance yet: \(error.localizedDescription)",
                    tone: .attention
                )
            } else {
                walletFeedback = ArkhaiInlineFeedback(
                    text: "Couldn’t check \(Self.networkTitle(targetNetwork)): \(error.localizedDescription)",
                    tone: .blocked
                )
            }
        }
    }

    func fetchLiveListings(registryUrl: String, readApiKey: String, hours: Int, forceRefresh: Bool = false) async {
        let tok = epochs.begin(.orderbook)
        isFetchingListings = true
        registryFeedback = nil
        defer { isFetchingListings = false }
        guard settings.effectiveSecurityProfile == .privateCloud, !settings.offlineSessionEnforced else {
            registryFeedback = ArkhaiInlineFeedback(
                text: "Live registry reads use direct HTTPS in Private Cloud. Switch off Local only, Anon only, or Offline Session, or load example offers below.",
                tone: .attention,
                offerPrivacySettings: true,
                offerExampleFallback: true
            )
            return
        }
        let targetUrl = registryUrl.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? Self.defaultRegistryUrl
            : registryUrl.trimmingCharacters(in: .whitespacesAndNewlines)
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
            let dropNote = book.droppedInjectionCount > 0 ? " (\(book.droppedInjectionCount) unsafe rows filtered)" : ""
            if book.listings.isEmpty {
                registryFeedback = ArkhaiInlineFeedback(
                    text: "Connected to \(targetUrl), but 0 open GPU listings are published right now.\(dropNote) Try Example Offers below to test the full escrow flow.",
                    tone: .attention,
                    offerExampleFallback: true
                )
            } else {
                registryFeedback = ArkhaiInlineFeedback(
                    text: "Loaded \(ArkhaiDraft.plural(book.listings.count, singular: "open listing")) from \(targetUrl)\(book.fromCache ? " (cached)" : "")\(dropNote).",
                    tone: .ready
                )
            }
        } catch {
            guard epochs.isCurrent(tok, for: .orderbook) else { return }
            registryFeedback = ArkhaiInlineFeedback(
                text: "\(error.localizedDescription). Enter another SCM Registry HTTPS URL above, or load Example Offers below.",
                tone: .attention,
                offerExampleFallback: true
            )
        }
    }

    func routeIntent(vramGb: Int, hours: Int, budgetCents: Int, privateWeights: Bool, dedicatedVm: Bool) async {
        let tok = epochs.begin(.route)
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
            "reference": reference,
            "gpu": gpu,
            "gpuCount": max(1, count),
            "hours": max(1, hours),
            "hourlyVmCents": max(1, hourlyVmCents),
            "feesCents": max(0, feesCents),
            "chainId": Self.chainId(for: net),
            "liveBroadcast": liveBroadcast,
        ]) { (deal: AlkahestDealDTO) in
            signingDeal = deal
            return deal.isLive
                ? "Ready to lock on \(Self.networkTitle(deal.network)). Review terms and approve with Touch ID."
                : "Escrow ready to review in simulation mode."
        }
    }

    func approveStepA(deal: AlkahestDealDTO) async {
        let tok = epochs.begin(.snapshot)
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
        let tok = epochs.begin(.snapshot)
        await runEscrowBusy {
            let amount = ArkhaiDraft.usd(Int(clamping: deal.totalCents))
            try await OwnerAuth.authenticateForSigning(reason: "Approve Arkhai simulated escrow cap \(amount) for \(deal.dealId)", bypassGrace: true)
            let env: ArkhaiSnapshotEnvelope<AlkahestDealDTO> = try await call("arkhai.approve_step_b", extra: [
                "dealId": deal.dealId, "expectedDigestB": deal.approvalDigestB, "ownerAuthVerified": true,
                "liveBroadcast": false, "includeSnapshot": true,
            ])
            signingDeal = nil
            guard epochs.isCurrent(tok, for: .snapshot) else { return }
            snapshot = env.snapshot
            statusMessage = "Simulated escrow locked. No funds left your wallet."
        }
    }

    private func runAuthenticatedLiveWalletOp<R: Decodable & Sendable>(
        op: String,
        authReason: String,
        extra: [String: Any],
        onSuccess: (R) -> String?
    ) async {
        let tok = epochs.begin(.snapshot)
        await runEscrowBusy {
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
            if let termsBlock = ArkhaiWalletPolicy.liveSigningBlockReason(walletTermsAccepted: settings.walletTermsAccepted) {
                throw NSError(domain: "Arkhai", code: 1, userInfo: [NSLocalizedDescriptionKey: termsBlock])
            }
            guard settings.effectiveSecurityProfile == .privateCloud, !settings.offlineSessionEnforced else {
                throw NSError(domain: "Arkhai", code: 4, userInfo: [NSLocalizedDescriptionKey: "Security profile changed during verification. Review again."])
            }
            guard let freshWallet = await resolveSigningWallet(), freshWallet.address.caseInsensitiveCompare(wallet.address) == .orderedSame else {
                throw NSError(domain: "Arkhai", code: 5, userInfo: [NSLocalizedDescriptionKey: "Active EVM wallet changed during verification. Review again."])
            }
            let dir = Launch.layout.support.path
            let profile = settings.effectiveSecurityProfile.rawValue
            let offline = settings.offlineSessionEnforced
            let addr = freshWallet.address
            let kind = freshWallet.kind
            let baseExtra = try JSONSerialization.data(withJSONObject: extra)
            let outData: Data = try await Task.detached(priority: .userInitiated) {
                var keyData = try kind.loadKey()
                defer { Places.zeroize(&keyData) }
                var params = (try JSONSerialization.jsonObject(with: baseExtra) as? [String: Any]) ?? [:]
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
            let msg = onSuccess(env.result)
            guard epochs.isCurrent(tok, for: .snapshot) else { return }
            snapshot = env.snapshot
            statusMessage = (msg?.isEmpty == false) ? msg : nil
        }
    }

    func authenticateAndLockLiveEscrow(deal: AlkahestDealDTO) async {
        struct LiveLockResp: Decodable, Sendable {
            let deal: AlkahestDealDTO
            struct Broadcast: Decodable, Sendable { let escrowTxHash: String?; let approveTxHash: String?; let confirmed: Bool; let status: String }
            let broadcast: Broadcast
        }
        let amount = ArkhaiDraft.usd(Int(clamping: deal.totalCents))
        let netLabel = Self.networkTitle(deal.network)
        await runAuthenticatedLiveWalletOp(
            op: "arkhai.live_lock_escrow",
            authReason: "Lock \(amount) USDC in live Alkahest escrow on \(netLabel) for \(deal.dealId)",
            extra: ["dealId": deal.dealId, "expectedDigestB": deal.approvalDigestB]
        ) { (resp: LiveLockResp) -> String? in
            signingDeal = nil
            switch resp.broadcast.status {
            case "confirmed":
                return "Escrow locked on \(netLabel)."
            case "approvePending":
                return "USDC approval submitted on \(netLabel). Check status, then lock escrow once confirmed."
            case "approveReverted", "reverted":
                self.errorMessage = "Transaction reverted on \(netLabel). Your USDC remained in your wallet."
                return nil
            default:
                return "Transaction submitted on \(netLabel). Check status in a moment."
            }
        }
    }

    func authenticateAndReclaimLiveEscrow(deal: AlkahestDealDTO) async {
        struct LiveReclaimResp: Decodable, Sendable {
            let deal: AlkahestDealDTO
            struct Broadcast: Decodable, Sendable { let reclaimTxHash: String; let confirmed: Bool; let status: String }
            let broadcast: Broadcast
        }
        busyDealId = deal.dealId
        defer { busyDealId = nil }
        await runAuthenticatedLiveWalletOp(
            op: "arkhai.live_reclaim_escrow",
            authReason: "Reclaim expired Alkahest USDC escrow on \(Self.networkTitle(deal.network)) for \(deal.dealId)",
            extra: ["dealId": deal.dealId]
        ) { (resp: LiveReclaimResp) -> String? in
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
        busyDealId = dealId
        defer { busyDealId = nil }
        await runSnapshot("arkhai.reconcile_onchain", extra: ["dealId": dealId]) { (resp: RecResp) in
            let uidNote = resp.receipt.escrowUid.map { " · UID \($0.prefix(14))…" } ?? ""
            let msg = "Receipt \(resp.receipt.txHash.prefix(12))… is \(resp.receipt.status)\(uidNote)."
            dealFeedbackById[dealId] = ArkhaiInlineFeedback(text: msg, tone: resp.receipt.status == "reverted" ? .blocked : .ready)
            return msg
        }
    }

    func verifyHardware(dealId: String, rawText: String) async {
        busyDealId = dealId
        defer { busyDealId = nil }
        await runSnapshot("arkhai.verify_hardware", extra: ["dealId": dealId, "rawText": rawText]) { (updated: AlkahestDealDTO) in
            let passed = updated.hardwareReport?.passed == true
            let msg = passed
                ? "Hardware verified. Proof and receipt are ready to copy."
                : "Hardware mismatch detected. Escrow is eligible for full reclaim."
            dealFeedbackById[dealId] = ArkhaiInlineFeedback(text: msg, tone: passed ? .ready : .blocked)
            return msg
        }
    }

    func settleOrReclaim(dealId: String, action: String) async {
        busyDealId = dealId
        defer { busyDealId = nil }
        await runSnapshot("arkhai.settle_or_reclaim", extra: ["dealId": dealId, "action": action]) { (u: AlkahestDealDTO) in
            let msg = u.stage == "reclaimed" ? "Simulated escrow reclaimed ($0 loss)." : "Simulated escrow settled."
            dealFeedbackById[dealId] = ArkhaiInlineFeedback(text: msg, tone: .ready)
            return msg
        }
    }

    func resolveProposal(proposalId: String, approve: Bool) async {
        struct ResolveResp: Decodable, Sendable { let deal: AlkahestDealDTO? }
        await runSnapshot("arkhai.resolve_proposal", extra: ["proposalId": proposalId, "approve": approve]) { (resp: ResolveResp) in
            if let deal = resp.deal {
                signingDeal = deal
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
            signingDeal = nil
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
