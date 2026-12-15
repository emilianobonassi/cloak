import AppKit
import CloakChat
import CloakControl
import CloakDoor
import CloakFFI
import CloakSupervisor
import Foundation
import Observation
import Synchronization
import UniformTypeIdentifiers

private struct TMImportWalletReq: Encodable, Sendable { let dataDir, privateKeyHex: String }
private struct TMTaskSubReq: Encodable, Sendable { let dataDir, taskId, submissionId: String }
private struct TMOpIDReq: Encodable, Sendable { let dataDir, opId: String }
private struct TMTaskIDReq: Encodable, Sendable { let dataDir, taskId: String }
private struct TMWalletBalanceReq: Encodable, Sendable {
    let dataDir: String
    let chainId: UInt64
    let walletAddress: String
}
private struct TMPollEventsReq: Encodable, Sendable {
    let dataDir: String
    let trackedTaskIds: [String]
}
private struct TMStageArtifactReq: Encodable, Sendable {
    let dataDir, taskId, sourcePath, fileName, mimeType, role: String
    let checks: CloakFFIRawValue
    let scrubMetadata: Bool
    let privateCorpus: [[String]]
}

/// Concurrent GCD-backed executor running blocking Rust FFI off both `@MainActor` and Swift's
/// cooperative thread pool so slow Tor/HTTPS calls never head-of-line block unrelated reads or Touch ID ops.
private final class TaskmarketFFIExecutor: Sendable {
    private let queue = DispatchQueue(label: "sh.regents.cloak.taskmarket.ffi", qos: .userInitiated, attributes: .concurrent)

    func run<T: Sendable>(_ work: @escaping @Sendable () throws -> T) async throws -> T {
        try Task.checkCancellation()
        let cancelled = Mutex(false)
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { cont in
                queue.async {
                    if cancelled.withLock({ $0 }) {
                        cont.resume(throwing: CancellationError())
                        return
                    }
                    do {
                        cont.resume(returning: try work())
                    } catch {
                        cont.resume(throwing: error)
                    }
                }
            }
        } onCancel: {
            cancelled.withLock { $0 = true }
        }
    }
}

/// Thread-safe handle registry so `nonisolated deinit` can cancel all tracked tasks cleanly under Swift 6.
private struct TMTaskBag: Sendable {
    var watcher: Task<Void, Never>?
    var sandboxTasks: [String: (runID: UUID, task: Task<Void, Never>)] = [:]
    var sandboxHoldouts: Task<Void, Never>?
    var selectedTask: Task<Void, Never>?
    var browse: Task<Void, Never>?
    var highlighted: Task<Void, Never>?
    var preview: Task<Void, Never>?

    mutating func cancelEarnReads() {
        selectedTask?.cancel()
        selectedTask = nil
        browse?.cancel()
        browse = nil
        highlighted?.cancel()
        highlighted = nil
        preview?.cancel()
        preview = nil
    }

    mutating func cancelAll() {
        watcher?.cancel()
        watcher = nil
        for (_, entry) in sandboxTasks { entry.task.cancel() }
        sandboxTasks.removeAll()
        sandboxHoldouts?.cancel()
        sandboxHoldouts = nil
        cancelEarnReads()
    }
}

@MainActor @Observable
final class TaskmarketStore {
    let settings: AppSettings
    let supervisor: Supervisor
    private let ffi = TaskmarketFFIExecutor()

    var snap: TMSnapshot?
    var walletBalance: TMWalletBalance?
    var legalStatus: TMLegalStatus?
    var combinedLegalDoc: TMCombinedLegalDocument?
    var actionQueue: [TMActionQueueItem] = []
    var actionGraph: TMActionGraphReport?
    var notice: String?
    var errorText: String?
    var activeSheet: TaskmarketSheet?
    var resumeSheetAfterOnboarding: TaskmarketSheet?
    var selectedSubTab: TaskmarketSubTab = .explore
    var externalLocalModelIDs: [String] = []
    var hasAnyConfiguredCloudRoute = false
    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    var breakUILocalModelCountOverride: Int?
    var breakUIOfflineSessionOverride: Bool?
    var breakUILegalNeedsActionOverride: Bool?
    #endif

    private static let tourCompletedKey = "sh.regents.cloak.taskmarket.tourCompleted.v1"
    var hasCompletedTour: Bool {
        get { UserDefaults.standard.bool(forKey: Self.tourCompletedKey) }
        set { UserDefaults.standard.set(newValue, forKey: Self.tourCompletedKey) }
    }

    private var inFlightCount = 0
    private var lastSyncedFields: [String: String] = [:]
    private var lastSyncedGrantExpiresAt: String??
    private var lastSyncedListed: Bool?
    private var lastSyncedAvailability: String?
    @ObservationIgnored private nonisolated let taskBag = Mutex(TMTaskBag())
    var isBusy: Bool { inFlightCount > 0 }

    // Wallet & Settings inputs
    var torPortText = ""
    var showImportWallet = false
    var showSwitchWallet = false
    var importKeyHex = ""
    var cliPathText = ""
    var cliWalletDirText = ""
    var disclosureRuleText = ""
    var existingCloakBaseWallets: [ExistingCloakBaseWallet] = []
    var advisoryReview: CloakFFI.AdvisoryDisclosureReviewDTO?
    var advisoryReviewOpID: String?
    var advisoryReviewLoading = false
    var allDetectedTools: [DetectedCodingTool] = []
    var mcpTools: [DetectedCodingTool] = []
    var wiredMcpToolIDs: Set<String> = []
    var wiringMcpToolID: String?

    // Grants, Autopilot, Watcher & withdrawal pin inputs
    var feeCapUSD = "0.50"
    var grantCategoriesText = "data-cleaning, json-extraction, csv-normalization, text-summary"
    var grantExpiryPreset: TaskmarketGrantExpiryPreset = .h24
    var grantExpiryHours = "24"
    var pinAddressText = ""
    var pinVerifyNote: String?
    var withdrawAmountUSD = "1.00"
    var legalHumanConfirmed = false
    var recoverySavedAcknowledged = false
    var autopilotMinRewardUSD = "3.00"
    var autopilotMinMarginText = "80"

    // Browse, Filters, Sort & Master–Detail Selection
    var browseModeFilter = ""
    var browseSearchQuery = ""
    var browseSort: TaskmarketSortOption = .defaultOrder
    private(set) var browseResult: TMBrowseResult?
    private(set) var highlightedTasks: [TMTaskListing] = []
    private(set) var highlightedError: String?
    private var submittedQuery = ""
    private var readTokens: [String: UUID] = [:]

    var selectedTaskID: String?
    var selectedTaskBundle: TMTaskDetailBundle?
    var selectedTaskError: String?
    var privateAccessPassword = ""
    private(set) var unlockingPrivateTaskID: String?
    var unlockingPrivateTask: Bool { unlockingPrivateTaskID != nil }
    private var unlockedPrivateTaskIDs: Set<String> = []
    var detailOpenNonce: Int = 0

    var loadingBrowse: Bool { readTokens["browse"] != nil }
    var loadingHighlighted: Bool { readTokens["highlight"] != nil }
    var loadingDetail: Bool { readTokens["detail"] != nil || readTokens["selectedTask"] != nil }
    var loadingLegalDoc: Bool { readTokens["legalDoc"] != nil }
    var loadingMyWork: Bool { readTokens["myWork"] != nil }
    var loadingAgentProfile: Bool { readTokens["agentProfile"] != nil }
    var browseError: String?
    var detailError: String?

    // Wave B: Identity, Storefront, Vaults, Wakeup Filters & My Work Overview
    var agentProfile: TMAgentProfile?
    var displayNameDraft = ""
    var listingListed = false
    var listingAvailability = "available"
    var listingDescription = ""
    var listingSpecialtiesText = ""
    var listingRolesText = "worker"
    var listingCapacityText = "2"
    var sponsoredVaults: TMSponsoredVaultsOverview?
    var wakeupFilters: [TMWakeupFilterRow] = []
    var newWakeupName = ""
    var newWakeupMode = ""
    var newWakeupMinRewardUSD = "2.00"
    var newWakeupTagsText = ""
    var myWorkOverview: TMMyWorkOverview?

    // Wave B: Mode Composer Inputs
    var bidAmountUSD = "1.00"
    var bidNote = ""
    var pitchSummary = ""
    var pitchPriceUSD = ""
    var topUpAmountUSD = "5.00"
    var updateRewardUSD = ""
    var updateDurationHours = ""
    var appealReason = ""
    var hookCallPayloadJSON = "{}"

    // Wave B: Live Background Watcher
    private(set) var watcherRunning = false
    private(set) var isWorkbenchVisible = false
    var watcherLastPollAt: Date?
    var isWatcherActive: Bool {
        if isBreakUIActive { return snap?.config.watcherEnabled ?? true }
        return watcherRunning && snap?.networkGate.allowed == true && (snap?.config.watcherEnabled ?? true)
    }

    // Wave C: Pi MicroVM Autonomous Solver, Auto-Detected Deliverables, Rich Previews & Sandboxed Holdout Verdicts
    var sandboxRuns: [String: TMSandboxRunState] = [:]
    var workspaceFilesByTask: [String: [TMWorkspaceDeliverable]] = [:]
    var artifactPreviews: [String: TMArtifactPreview] = [:]
    @ObservationIgnored private var artifactPreviewOrder: [String] = []
    var selectedPreviewArtifactID: String?
    var loadingPreviewArtifactID: String?
    var previewError: String?
    var sandboxHoldoutVerdicts: [TMSandboxHoldoutVerdict] = []
    var runningSandboxHoldouts = false

    // Post task draft + Clean-Room ("Auto-Redact Company Names & Secrets") & Hidden Auto-Grading Tests
    var postDescription = "" {
        didSet {
            if let cr = cleanRoomResult, postDescription != cr.abstractedBrief {
                cleanRoomResult = nil
                cleanRoomOriginalBackup = nil
            }
        }
    }
    var postRewardUSD = "1.00"
    var postFeeUSD = "0.05"
    var postDurationHours = "24"
    var postTags = "data-cleaning, json-extraction"
    var postChain: TaskmarketNetwork = .base
    var postMode = "claim"
    var postTermsPreset: TaskmarketTermsPreset = .standard
    var autoRedactEnabled = false
    var cleanRoomAliasText = ""
    var cleanRoomStripComments = true
    var cleanRoomOriginalBackup: String?
    var cleanRoomResult: TMCleanRoomAbstractResult?
    var holdoutItems: [TMHoldoutDraftItem] = []
    var holdoutThresholdPct = "100"
    var newHoldoutKind = "jsonPointerEquals"
    var newHoldoutLabel = ""
    var newHoldoutTarget = "/metrics/score"
    var newHoldoutExpected = ""
    var newHoldoutMax = ""
    var newHoldoutGlob = ""

    // Review submissions draft + Quarantined Holdout / Clean-Room De-Abstraction
    var reviewTaskID = "" {
        didSet {
            if oldValue != reviewTaskID { resetReviewResults() }
        }
    }
    private(set) var reviewList: TMSubmissionsRes?
    var selectedSubmission: TMSubmissionSummary? {
        didSet {
            if oldValue?.id != selectedSubmission?.id { reviewFeedback = "" }
            clearSelectedSubmissionState()
        }
    }
    var reviewedManifest: TMSubmissionManifest?
    var quarantinedReport: TMQuarantinedReport?
    var deabstractProjectRoot = "" {
        didSet { if oldValue != deabstractProjectRoot { clearPreview() } }
    }
    var deabstractResult: TMCleanRoomDeabstractResult?
    var reintegrationOutcome: TMStagedApplyOutcome?
    var reviewEscrowUSD = "1.00"
    var reviewFeeUSD = "0.05"
    var reviewFeedback = ""
    private var reviewVersion = UUID()

    // Manual operation & artifact staging draft
    var manualAction: TaskmarketManualAction = .claimTask
    var actionTaskID = ""
    var actionWorker = ""
    var actionNote = ""
    var actionArtifactID = ""
    var actionEscrowUSD = "0.00"
    var actionFeeUSD = "0.05"
    var stageTaskID = ""
    var stageCheckKind = "nonEmptyText"
    var stageRole: TaskmarketArtifactRole = .final
    var stageScrubMetadata = true

    // Playbook outcome draft + LoRA Flywheel & Anti-Basin Dead-End state
    var outcomeTaskID = ""
    var outcomeCategory = "json-extraction"
    var outcomeTags = ""
    var outcomeModelID = "inkling-mini-ora-2.6bpw"
    var outcomeAdapterID = ""
    var outcomeAccepted = true
    var outcomeRating = "90"
    var outcomeNetUSD = "1.00"
    var outcomeBonusUSD = "0.00"
    var outcomeCloudUSD = "0.00"
    var outcomeFeesUSD = "0.02"
    var outcomeSecs = "60"
    var outcomeNotes = ""
    var loraPrepReport: TMLoraFlywheelPrep?
    var promoteCategory = ""
    var promoteBaseModel = ""
    var promoteAdapterID = ""
    var promoteBasePass = "70"
    var promoteAdapterPass = "88"
    var promoteBaseTps = "25"
    var promoteAdapterTps = "24"
    var lastPromotionSummary: String?
    var deadEndScope = ""
    var deadEndTitle = ""
    var deadEndApproach = ""
    var deadEndSymptom = ""
    var deadEndRule = ""
    var deadEndTags = ""

    init(settings: AppSettings, supervisor: Supervisor) {
        self.settings = settings
        self.supervisor = supervisor
        if let cur = settings.answerModel, !cur.isEmpty { self.outcomeModelID = cur }
    }

    deinit {
        taskBag.withLock { $0.cancelAll() }
    }

    // MARK: - Derived State

    private var isBreakUIActive: Bool {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        return BreakUIStore.shared.isActive
        #else
        return false
        #endif
    }

    private static func splitCSV(_ raw: String) -> [String] {
        raw.split(separator: ",")
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
    }

    private func workspaceURL(for taskID: String) -> URL {
        let safeID = String(taskID.map {
            ($0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-" || $0 == "_")) ? $0 : "_"
        }.prefix(64))
        return URL(fileURLWithPath: dataDir).appendingPathComponent("taskmarket/workspaces/\(safeID)", isDirectory: true)
    }

    private func workspaceCheckJSON(for taskID: String) -> String {
        let fallback = TaskmarketHelpers.checkSpecJSON(for: stageCheckKind)
        guard let checksData = try? Data(contentsOf: workspaceURL(for: taskID).appendingPathComponent("CHECKS.json")),
              let root = try? JSONSerialization.jsonObject(with: checksData) as? [String: Any],
              let list = root["checks"] as? [[String: Any]], !list.isEmpty,
              let encoded = try? JSONSerialization.data(withJSONObject: list),
              let str = String(data: encoded, encoding: .utf8)
        else { return fallback }
        return str
    }

    private func presentPanel(_ panel: NSSavePanel) async -> NSApplication.ModalResponse {
        NSApp.activate(ignoringOtherApps: true)
        if let win = NSApp.keyWindow { return await panel.beginSheetModal(for: win) }
        return await panel.begin()
    }

    var dataDir: String { Launch.layout.support.path }
    var hostRamGiB: UInt64 { max(1, UInt64(ProcessInfo.processInfo.physicalMemory / (1024 * 1024 * 1024))) }
    var isOfflineSessionActive: Bool {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let ov = breakUIOfflineSessionOverride { return ov }
        #endif
        return settings.offlineSessionEnforced
    }
    var builtInInstalledModelIDs: [String] {
        (AppDelegate.current?.downloads ?? []).filter { $0.state == .installed }.map(\.model.name)
    }
    var installedModelIDs: [String] {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let overrideCount = breakUILocalModelCountOverride {
            return overrideCount == 0 ? [] : (0..<overrideCount).map { "qwen3-coder-30b-q4-\($0)" }
        }
        #endif
        var seen = Set<String>()
        var out: [String] = []
        for id in builtInInstalledModelIDs + externalLocalModelIDs {
            let trimmed = id.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty, seen.insert(trimmed).inserted { out.append(trimmed) }
        }
        if let ext = AppSettings.externalLocalSelection(in: .standard),
           !ext.modelID.isEmpty, seen.insert(ext.modelID).inserted {
            out.append(ext.modelID)
        }
        #if DARKBLOOM
        if let dm = AppDelegate.current?.madeDarkbloomMode, dm.isOn {
            for id in dm.activeServingModelIDs where !id.isEmpty && seen.insert(id).inserted {
                out.append(id)
            }
        }
        #endif
        return out
    }
    var interruptedOps: [TMOp] { (snap?.operations ?? []).filter { TaskmarketHelpers.isRecoverable($0.phase) } }
    var pendingApprovals: [TMOp] { (snap?.operations ?? []).filter { $0.phase == "prepared" || $0.phase == "approved" } }
    var unreadEventCount: Int { snap?.queuedNotificationIds?.count ?? 0 }
    var auditBadgeCount: Int { pendingApprovals.count + interruptedOps.count }
    var vaultWalletSealed: Bool { snap?.walletStatus?.keyStoredInVault == true }
    var walletAddr: String? { snap?.walletStatus?.walletAddress ?? snap?.config.wallet.walletAddress }
    var activeChainID: UInt64 { snap?.config.chainId ?? TaskmarketNetwork.base.rawValue }
    var activePin: TMPin? { snap?.config.withdrawalPins[String(activeChainID)] }
    var isBaseSepoliaTesting: Bool { activeChainID == TaskmarketNetwork.baseSepolia.rawValue || activeChainID == TaskmarketNetwork.tempoModerato.rawValue }
    var legalAccepted: Bool { legalStatus != nil ? (legalStatus?.accepted == true) : (snap?.hasLegalReceipt == true) }
    var legalIsDraftNotRequired: Bool { legalStatus?.isDraftNotRequired == true }
    var legalNeedsAction: Bool {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let ov = breakUILegalNeedsActionOverride { return ov }
        #endif
        return isLegalAcceptanceError || (legalStatus.map { !$0.accepted && $0.isEnforcementEnabled && $0.isAcceptanceAvailable } ?? false)
    }
    var isPaused: Bool { snap?.config.paused == true }
    var isWorkerPaused: Bool { snap?.config.workerPaused == true }
    var activeCommitmentCount: Int {
        max(snap?.config.projectAuthority?.activeTaskIds.count ?? 0, activeCommitments.count)
    }
    var maxActiveCommitments: Int {
        max(1, snap?.config.grant.maxActiveCommitments ?? 1)
    }
    var commitmentCapReached: Bool {
        activeCommitmentCount >= maxActiveCommitments
    }
    var grantExpired: Bool {
        guard let iso = snap?.config.grant.expiresAt, let expDate = CloakISO8601.parse(iso) else { return false }
        return Date.now >= expDate
    }
    var feeAllowanceRemainingMicroUsd: UInt64 {
        let cap = snap?.config.grant.rollingFeeAllowanceMicroUsd ?? 0
        let spent = snap?.config.grant.feeSpentMicroUsd ?? 0
        return cap > spent ? cap - spent : 0
    }
    var feeAllowanceExhausted: Bool {
        guard let g = snap?.config.grant, g.rollingFeeAllowanceMicroUsd > 0 else { return false }
        return g.feeSpentMicroUsd >= g.rollingFeeAllowanceMicroUsd
    }

    func isMyTask(_ summary: TMRichTaskSummary) -> Bool {
        guard let me = TaskmarketHelpers.nonEmpty(walletAddr),
              let req = TaskmarketHelpers.nonEmpty(summary.settlement.requester)
        else { return false }
        return me.caseInsensitiveCompare(req) == .orderedSame
    }

    func effectiveEligibility(for summary: TMRichTaskSummary, unlocked: Bool) -> TMEligibility {
        TaskmarketHelpers.effectiveEligibility(for: summary, unlocked: unlocked)
    }

    func isPrivateTaskUnlocked(_ taskID: String) -> Bool {
        unlockedPrivateTaskIDs.contains("\(activeChainID)|\(taskID)")
            || (selectedTaskBundle?.id == taskID && selectedTaskBundle?.privateAccessUnlocked == true)
    }

    func checkBalanceSufficiency(requiredMicro: UInt64) -> TMBalanceCheck {
        if let err = walletBalance?.rpcError, !err.isEmpty {
            return .unavailable(err)
        }
        guard requiredMicro > 0, let bal = walletBalance, bal.rpcError == nil else {
            return .ok
        }
        if bal.stableMicroUsd < requiredMicro {
            let netName = (TaskmarketNetwork(rawValue: bal.chainId) ?? .base).name
            return .insufficient(
                requiredMicro: requiredMicro,
                availableMicro: bal.stableMicroUsd,
                symbol: bal.stableSymbol,
                networkName: netName
            )
        }
        return .ok
    }
    var activeApprovalOp: TMOp? {
        guard case .approval(let op) = activeSheet else { return nil }
        return snap?.operations.first(where: { $0.opId == op.opId }) ?? op
    }
    var isLegalAcceptanceError: Bool {
        if activeApprovalOp?.errorClass == "legalAcceptanceRequired" { return true }
        return (snap?.operations ?? []).first?.errorClass == "legalAcceptanceRequired"
            || (errorText?.localizedCaseInsensitiveContains("legal_acceptance_required") ?? false)
    }

    var legalUpdateNotice: String? {
        let ver = legalStatus?.currentBundleVersion ?? combinedLegalDoc?.bundleVersion
        if legalStatus?.enforcementActivated == true || combinedLegalDoc?.enforcementActivatedSinceCache == true {
            return "Taskmarket activated legal signing for \(ver ?? "latest"). Review & sign terms."
        }
        if legalStatus?.versionChanged == true || combinedLegalDoc?.versionChangedSinceCache == true {
            return "Taskmarket published updated legal terms (\(ver ?? "new"))."
        }
        return nil
    }

    var sortedBrowseTasks: [TMTaskListing] {
        let base = browseResult?.tasks ?? []
        switch browseSort {
        case .defaultOrder:
            return base
        case .highestNet:
            return base.sorted { a, b in
                let an = a.summary.netRewardUnknown == true ? 0 : a.summary.netRewardMicroUsd
                let bn = b.summary.netRewardUnknown == true ? 0 : b.summary.netRewardMicroUsd
                if an != bn { return an > bn }
                return a.summary.rewardMicroUsd > b.summary.rewardMicroUsd
            }
        case .expiringSoon:
            return base.sorted { a, b in
                let ax = a.summary.expiryRemainingSecs ?? Int64.max
                let bx = b.summary.expiryRemainingSecs ?? Int64.max
                let aPos = ax > 0, bPos = bx > 0
                if aPos != bPos { return aPos }
                return ax < bx
            }
        }
    }

    var activeCommitments: [TMOp] {
        TaskmarketHelpers.activeCommitments(from: snap?.operations ?? [], chainID: activeChainID)
    }

    var totalLocalNetProfitMicroUsd: Int64 {
        (snap?.modelLeaderboard ?? []).reduce(Int64(0)) { TaskmarketHelpers.saturatingAdd($0, $1.totalNetProfitMicroUsd) }
    }

    var hasCorruptSpendLedger: Bool { snap?.lastSpendPersistenceError != nil || snap?.spendSnapshot?.corruption != nil }
    var agentMcpEndpoint: String { "http://127.0.0.1:\(settings.doorPort)/v1/context/mcp" }
    var agentMcpConfigJSON: String {
        """
        {
          "mcpServers": {
            "cloak-taskmarket": {
              "type": "http",
              "url": "\(agentMcpEndpoint)",
              "headers": { "Authorization": "Bearer <YOUR_CLOAK_APP_KEY>" }
            }
          }
        }
        """
    }
    var agentCliQuickstart: String {
        """
        cloak taskmarket status
        cloak taskmarket browse
        cloak taskmarket workspace --task-id <TASK_ID>
        cloak taskmarket stage --task-id <TASK_ID> --file ./out.csv
        cloak taskmarket propose --kind submitWork --task-id <TASK_ID> --artifact-id <ARTIFACT_ID>
        """
    }

    // MARK: - Lifecycle, Browse-First Boot & Live Watcher

    private var networkPolicyAllowsWatcher: Bool {
        settings.effectiveSecurityProfile == .privateCloud && !settings.offlineSessionEnforced
    }

    func setWorkbenchVisible(_ visible: Bool) {
        isWorkbenchVisible = visible
        if visible {
            startWatcherIfNeeded()
        } else {
            stopWatcher()
            invalidateEarnReads()
            privateAccessPassword = ""
        }
    }

    func syncProfileAndLoad(refresh: Bool = false, background: Bool = false) async {
        if isBreakUIActive { return }
        if !networkPolicyAllowsWatcher {
            stopWatcher()
            cancelAllSandboxRuns()
            cancelSandboxHoldouts()
        }
        let dir = dataDir
        let profile = settings.effectiveSecurityProfile.rawValue
        let offline = settings.offlineSessionEnforced
        let port = UInt16(torPortText.trimmingCharacters(in: .whitespacesAndNewlines))
        let torUnix = supervisor.torSocket
        await runFFI(background: background) {
            struct P: Encodable {
                let dataDir, securityProfile: String
                let offlineSessionEnforced: Bool
                let torSocksPort: UInt16?
                let torSocksUnixPath: String?
            }
            return try CloakFFI.invoke(
                "taskmarket.update_config",
                params: P(
                    dataDir: dir,
                    securityProfile: profile,
                    offlineSessionEnforced: offline,
                    torSocksPort: port,
                    torSocksUnixPath: torUnix
                )
            ) as TMSnapshot
        } onSuccess: { s in
            if isBreakUIActive { return }
            applySnapshot(s)
            await refreshLocalAndCloudReadiness()
            await discoverExistingCloakBaseWallets()
            await refreshMcpHarnesses()
            if isBreakUIActive { return }
            if s.networkGate.allowed && networkPolicyAllowsWatcher {
                await refreshLiveMarketData(
                    chainID: s.config.chainId,
                    browse: refresh || browseResult == nil,
                    bypassCache: refresh,
                    balanceBackground: background
                )
            } else {
                stopWatcher()
            }
            await refreshActionGraph()
        }
    }

    private func refreshLiveMarketData(chainID: UInt64, browse: Bool, bypassCache: Bool, balanceBackground: Bool) async {
        if walletAddr != nil { await refreshWalletBalance(background: balanceBackground) }
        await loadLegalStatusQuietly()
        // Browse-first: always load public live tasks when the network gate allows it,
        // without gating public browsing behind `config.enabled` or wallet setup.
        await refreshEarn(on: chainID, browse: browse, bypassCache: bypassCache)
        if walletAddr != nil {
            await loadMyWorkOverview(background: true)
            await loadAgentProfile(bypassCache: bypassCache, background: true)
        }
        startWatcherIfNeeded()
    }

    func endOfflineSessionAndSync() async {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if BreakUIStore.shared.isActive {
            breakUIOfflineSessionOverride = false
            return
        }
        #endif
        settings.offlineSessionEnforced = false
        notice = "Ended Offline Session. Syncing Taskmarket…"
        await syncProfileAndLoad(refresh: true)
    }

    func refreshLocalAndCloudReadiness() async {
        let discovered = await Task.detached(priority: .utility) {
            await LocalServerDiscovery.discover(includeAuxiliary: true).map(\.modelID)
        }.value
        externalLocalModelIDs = discovered
        let (_, hasCloud) = await preferredSandboxDoorRoute()
        hasAnyConfiguredCloudRoute = hasCloud
    }

    func preferredSandboxDoorRoute() async -> (route: Door.MacRoute, hasCloudRoute: Bool) {
        let canUse: (Door.MacRoute) -> Bool = { AppSettings.doorRouteRefusal(for: $0, in: .standard) == nil }
        let hasAddr: (@Sendable () async throws -> String?) async -> Bool = { fetch in
            !((try? await fetch()) ?? "").isEmpty
        }
        if canUse(.venice) {
            if ProviderKeychain.venice.hasSync() { return (.venice, true) }
            if await hasAddr({ try await VeniceWalletKeychain.address() }) { return (.venice, true) }
        }
        if canUse(.surplus) {
            if ProviderKeychain.surplus.hasSync() { return (.surplus, true) }
            if await hasAddr({ try await SurplusWalletKeychain.address() }) { return (.surplus, true) }
        }
        if canUse(.near) && ProviderKeychain.near.hasSync() { return (.near, true) }
        if canUse(.tempo), await hasAddr({ try await WalletKeychain.address() }) { return (.tempo, true) }
        if canUse(.zkapi) && settings.doorPayment == .zkapi { return (.zkapi, true) }
        return (.local, false)
    }

    func openCloakIncognitoForSandbox() {
        AppDelegate.current?.turnDoor()
        Task {
            await AppDelegate.current?.door.open()
            await refreshActionGraph()
        }
        notice = "Opening Cloak Incognito gateway…"
    }

    func refreshActionGraph() async {
        if isBreakUIActive { return }
        let token = beginRead("actionGraph")
        defer { endRead("actionGraph", token) }
        let dir = dataDir
        let bundle = selectedTaskBundle
        let summary = bundle?.detail.summary
        let rec = bundle?.recommendation
        let taskID = summary?.id
        let taskArtifacts = taskID.map { tid in (snap?.artifacts ?? []).filter { $0.taskId == tid } } ?? []
        let hasSecretBlocked = taskArtifacts.contains { $0.leakScan.secretCount > 0 }
        let hasChecksFailed = taskArtifacts.contains { !$0.checkReport.passed }
        let anyStagedReady = taskArtifacts.contains { $0.checkReport.passed && $0.leakScan.secretCount == 0 }
        let effElig = summary.map { effectiveEligibility(for: $0, unlocked: bundle?.privateAccessUnlocked == true) }
        let entryEligible: Bool? = if let ec = bundle?.entryCheck {
            ec.eligible && (effElig?.eligible ?? true)
        } else {
            effElig?.eligible
        }
        var entryReasons = effElig?.reasons ?? []
        if let ec = bundle?.entryCheck, !ec.eligible, let r = TaskmarketHelpers.nonEmpty(ec.reason), !entryReasons.contains(r) {
            entryReasons.append(r)
        }
        let input = TMActionGraphInput(
            dataDir: dir,
            offlineSessionEnforced: isOfflineSessionActive,
            localModelsInstalled: installedModelIDs.count,
            selectedModel: settings.answerModel,
            recommendedModelId: rec?.modelId,
            recommendedModelInstalled: rec?.installed ?? false,
            recommendedModelFitsHardware: rec?.fitsHardware ?? false,
            cloudAiReady: hasAnyConfiguredCloudRoute,
            connectedMcpCount: wiredMcpToolIDs.count,
            microvmRunning: supervisor.phase == .running,
            doorOpen: AppDelegate.current?.door.state == .open,
            walletBalanceMicroUsd: walletBalance?.rpcError == nil ? walletBalance?.stableMicroUsd : nil,
            walletBalanceRpcError: walletBalance?.rpcError,
            legalAccepted: legalStatus?.accepted ?? snap?.hasLegalReceipt,
            legalEnforcementEnabled: legalStatus?.isEnforcementEnabled,
            legalVersionChanged: legalStatus?.versionChanged == true || combinedLegalDoc?.versionChangedSinceCache == true,
            taskId: taskID,
            taskChainId: summary?.chainId,
            taskMode: summary?.effectiveMode,
            taskExpired: summary?.expiryRemainingSecs.map { $0 <= 0 } ?? false,
            submissionWindowOpen: summary?.submissionWindowOpen,
            taskIsPrivate: summary?.isProtected == true,
            privateUnlocked: bundle?.privateAccessUnlocked == true,
            taskHasEvaluator: TaskmarketHelpers.nonEmpty(summary?.settlement.evaluator) != nil,
            entryEligible: entryEligible,
            entryReasons: entryReasons,
            stagedArtifactCount: taskID != nil ? taskArtifacts.count : nil,
            stagedReady: taskArtifacts.isEmpty ? nil : anyStagedReady,
            stagedSecretBlocked: hasSecretBlocked,
            stagedChecksFailed: hasChecksFailed,
            requiredEscrowMicroUsd: 0,
            requiredFeeMicroUsd: TaskmarketHelpers.parseMicro(actionFeeUSD)
        )
        if let report: TMActionGraphReport = try? await ffi.run({
            try CloakFFI.invoke("taskmarket.evaluate_action_graph", params: input)
        }), isCurrentRead("actionGraph", token) {
            actionGraph = report
        }
    }

    func executeRecoveryAction(_ blocker: TMActionBlocker) {
        switch blocker.recoveryAction {
        case "DISABLE_OFFLINE_SESSION":
            Task { await endOfflineSessionAndSync() }
        case "SWITCH_SECURITY_PROFILE_TO_PRIVATE_CLOUD":
            AppDelegate.current?.showSettings(on: .general)
        case "START_TOR_OR_WAIT_FOR_BOOTSTRAP":
            settings.tokenTor = true
            _ = supervisor.send(.start)
            notice = "Starting Cloak Tor…"
        case "ACKNOWLEDGE_AND_RESET_CORRUPT_LEDGER_IN_DESKTOP":
            Task { await resetCorruptSpendLedger() }
        case "OPEN_CLOAK_TASKMARKET_SETUP_WALLET", "UNLOCK_OS_KEYRING_OR_REIMPORT_WALLET":
            openTour()
        case "ENABLE_TASKMARKET_IN_SETTINGS":
            Task { _ = await patchConfig(enabled: true) }
        case "RESUME_TASKMARKET_EARNING":
            Task { _ = await patchConfig(paused: false, workerPaused: false) }
        case "REVIEW_AND_SIGN_LEGAL_TERMS_IN_DESKTOP":
            openLegalConsent()
        case "RENEW_OR_RAISE_DEVICE_GRANT_FEE_ALLOWANCE":
            if grantExpired {
                Task { await renewGrant24h() }
            } else {
                selectedSubTab = .setup
            }
        case "COMPLETE_OR_FORFEIT_ACTIVE_TASK_OR_RAISE_CAP":
            selectedSubTab = .myWork
        case "SWITCH_TASKMARKET_NETWORK":
            let target = selectedTaskBundle?.detail.summary.network ?? .base
            Task { await switchNetwork(to: target) }
        case "RETRY_WALLET_BALANCE":
            Task { await refreshWalletBalance() }
        case "FUND_TASKMARKET_WALLET":
            if let addr = TaskmarketHelpers.nonEmpty(walletAddr) {
                let shortAddr = TaskmarketHelpers.shortMiddle(addr, head: 8, tail: 6)
                copyToPasteboard(addr, label: "Copied Taskmarket deposit address (\(shortAddr)).")
            } else {
                AppDelegate.current?.showCloudAndFunds()
            }
        case "LOAD_LOCAL_MODEL_OR_FUND_CLOUD_PROVIDER", "PICK_LOCAL_MODEL":
            AppDelegate.current?.openLocalModels()
        case "START_CLOAK_INCOGNITO":
            openCloakIncognitoForSandbox()
        case "START_MICROVM":
            startSealedMicroVM()
        case "SWITCH_TO_LOCAL_MODEL_OR_RAISE_MARGIN_CAP":
            if !installedModelIDs.isEmpty {
                copyEconomyAutoModelID()
            } else {
                selectedSubTab = .setup
            }
        case "OPEN_AGENTS_SETUP", "PIN_WITHDRAWAL_ADDRESS", "REDUCE_ESCROW_OR_RAISE_CAP":
            selectedSubTab = .setup
        default:
            selectedSubTab = .setup
        }
    }

    func startWatcherIfNeeded() {
        if isBreakUIActive {
            stopWatcher()
            return
        }
        guard isWorkbenchVisible, networkPolicyAllowsWatcher,
              snap?.networkGate.allowed == true, snap?.config.watcherEnabled ?? true
        else {
            stopWatcher()
            return
        }
        let alreadyRunning = taskBag.withLock { $0.watcher != nil }
        guard !alreadyRunning else {
            watcherRunning = true
            return
        }
        watcherRunning = true
        let task = Task { [weak self] in
            while !Task.isCancelled {
                let interval: UInt64? = self.map { s in
                    max(UInt64(15), min(UInt64(600), s.snap?.config.watcherIntervalSecs ?? 45))
                }
                guard let interval else { return }
                try? await Task.sleep(for: .seconds(interval))
                guard !Task.isCancelled else { return }
                guard let store = self else { return }
                guard store.isWorkbenchVisible, store.networkPolicyAllowsWatcher,
                      store.snap?.networkGate.allowed == true, store.snap?.config.watcherEnabled ?? true
                else {
                    store.stopWatcher()
                    return
                }
                await store.pollEventsQuietly()
            }
        }
        taskBag.withLock { $0.watcher = task }
    }

    func stopWatcher() {
        taskBag.withLock {
            $0.watcher?.cancel()
            $0.watcher = nil
        }
        watcherRunning = false
    }

    private func pollEventsQuietly() async {
        if isBreakUIActive { return }
        guard isWorkbenchVisible, networkPolicyAllowsWatcher, snap?.networkGate.allowed == true else { return }
        let dir = dataDir, cid = activeChainID
        let tids = Array(Set((snap?.operations ?? []).compactMap(\.taskId)))
        let token = beginRead("watcherPoll")
        defer { endRead("watcherPoll", token) }
        if let res: TMPollRes = try? await ffi.run({
            try CloakFFI.invoke("taskmarket.poll_events", params: TMPollEventsReq(dataDir: dir, trackedTaskIds: tids))
        }) {
            if isBreakUIActive { return }
            guard isCurrentRead("watcherPoll", token),
                  activeChainID == cid,
                  isWorkbenchVisible,
                  networkPolicyAllowsWatcher else { return }
            applySnapshot(res.snapshot)
            watcherLastPollAt = .now
        }
    }

    func markLatestEventsSeen() async {
        if let latestID = snap?.events.last?.id {
            let dir = dataDir
            await runFFI(background: true) {
                struct P: Encodable { let dataDir, eventId: String }
                _ = try CloakFFI.invokeRawJSONData("taskmarket.mark_events_seen", params: P(dataDir: dir, eventId: latestID))
                return true
            } onSuccess: { _ in }
        }
        await ackNotifications()
    }

    func refreshMcpHarnesses() async {
        let mcpURL = agentMcpEndpoint
        let (allTools, tools, wired) = await Task.detached(priority: .utility) {
            let detected = LocalToolDetector.detectInstalled()
            let found = detected.filter { AgentAutoWirer.supportsNativeContextMCP(toolID: $0.id) }
            let set = Set(found.filter { AgentAutoWirer.isContextMCPWired(toolID: $0.id, contextMCPURL: mcpURL) }.map(\.id))
            return (detected, found, set)
        }.value
        allDetectedTools = allTools
        mcpTools = tools
        wiredMcpToolIDs = wired
    }

    func connectAgentHarnessMCP(_ tool: DetectedCodingTool) async {
        guard wiringMcpToolID == nil else { return }
        wiringMcpToolID = tool.id; errorText = nil; defer { wiringMcpToolID = nil }
        let mcpURL = agentMcpEndpoint
        var apiKey = await Task.detached(priority: .userInitiated) { AgentAutoWirer.wiredAPIKey(toolID: tool.id) }.value
        if apiKey == nil || apiKey?.isEmpty == true {
            guard let door = AppDelegate.current?.door, let minted = await door.add("\(tool.name) · Taskmarket MCP") else {
                errorText = "Could not issue a Cloak Incognito app key for \(tool.name)."
                return
            }
            apiKey = minted
        }
        guard let key = apiKey else { return }
        do {
            let out = try await Task.detached(priority: .userInitiated) {
                try AgentAutoWirer.wireContextMCP(toolID: tool.id, toolName: tool.name, contextMCPURL: mcpURL, apiKey: key)
            }.value
            wiredMcpToolIDs.insert(tool.id)
            notice = "Connected \(tool.name) to Taskmarket MCP (\(out.configPath))."
        } catch {
            errorText = "Couldn't wire \(tool.name): \(error.localizedDescription)"
        }
    }

    func copyLiveMcpConfigWithRealKey() async {
        guard let door = AppDelegate.current?.door else {
            copyToPasteboard(agentMcpConfigJSON, label: "Copied MCP config template.")
            return
        }
        guard let minted = await door.add("Taskmarket MCP") else {
            errorText = door.problem ?? "Could not mint Cloak Incognito MCP key."
            return
        }
        let liveJSON = "{\n  \"mcpServers\": {\n    \"cloak-taskmarket\": {\n      \"type\": \"http\",\n      \"url\": \"\(agentMcpEndpoint)\",\n      \"headers\": { \"Authorization\": \"Bearer \(minted)\" }\n    }\n  }\n}"
        ConcealedClipboard.copy(liveJSON, clearAfter: 60)
        notice = "Minted real Cloak Incognito key & copied ready-to-paste MCP JSON (auto-clears in 60s)."
    }

    func stageForCommittedTask(_ taskID: String) async {
        stageTaskID = taskID
        let wsURL = workspaceURL(for: taskID)
        if let checksData = try? Data(contentsOf: wsURL.appendingPathComponent("CHECKS.json")),
           let root = try? JSONSerialization.jsonObject(with: checksData) as? [String: Any],
           let list = root["checks"] as? [[String: Any]], let firstKind = list.first?["kind"] as? String,
           ["nonEmptyText", "jsonValid", "csvNormalized", "fileSizeBounds"].contains(firstKind) {
            stageCheckKind = firstKind
        }
        await pickAndStageArtifact(initialDirectory: FileManager.default.fileExists(atPath: wsURL.path) ? wsURL : nil)
    }

    func setBaseSepoliaTesting(_ enabled: Bool) async { await switchNetwork(to: enabled ? .baseSepolia : .base) }

    func switchNetwork(to network: TaskmarketNetwork) async {
        stopWatcher()
        cancelAllSandboxRuns()
        cancelSandboxHoldouts()
        clearAccountScopedCaches(includeLegalAndListing: false)
        selectedTaskID = nil
        selectedTaskBundle = nil
        selectedTaskError = nil
        invalidateEarnReads()
        guard await patchConfig(chainId: network.rawValue) else { return }
        postChain = network
        guard snap?.networkGate.allowed == true && networkPolicyAllowsWatcher else { return }
        await refreshLiveMarketData(chainID: network.rawValue, browse: true, bypassCache: true, balanceBackground: false)
    }

    func discoverExistingCloakBaseWallets() async {
        var found: [ExistingCloakBaseWallet] = []
        var seen = Set<String>()
        let cachedSources = Dictionary(uniqueKeysWithValues: CloakFundedWalletsStore.shared.allSources.compactMap { src in
            src.address.map { ($0.lowercased(), src) }
        })
        let canQueryBalance = snap?.networkGate.allowed == true && networkPolicyAllowsWatcher
        let dir = dataDir
        let sources: [(String, ExistingCloakBaseWallet.Kind, @Sendable () async -> String?)] = [
            ("Venice Base Wallet", .venice, { try? await VeniceWalletKeychain.address() }),
            ("Surplus Base Wallet", .surplus, { try? await SurplusWalletKeychain.address() }),
            ("OpenGradient Base Wallet", .openGradient, { try? await OpenGradientWalletKeychain.address() }),
        ]
        for (label, kind, fetch) in sources {
            if let addr = await fetch(), !addr.isEmpty, seen.insert(addr.lowercased()).inserted {
                var stable: UInt64? = nil
                var rpcErr: String? = nil
                if let cached = cachedSources[addr.lowercased()] {
                    switch cached.readState {
                    case .loaded: stable = cached.stableMicroUsd
                    case .unavailable(let reason): rpcErr = reason
                    case .unchecked: break
                    }
                }
                if stable == nil && rpcErr == nil && canQueryBalance {
                    let bal: TMWalletBalance? = try? await ffi.run {
                        try CloakFFI.invoke(
                            "taskmarket.wallet_balance",
                            params: TMWalletBalanceReq(dataDir: dir, chainId: TaskmarketNetwork.base.rawValue, walletAddress: addr)
                        ) as TMWalletBalance
                    }
                    if let bal {
                        if let e = bal.rpcError, !e.isEmpty { rpcErr = e } else { stable = bal.stableMicroUsd }
                    }
                }
                found.append(ExistingCloakBaseWallet(
                    id: "\(kind.rawValue)-\(addr.lowercased())",
                    label: label,
                    address: addr,
                    kind: kind,
                    stableMicroUsd: stable,
                    rpcError: rpcErr
                ))
            }
        }
        found.sort { ($0.stableMicroUsd ?? 0) > ($1.stableMicroUsd ?? 0) }
        existingCloakBaseWallets = found
    }

    func reuseExistingCloakBaseWallet(_ candidate: ExistingCloakBaseWallet) async {
        await runWithSnapshot({ dir in
            let keyData: Data = switch candidate.kind {
            case .venice: try VeniceWalletKeychain.key()
            case .surplus: try SurplusWalletKeychain.key()
            case .openGradient: try OpenGradientWalletKeychain.key()
            }
            let params = TMImportWalletReq(dataDir: dir, privateKeyHex: "0x" + keyData.cloakHexString)
            return try CloakFFI.invoke("taskmarket.reuse_wallet", params: params) as TMWalletStatus
        }) { st, s in
            await finishWalletImport(st, snapshot: s, message: "Sealed \(candidate.label) (\(st.walletAddress ?? candidate.address)) for Taskmarket.")
        }
    }

    @discardableResult
    func patchConfig(
        enabled: Bool? = nil,
        paused: Bool? = nil,
        workerPaused: Bool? = nil,
        agentRequesterEnabled: Bool? = nil,
        maxAgentProposedEscrowMicroUsd: UInt64? = nil,
        workerMarginCapBps: UInt16? = nil,
        disclosureReviewRule: String?? = nil,
        defaultAgentHarness: String?? = nil,
        autopilotEnabled: Bool? = nil,
        autopilotMinRewardMicroUsd: UInt64? = nil,
        autopilotMinMarginPct: Int? = nil,
        watcherEnabled: Bool? = nil,
        watcherIntervalSecs: UInt64? = nil,
        adapter: String? = nil,
        chainId: UInt64? = nil,
        requireTor: Bool? = nil,
        torSocksPort: UInt16?? = nil,
        torSocksUnixPath: String?? = nil,
        requireBiometricOnFinancialOps: Bool? = nil,
        walletAddress: String? = nil,
        bundledCliPath: String? = nil,
        bundledCliWalletDir: String? = nil
    ) async -> Bool {
        let dir = dataDir
        var ok = false
        await runFFI {
            struct P: Encodable {
                let dataDir: String
                let enabled, paused, workerPaused, agentRequesterEnabled: Bool?
                let autopilotEnabled, watcherEnabled, requireTor, requireBiometricOnFinancialOps: Bool?
                let maxAgentProposedEscrowMicroUsd, autopilotMinRewardMicroUsd, watcherIntervalSecs: UInt64?
                let autopilotMinMarginPct: Int?
                let workerMarginCapBps: UInt16?
                let disclosureReviewRule, defaultAgentHarness: String??
                let adapter, walletAddress, bundledCliPath, bundledCliWalletDir: String?
                let chainId: UInt64?
                let torSocksPort: UInt16??
                let torSocksUnixPath: String??
            }
            return try CloakFFI.invoke("taskmarket.update_config", params: P(
                dataDir: dir, enabled: enabled, paused: paused, workerPaused: workerPaused,
                agentRequesterEnabled: agentRequesterEnabled, autopilotEnabled: autopilotEnabled,
                watcherEnabled: watcherEnabled, requireTor: requireTor,
                requireBiometricOnFinancialOps: requireBiometricOnFinancialOps,
                maxAgentProposedEscrowMicroUsd: maxAgentProposedEscrowMicroUsd,
                autopilotMinRewardMicroUsd: autopilotMinRewardMicroUsd,
                watcherIntervalSecs: watcherIntervalSecs,
                autopilotMinMarginPct: autopilotMinMarginPct,
                workerMarginCapBps: workerMarginCapBps,
                disclosureReviewRule: disclosureReviewRule,
                defaultAgentHarness: defaultAgentHarness,
                adapter: adapter, walletAddress: walletAddress,
                bundledCliPath: bundledCliPath, bundledCliWalletDir: bundledCliWalletDir,
                chainId: chainId, torSocksPort: torSocksPort, torSocksUnixPath: torSocksUnixPath
            )) as TMSnapshot
        } onSuccess: { s in
            applySnapshot(s)
            if watcherEnabled != nil || watcherIntervalSecs != nil {
                stopWatcher()
                startWatcherIfNeeded()
            }
            notice = "Saved Taskmarket settings."
            ok = true
        }
        return ok
    }

    func applyTorConfig(requireTor: Bool? = nil) async {
        let raw = torPortText.trimmingCharacters(in: .whitespacesAndNewlines)
        let parsed: UInt16?
        if raw.isEmpty { parsed = nil }
        else if let p = UInt16(raw), p > 0 { parsed = p }
        else { errorText = "Tor SOCKS5 port must be an integer between 1 and 65535 (or blank for auto)."; return }
        await patchConfig(requireTor: requireTor, torSocksPort: requireTor == false ? nil : .some(parsed), torSocksUnixPath: .some(supervisor.torSocket))
    }

    private func syncField(_ key: String, _ field: inout String, incoming: String) {
        if lastSyncedFields[key] == nil || field == lastSyncedFields[key] { field = incoming }
        lastSyncedFields[key] = incoming
    }

    private func clearAccountScopedCaches(includeLegalAndListing: Bool) {
        walletBalance = nil
        agentProfile = nil
        myWorkOverview = nil
        sponsoredVaults = nil
        wakeupFilters = []
        workspaceFilesByTask = [:]
        advisoryReview = nil
        advisoryReviewOpID = nil
        unlockedPrivateTaskIDs = []
        privateAccessPassword = ""
        artifactPreviews = [:]
        artifactPreviewOrder = []
        loadingPreviewArtifactID = nil
        previewError = nil
        if includeLegalAndListing {
            legalStatus = nil
            combinedLegalDoc = nil
            actionQueue = []
            lastSyncedListed = nil
            lastSyncedAvailability = nil
        }
        if activeSheet?.isChainScoped == true { activeSheet = nil }
    }

    private func applySnapshot(_ s: TMSnapshot) {
        let prevChain = snap?.config.chainId, prevProfile = snap?.config.securityProfile, wasAllowed = snap?.networkGate.allowed, prevWallet = walletAddr
        snap = s
        syncField("torPort", &torPortText, incoming: s.config.torSocksPort.map(String.init) ?? "")
        syncField("cliPath", &cliPathText, incoming: s.config.bundledCliPath ?? "")
        syncField("cliWalletDir", &cliWalletDirText, incoming: s.config.bundledCliWalletDir ?? "")
        syncField("disclosureRule", &disclosureRuleText, incoming: s.config.disclosureReviewRule ?? "")
        syncField("feeCap", &feeCapUSD, incoming: ArcUSDC(microUnits: s.config.grant.rollingFeeAllowanceMicroUsd).plainUSDString)
        syncField("grantCategories", &grantCategoriesText, incoming: s.config.grant.allowedCategories.sorted().joined(separator: ", "))
        let minReward = ArcUSDC(microUnits: s.config.autopilotMinRewardMicroUsd ?? 3_000_000).plainUSDString
        syncField("autopilotMinReward", &autopilotMinRewardUSD, incoming: minReward)
        syncField("autopilotMinMargin", &autopilotMinMarginText, incoming: String(s.config.autopilotMinMarginPct ?? 80))

        if lastSyncedGrantExpiresAt == nil || lastSyncedGrantExpiresAt! != s.config.grant.expiresAt {
            lastSyncedGrantExpiresAt = .some(s.config.grant.expiresAt)
            if let expISO = s.config.grant.expiresAt, let expDate = CloakISO8601.parse(expISO) {
                let remHrs = max(1, Int((expDate.timeIntervalSinceNow / 3600).rounded()))
                if abs(remHrs - 24) <= 1 { grantExpiryPreset = .h24; grantExpiryHours = "24" }
                else if abs(remHrs - 168) <= 2 { grantExpiryPreset = .d7; grantExpiryHours = "168" }
                else if abs(remHrs - 720) <= 6 { grantExpiryPreset = .d30; grantExpiryHours = "720" }
                else { grantExpiryPreset = .custom; grantExpiryHours = String(remHrs) }
            } else { grantExpiryPreset = .never; grantExpiryHours = "24" }
        }

        let contextChanged = prevChain != s.config.chainId || prevProfile != s.config.securityProfile
        let walletChanged = prevWallet != walletAddr
        if contextChanged || walletChanged {
            clearAccountScopedCaches(includeLegalAndListing: true)
        }
        if contextChanged || wasAllowed != s.networkGate.allowed {
            invalidateEarnReads()
            resetReview()
            browseResult = nil
            browseError = nil
            highlightedTasks = []
            highlightedError = nil
            actionQueue = []
            selectedTaskID = nil
            selectedTaskBundle = nil
            selectedTaskError = nil
        }
        if !s.networkGate.allowed || !networkPolicyAllowsWatcher {
            stopWatcher()
            cancelAllSandboxRuns()
            cancelSandboxHoldouts()
        }
        if contextChanged {
            pinAddressText = s.config.withdrawalPins[String(s.config.chainId)]?.pinnedAddress ?? ""
            pinVerifyNote = nil
        }
        Task { [weak self] in await self?.refreshActionGraph() }
    }

    // MARK: - Wallet, Legal & Withdrawal Pin

    private func runWalletRead<T: Sendable>(
        _ key: String,
        skipInBreakUI: Bool = true,
        background: Bool = false,
        _ work: @escaping @Sendable (String) throws -> T,
        apply: @MainActor (T) async -> Void
    ) async {
        if skipInBreakUI && isBreakUIActive { return }
        let dir = dataDir, cid = activeChainID, addr = walletAddr, token = beginRead(key)
        defer { endRead(key, token) }
        await runFFI(background: background) {
            try work(dir)
        } onSuccess: { value in
            if skipInBreakUI && isBreakUIActive { return }
            guard isCurrentRead(key, token) && activeChainID == cid && walletAddr == addr else { return }
            await apply(value)
        }
    }

    func refreshWalletBalance(background: Bool = false) async {
        guard let addr = walletAddr, !addr.isEmpty else { return }
        let cid = activeChainID
        await runWalletRead("balance", skipInBreakUI: false, background: background, { dir in
            let params = TMWalletBalanceReq(dataDir: dir, chainId: cid, walletAddress: addr)
            return try CloakFFI.invoke("taskmarket.wallet_balance", params: params) as TMWalletBalance
        }) { bal in
            walletBalance = bal
            await refreshActionGraph()
        }
    }

    func createDedicatedWallet() async {
        await invokeWithSnapshot("taskmarket.create_wallet", params: TMDirReq(dataDir: dataDir), as: TMWalletStatus.self) { st, s in
            let msg = "Vault-sealed wallet ready: \(st.walletAddress ?? "") (\(st.secretBacking))."
            await finishWalletImport(st, snapshot: s, message: msg)
        }
    }

    func importDedicatedWallet() async {
        let key = importKeyHex.trimmingCharacters(in: .whitespacesAndNewlines)
        importKeyHex = ""
        guard !key.isEmpty else { return }
        await invokeWithSnapshot("taskmarket.import_wallet", params: TMImportWalletReq(dataDir: dataDir, privateKeyHex: key), as: TMWalletStatus.self) { st, s in
            await finishWalletImport(st, snapshot: s, message: "Sealed imported Base wallet \(st.walletAddress ?? "") in vault (\(st.secretBacking)).")
        }
    }

    private func finishWalletImport(_ st: TMWalletStatus, snapshot s: TMSnapshot, message: String) async {
        showImportWallet = false; showSwitchWallet = false; notice = message
        if s.networkGate.allowed {
            await refreshWalletBalance()
            await loadAgentProfile(bypassCache: true, background: true)
            await loadMyWorkOverview(background: true)
        }
    }

    private func stashSheetForResumeIfNeeded(_ explicit: TaskmarketSheet?) {
        if let explicit {
            resumeSheetAfterOnboarding = explicit
            return
        }
        if let current = activeSheet {
            switch current {
            case .approval, .bidComposer, .pitchComposer, .campaignTopUp,
                 .updateTaskComposer, .appealComposer, .hookCallComposer, .withdraw:
                resumeSheetAfterOnboarding = current
            default:
                break
            }
        }
    }

    func finishOnboardingOrLegalSheet(completed: Bool) {
        if completed, let resume = resumeSheetAfterOnboarding {
            resumeSheetAfterOnboarding = nil
            activeSheet = resume
        } else {
            if !completed { resumeSheetAfterOnboarding = nil }
            activeSheet = nil
        }
    }

    func openTour(resuming: TaskmarketSheet? = nil) {
        stashSheetForResumeIfNeeded(resuming)
        activeSheet = .tour
        Task { await loadCombinedLegalDocument() }
    }
    func openSendToPrivate() { activeSheet = .sendToPrivate }
    func markTourCompleted() { hasCompletedTour = true }
    func openLegalConsent(resuming: TaskmarketSheet? = nil) {
        stashSheetForResumeIfNeeded(resuming)
        legalHumanConfirmed = false
        activeSheet = .legalConsent
        Task {
            await loadLegalStatus()
            await loadCombinedLegalDocument()
        }
    }

    func loadLegalStatus(background: Bool = false) async {
        await runWalletRead("legal", skipInBreakUI: false, background: background, { dir in
            try CloakFFI.invoke("taskmarket.legal_status", params: TMDirReq(dataDir: dir)) as TMLegalStatus
        }) { st in
            legalStatus = st
            await refreshActionGraph()
        }
    }

    func loadLegalStatusQuietly() async {
        await loadLegalStatus(background: true)
    }

    func loadCombinedLegalDocument() async {
        guard !loadingLegalDoc else { return }
        let dir = dataDir, cid = activeChainID, token = beginRead("legalDoc")
        defer { endRead("legalDoc", token) }
        if let doc: TMCombinedLegalDocument = try? await ffi.run({ try CloakFFI.invoke("taskmarket.legal_documents", params: TMDirReq(dataDir: dir)) }),
           isCurrentRead("legalDoc", token) && activeChainID == cid {
            combinedLegalDoc = doc
        }
    }

    func acceptLegalBundle() async {
        if legalStatus?.isAcceptanceAvailable == false && legalStatus?.isEnforcementEnabled == false {
            finishOnboardingOrLegalSheet(completed: true)
            notice = "Taskmarket's legal bundle is still in draft and not yet required."
            return
        }
        guard legalHumanConfirmed else { return }
        struct P: Encodable, Sendable { let dataDir: String; let confirmedByHuman: Bool }
        await invokeWithSnapshot("taskmarket.legal_accept", params: P(dataDir: dataDir, confirmedByHuman: true), as: TMLegalStatus.self) { st, _ in
            legalStatus = st
            finishOnboardingOrLegalSheet(completed: true)
            notice = st.accepted
                ? "Accepted Taskmarket legal terms & sealed receipt."
                : "Taskmarket's legal bundle is currently in draft and does not require signing yet."
            await refreshActionGraph()
        }
    }

    func pinWithdrawal(chainID: UInt64) async {
        struct P: Encodable, Sendable { let dataDir, address: String; let chainId: UInt64 }
        await invokeWithSnapshot("taskmarket.pin_withdrawal", params: P(dataDir: dataDir, address: pinAddressText.trimmingCharacters(in: .whitespacesAndNewlines), chainId: chainID), as: TMPin.self) { _, _ in
            notice = "Pinned withdrawal address locally for chain \(chainID)."
        }
    }

    func verifyWithdrawalAgainstServer(chainID: UInt64) async {
        let dir = dataDir
        await runFFI {
            struct P: Encodable {
                let dataDir: String
                let chainId: UInt64
            }
            return try CloakFFI.invoke("taskmarket.verify_withdrawal", params: P(dataDir: dir, chainId: chainID)) as TMVerifyRes
        } onSuccess: {
            pinVerifyNote = $0.verified
                ? "Verified against live server & local pin: \($0.pinnedAddress ?? "")"
                : "Server pin mismatch: \($0.reason ?? "unverified")"
        }
    }

    func resetCorruptSpendLedger() async {
        let dir = dataDir
        await runFFI {
            try CloakFFI.invoke("taskmarket.reset_corrupt_spend_ledger", params: TMDirReq(dataDir: dir)) as TMSnapshot
        } onSuccess: {
            applySnapshot($0)
            notice = "Reset spend ledger quarantine."
        }
    }

    func saveGrant() async {
        let expiresISO: String?
        switch grantExpiryPreset {
        case .never: expiresISO = nil
        case .h24: expiresISO = ISO8601DateFormatter().string(from: Date.now.addingTimeInterval(24 * 3600))
        case .d7: expiresISO = ISO8601DateFormatter().string(from: Date.now.addingTimeInterval(168 * 3600))
        case .d30: expiresISO = ISO8601DateFormatter().string(from: Date.now.addingTimeInterval(720 * 3600))
        case .custom:
            guard let secs = TaskmarketHelpers.parseDurationSeconds(grantExpiryHours) else {
                errorText = "Enter valid custom grant expiry hours (e.g. 24)."
                return
            }
            expiresISO = ISO8601DateFormatter().string(from: Date.now.addingTimeInterval(Double(secs)))
        }
        let cats = Self.splitCSV(grantCategoriesText)
        lastSyncedFields["grantCategories"] = nil
        lastSyncedFields["feeCap"] = nil
        lastSyncedGrantExpiresAt = nil
        await updateGrant(allowedCategories: cats.isEmpty ? nil : cats, feeMicro: TaskmarketHelpers.parseMicro(feeCapUSD), expiresAt: expiresISO, clearExpiry: grantExpiryPreset == .never)
    }

    func renewGrant24h() async {
        let expiresISO = ISO8601DateFormatter().string(from: Date.now.addingTimeInterval(24 * 3600))
        lastSyncedGrantExpiresAt = nil
        await updateGrant(expiresAt: expiresISO)
        notice = "Renewed Taskmarket permission for 24 hours."
    }

    func updateGrant(allowedCategories: [String]? = nil, feeMicro: UInt64? = nil, expiresAt: String? = nil, clearExpiry: Bool = false, maxCommitments: Int? = nil) async {
        let dir = dataDir
        let expiryParam: String?? = clearExpiry ? .some(nil) : (expiresAt != nil ? .some(expiresAt) : nil)
        await runFFI {
            struct P: Encodable {
                let dataDir: String
                let allowedCategories: [String]?
                let rollingFeeAllowanceMicroUsd: UInt64?
                let expiresAt: String??
                let maxActiveCommitments: Int?
            }
            let params = P(
                dataDir: dir,
                allowedCategories: allowedCategories,
                rollingFeeAllowanceMicroUsd: feeMicro,
                expiresAt: expiryParam,
                maxActiveCommitments: maxCommitments
            )
            return try CloakFFI.invoke("taskmarket.update_grant", params: params) as TMSnapshot
        } onSuccess: {
            applySnapshot($0)
            notice = "Updated Taskmarket device grant."
        }
    }

    func saveAutopilotThresholds() async {
        let minReward = TaskmarketHelpers.parseMicro(autopilotMinRewardUSD)
        guard let margin = Int(autopilotMinMarginText.trimmingCharacters(in: .whitespacesAndNewlines)), (1...100).contains(margin) else {
            errorText = "Autopilot minimum margin must be between 1% and 100%."
            return
        }
        lastSyncedFields["autopilotMinReward"] = nil
        lastSyncedFields["autopilotMinMargin"] = nil
        _ = await patchConfig(autopilotMinRewardMicroUsd: minReward, autopilotMinMarginPct: margin)
    }

    // MARK: - Browse, Master–Detail Selection, Requester Trust, Entry Check & Mode Data

    private func refreshEarn(on chainID: UInt64, browse: Bool, bypassCache: Bool = false) async {
        var current: Bool { !Task.isCancelled && activeChainID == chainID && snap?.networkGate.allowed == true }
        if current && browse && !loadingBrowse { await browsePublicTasks(bypassCache: bypassCache) }
        if current && !loadingHighlighted { await loadHighlightedTasks() }
    }

    private func beginRead(_ key: String) -> UUID {
        let id = UUID()
        readTokens[key] = id
        return id
    }
    private func endRead(_ key: String, _ id: UUID) {
        if readTokens[key] == id { readTokens[key] = nil }
    }
    private func isCurrentRead(_ key: String, _ id: UUID) -> Bool {
        readTokens[key] == id && !Task.isCancelled
    }

    func cancelBrief() {
        readTokens["detail"] = nil
        detailError = nil
    }

    func invalidateEarnReads() {
        let keys = [
            "browse", "highlight", "selectedTask", "work", "balance", "legal", "legalDoc",
            "actionQueue", "myWork", "agentProfile", "vaults", "wakeups", "watcherPoll", "artifactPreview",
        ]
        for key in keys {
            readTokens[key] = nil
        }
        taskBag.withLock { $0.cancelEarnReads() }
        loadingPreviewArtifactID = nil
        cancelBrief()
    }

    private func cancelArtifactPreviewLoad() {
        readTokens["artifactPreview"] = nil
        taskBag.withLock {
            $0.preview?.cancel()
            $0.preview = nil
        }
        loadingPreviewArtifactID = nil
    }

    nonisolated private static func recommendation(for json: String, in dir: String, ram: UInt64, installed: [String]) -> TMModelRec? {
        struct Request: Encodable {
            let dataDir: String
            let rawTask: CloakFFIRawValue
            let hostRamGib: UInt64
            let installedModels: [String]
        }
        let request = Request(dataDir: dir, rawTask: CloakFFIRawValue(json), hostRamGib: ram, installedModels: installed)
        return try? CloakFFI.invoke("taskmarket.recommend_model", params: request)
    }

    nonisolated private static func recommendationsBatch(
        for tasks: [TMTaskListing],
        in dir: String,
        ram: UInt64,
        installed: [String]
    ) -> [String: TMModelRec] {
        guard !tasks.isEmpty else { return [:] }
        struct BatchRequest: Encodable {
            let dataDir: String
            let tasks: [CloakFFIRawValue]
            let hostRamGib: UInt64
            let installedModels: [String]
        }
        let rawTasks: [CloakFFIRawValue] = tasks.map { task in
            let json = task.rawJSON ?? (try? String(decoding: JSONEncoder().encode(task.summary), as: UTF8.self)) ?? "{}"
            return CloakFFIRawValue(json)
        }
        let req = BatchRequest(dataDir: dir, tasks: rawTasks, hostRamGib: ram, installedModels: installed)
        return (try? CloakFFI.invoke("taskmarket.recommend_models_batch", params: req)) ?? [:]
    }

    private enum TrackedTaskSlot: Sendable { case browse, highlighted, selectedTask, preview }

    private func runTrackedTask(_ slot: TrackedTaskSlot, _ body: @escaping @MainActor (TaskmarketStore) async -> Void) async {
        let task: Task<Void, Never> = Task { [weak self] in
            guard let self else { return }
            await body(self)
        }
        taskBag.withLock {
            switch slot {
            case .browse:
                $0.browse?.cancel()
                $0.browse = task
            case .highlighted:
                $0.highlighted?.cancel()
                $0.highlighted = task
            case .selectedTask:
                $0.selectedTask?.cancel()
                $0.selectedTask = task
            case .preview:
                $0.preview?.cancel()
                $0.preview = task
            }
        }
        await task.value
    }

    func browsePublicTasks(bypassCache: Bool = false) async {
        await runTrackedTask(.browse) { await $0.performBrowsePublicTasks(bypassCache: bypassCache) }
    }

    private func performBrowsePublicTasks(bypassCache: Bool) async {
        if isBreakUIActive { return }
        let request = beginRead("browse")
        defer { endRead("browse", request) }
        browseError = nil
        let dir = dataDir, cid = activeChainID, mode = browseModeFilter, query = submittedQuery
        let ram = hostRamGiB, installed = installedModelIDs
        let modePart = mode.isEmpty ? "" : ",\"mode\":\(TaskmarketHelpers.jsonString(mode))"
        let queryPart = query.isEmpty ? "" : ",\"q\":\(TaskmarketHelpers.jsonString(query))"
        let bypassFlag = bypassCache ? "true" : "false"
        let raw = "{\"dataDir\":\(TaskmarketHelpers.jsonString(dir)),\"bypassCache\":\(bypassFlag),"
            + "\"filter\":{\"chainId\":\(cid),\"status\":\"open\"\(modePart)\(queryPart),\"limit\":50}}"
        do {
            let result = try await ffi.run {
                let data = try CloakFFI.invokeRawJSONData("taskmarket.browse_tasks", rawParamsJSON: raw)
                let tasks = try TMTaskListing.decode(data)
                let recs = Task.isCancelled
                    ? [:]
                    : Self.recommendationsBatch(for: Array(tasks.prefix(18)), in: dir, ram: ram, installed: installed)
                return TMBrowseResult(mode: mode, query: query, tasks: tasks, recommendations: recs)
            }
            if isBreakUIActive { return }
            if isCurrentRead("browse", request)
                && mode == browseModeFilter
                && query == submittedQuery
                && activeChainID == cid
                && snap?.networkGate.allowed == true
            {
                browseResult = result
                // Auto-select first task in wide master-detail if nothing is selected yet
                if !Task.isCancelled, selectedTaskID == nil, activeChainID == cid, let first = sortedBrowseTasks.first {
                    await selectTask(first)
                }
            }
        } catch is CancellationError {
            return
        } catch {
            if isCurrentRead("browse", request) && activeChainID == cid { browseError = error.localizedDescription }
        }
    }

    func searchTasks() async {
        let query = browseSearchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        if query.contains("/tasks/") {
            await inspectTaskLink(query)
        } else {
            cancelBrief()
            submittedQuery = query
            await browsePublicTasks(bypassCache: true)
        }
    }

    func loadHighlightedTasks() async {
        await runTrackedTask(.highlighted) { await $0.performLoadHighlightedTasks() }
    }

    private func performLoadHighlightedTasks() async {
        if isBreakUIActive { return }
        let request = beginRead("highlight")
        defer { endRead("highlight", request) }
        highlightedTasks = []
        highlightedError = nil
        let dir = dataDir, cid = activeChainID
        do {
            let page = try await ffi.run {
                try TMTaskListing.decodePage(CloakFFI.invokeRawJSONData("taskmarket.highlighted_tasks", params: TMDirReq(dataDir: dir)))
            }
            if isBreakUIActive { return }
            if isCurrentRead("highlight", request) && activeChainID == cid {
                highlightedTasks = page.tasks
                highlightedError = page.error
            }
        } catch is CancellationError {
            return
        } catch {
            if isCurrentRead("highlight", request) && activeChainID == cid { highlightedError = error.localizedDescription }
        }
    }

    /// Selects a task into the live Right-Hand Detail Inspector, fetching full brief, requester trust,
    /// entry eligibility, mode-specific lists (bids/pitches/campaign entries), hooks, and workspace files
    /// with tracked task cancellation and concurrent Stage 2 reads.
    func selectTask(_ listing: TMTaskListing, bypassCache: Bool = false) async {
        let switched = selectedTaskID != listing.id
        selectedTaskID = listing.id
        selectedTaskError = nil
        if switched { privateAccessPassword = "" }
        let keepUnlocked = unlockedPrivateTaskIDs.contains("\(activeChainID)|\(listing.id)")
            || (selectedTaskBundle?.id == listing.id && selectedTaskBundle?.privateAccessUnlocked == true)
        let optimisticJSON = listing.rawJSON ?? (try? String(decoding: JSONEncoder().encode(listing.summary), as: UTF8.self)) ?? "{}"
        let optimisticRec = browseResult?.recommendations[listing.id]
        selectedTaskBundle = TMTaskDetailBundle(
            detail: TMRichTaskDetail(summary: listing.summary, description: listing.summary.descriptionPreview),
            rawJSON: optimisticJSON,
            recommendation: optimisticRec,
            requesterStats: switched ? nil : selectedTaskBundle?.requesterStats,
            entryCheck: switched ? nil : selectedTaskBundle?.entryCheck,
            bids: switched ? [] : (selectedTaskBundle?.bids ?? []),
            pitches: switched ? [] : (selectedTaskBundle?.pitches ?? []),
            campaignEntries: switched ? [] : (selectedTaskBundle?.campaignEntries ?? []),
            hooks: switched ? [] : (selectedTaskBundle?.hooks ?? []),
            workspaceFiles: workspaceFilesByTask[listing.id] ?? [],
            privateAccessUnlocked: keepUnlocked
        )
        await launchSelectedTaskHydration(
            taskID: listing.id,
            isLink: false,
            linkValue: listing.id,
            initialSummary: listing.summary,
            bypassCache: bypassCache
        )
    }

    private func prepareTaskInspection(id: String) {
        selectedSubTab = .explore
        let switched = selectedTaskID != id
        selectedTaskID = id
        selectedTaskError = nil
        if switched || selectedTaskBundle?.id != id {
            selectedTaskBundle = nil
            privateAccessPassword = ""
        }
        detailOpenNonce &+= 1
    }

    func inspectTask(_ taskID: String) async {
        prepareTaskInspection(id: taskID)
        await launchSelectedTaskHydration(taskID: taskID, isLink: false, linkValue: taskID, initialSummary: nil, bypassCache: false)
    }

    func inspectTaskLink(_ link: String) async {
        let trimmed = link.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        let extracted = URLComponents(string: trimmed)?.path.split(separator: "/").last.map(String.init) ?? trimmed
        prepareTaskInspection(id: extracted)
        await launchSelectedTaskHydration(taskID: extracted, isLink: true, linkValue: trimmed, initialSummary: nil, bypassCache: true)
    }

    private func launchSelectedTaskHydration(
        taskID: String,
        isLink: Bool,
        linkValue: String,
        initialSummary: TMRichTaskSummary?,
        bypassCache: Bool
    ) async {
        await runTrackedTask(.selectedTask) {
            await $0.hydrateSelectedTask(
                taskID: taskID,
                isLink: isLink,
                linkValue: linkValue,
                initialSummary: initialSummary,
                bypassCache: bypassCache
            )
        }
    }

    private func hydrateSelectedTask(
        taskID: String,
        isLink: Bool,
        linkValue: String,
        initialSummary: TMRichTaskSummary?,
        bypassCache: Bool
    ) async {
        if isBreakUIActive { return }
        let token = beginRead("selectedTask")
        defer { endRead("selectedTask", token) }

        let dir = dataDir, ram = hostRamGiB, installed = installedModelIDs
        let cid = activeChainID
        do {
            // Stage 1: Fetch full task detail + local model recommendation
            let (detail, prettyJSON, rec) = try await ffi.run { () -> (TMRichTaskDetail, String, TMModelRec?) in
                let op = isLink ? "taskmarket.get_task_link" : "taskmarket.get_task"
                let req: String
                if isLink {
                    req = "{\"dataDir\":\(TaskmarketHelpers.jsonString(dir)),\"link\":\(TaskmarketHelpers.jsonString(linkValue))}"
                } else {
                    let bypassFlag = bypassCache ? "true" : "false"
                    req = "{\"dataDir\":\(TaskmarketHelpers.jsonString(dir)),"
                        + "\"taskId\":\(TaskmarketHelpers.jsonString(taskID)),\"bypassCache\":\(bypassFlag)}"
                }
                let data = try CloakFFI.invokeRawJSONData(op, rawParamsJSON: req)
                let decoded = try JSONDecoder().decode(TMRichTaskDetail.self, from: data)
                let pretty = (try? JSONSerialization.jsonObject(with: data))
                    .flatMap { try? JSONSerialization.data(withJSONObject: $0, options: [.prettyPrinted, .sortedKeys]) }
                    .flatMap { String(data: $0, encoding: .utf8) } ?? String(decoding: data, as: UTF8.self)
                let modelRec = Task.isCancelled ? nil : Self.recommendation(for: pretty, in: dir, ram: ram, installed: installed)
                return (decoded, pretty, modelRec)
            }
            if isBreakUIActive { return }
            guard isCurrentRead("selectedTask", token) && activeChainID == cid else { return }

            let resolvedID = detail.id
            selectedTaskID = resolvedID
            let keepUnlocked = unlockedPrivateTaskIDs.contains("\(cid)|\(resolvedID)")
                || (selectedTaskBundle?.id == resolvedID && selectedTaskBundle?.privateAccessUnlocked == true)
            var bundle = TMTaskDetailBundle(
                detail: detail,
                rawJSON: prettyJSON,
                recommendation: rec ?? browseResult?.recommendations[resolvedID],
                requesterStats: selectedTaskBundle?.id == resolvedID ? selectedTaskBundle?.requesterStats : nil,
                entryCheck: selectedTaskBundle?.id == resolvedID ? selectedTaskBundle?.entryCheck : nil,
                bids: selectedTaskBundle?.id == resolvedID ? (selectedTaskBundle?.bids ?? []) : [],
                pitches: selectedTaskBundle?.id == resolvedID ? (selectedTaskBundle?.pitches ?? []) : [],
                campaignEntries: selectedTaskBundle?.id == resolvedID ? (selectedTaskBundle?.campaignEntries ?? []) : [],
                hooks: selectedTaskBundle?.id == resolvedID ? (selectedTaskBundle?.hooks ?? []) : [],
                workspaceFiles: workspaceFilesByTask[resolvedID] ?? [],
                privateAccessUnlocked: keepUnlocked
            )
            selectedTaskBundle = bundle

            // Stage 2: Fetch requester trust stats, entry eligibility, mode-specific lists, hooks & workspace files concurrently
            let reqAddr = detail.summary.settlement.requester
            let mode = detail.summary.effectiveMode
            let hookAddrs = Array(detail.summary.attachedHooks.prefix(4))
            let taskChain = detail.summary.chainId ?? cid
            let executor = ffi

            async let statsTask: TMRequesterTrustStats? = {
                guard let addr = reqAddr, addr.hasPrefix("0x"), addr.count == 42 else { return nil }
                return try? await executor.run {
                    struct P: Encodable {
                        let dataDir, address: String
                        let bypassCache: Bool
                    }
                    let params = P(dataDir: dir, address: addr, bypassCache: bypassCache)
                    return try CloakFFI.invoke("taskmarket.get_requester_stats", params: params)
                }
            }()
            async let entryTask: TMTaskEntryCheck? = {
                try? await executor.run {
                    try CloakFFI.invoke("taskmarket.check_task_entry", params: TMTaskIDReq(dataDir: dir, taskId: resolvedID))
                }
            }()
            async let modeListTask: ([TMBidRow], [TMPitchRow], [TMCampaignEntryRow]) = {
                (try? await executor.run { () -> ([TMBidRow], [TMPitchRow], [TMCampaignEntryRow]) in
                    let req = TMTaskIDReq(dataDir: dir, taskId: resolvedID)
                    var bids: [TMBidRow] = [], pitches: [TMPitchRow] = [], entries: [TMCampaignEntryRow] = []
                    if mode == "auction", let d = try? CloakFFI.invokeRawJSONData("taskmarket.list_bids", params: req) {
                        bids = TMBidRow.parseList(d)
                    } else if mode == "pitch", let d = try? CloakFFI.invokeRawJSONData("taskmarket.list_pitches", params: req) {
                        pitches = TMPitchRow.parseList(d)
                    } else if mode == "campaign", let d = try? CloakFFI.invokeRawJSONData("taskmarket.list_campaign_entries", params: req) {
                        entries = TMCampaignEntryRow.parseList(d)
                    }
                    return (bids, pitches, entries)
                }) ?? ([], [], [])
            }()
            async let hooksTask: [TMHookSummary] = {
                guard !hookAddrs.isEmpty else { return [] }
                return await withTaskGroup(of: (Int, TMHookSummary).self) { group in
                    for (idx, hAddr) in hookAddrs.enumerated() {
                        group.addTask {
                            let found: TMHookSummary? = try? await executor.run {
                                struct HP: Encodable {
                                    let dataDir, address: String
                                    let chainId: UInt64
                                }
                                let params = HP(dataDir: dir, address: hAddr, chainId: taskChain)
                                return try CloakFFI.invoke("taskmarket.get_hook", params: params)
                            }
                            let fallback = TMHookSummary(
                                address: hAddr,
                                chainId: taskChain,
                                name: nil,
                                description: nil,
                                category: nil,
                                verified: false,
                                activeTaskCount: 0
                            )
                            return (idx, found ?? fallback)
                        }
                    }
                    var ordered: [(Int, TMHookSummary)] = []
                    for await pair in group { ordered.append(pair) }
                    return ordered.sorted(by: { $0.0 < $1.0 }).map(\.1)
                }
            }()
            async let wsFilesTask: [TMWorkspaceDeliverable] = {
                (try? await executor.run {
                    let params = TMTaskIDReq(dataDir: dir, taskId: resolvedID)
                    let res: TMWorkspaceDeliverablesRes = try CloakFFI.invoke(
                        "taskmarket.scan_workspace_deliverables",
                        params: params
                    )
                    return res.files
                }) ?? []
            }()

            let (stats, entry, modeLists, hooks, wsFiles) = await (statsTask, entryTask, modeListTask, hooksTask, wsFilesTask)

            if isBreakUIActive { return }
            guard isCurrentRead("selectedTask", token) && selectedTaskID == resolvedID && activeChainID == cid else { return }
            bundle.requesterStats = stats
            bundle.entryCheck = entry
            bundle.bids = modeLists.0
            bundle.pitches = modeLists.1
            bundle.campaignEntries = modeLists.2
            bundle.hooks = hooks
            bundle.workspaceFiles = wsFiles
            bundle.privateAccessUnlocked = unlockedPrivateTaskIDs.contains("\(cid)|\(resolvedID)") || bundle.privateAccessUnlocked
            workspaceFilesByTask[resolvedID] = wsFiles
            selectedTaskBundle = bundle
            await refreshActionGraph()
        } catch is CancellationError {
            return
        } catch {
            if isCurrentRead("selectedTask", token) && activeChainID == cid {
                selectedTaskError = error.localizedDescription
                if initialSummary == nil { detailError = error.localizedDescription }
            }
        }
    }

    func verifyPrivateAccess(taskID: String) async {
        guard unlockingPrivateTaskID == nil else { return }
        let pw = privateAccessPassword.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !pw.isEmpty else {
            errorText = "Enter the task access password first."
            return
        }
        let dir = dataDir, cid = activeChainID
        unlockingPrivateTaskID = taskID
        errorText = nil
        defer { if unlockingPrivateTaskID == taskID { unlockingPrivateTaskID = nil } }
        await runFFI {
            struct P: Encodable { let dataDir, taskId, password: String }
            _ = try CloakFFI.invokeRawJSONData("taskmarket.verify_private_access", params: P(dataDir: dir, taskId: taskID, password: pw))
            return true
        } onSuccess: { _ in
            unlockedPrivateTaskIDs.insert("\(cid)|\(taskID)")
            guard selectedTaskID == taskID && activeChainID == cid else { return }
            privateAccessPassword = ""
            if var b = selectedTaskBundle, b.id == taskID {
                b.privateAccessUnlocked = true
                selectedTaskBundle = b
            }
            notice = "Private task access unlocked. Refreshing full brief…"
            await refreshActionGraph()
            await launchSelectedTaskHydration(
                taskID: taskID,
                isLink: false,
                linkValue: taskID,
                initialSummary: selectedTaskBundle?.detail.summary,
                bypassCache: true
            )
        }
    }

    // MARK: - Wave B: My Work Overview, ERC-8004 Agent Profile, Vaults & Wakeup Filters

    func loadMyWorkOverview(background: Bool = false) async {
        await runWalletRead("myWork", background: background, { dir in
            TMMyWorkOverview.parse(try CloakFFI.invokeRawJSONData("taskmarket.my_work_overview", params: TMDirReq(dataDir: dir)))
        }) { overview in
            myWorkOverview = overview
            for op in activeCommitments {
                if let tid = op.taskId { await scanWorkspaceDeliverables(taskID: tid) }
            }
        }
    }

    func loadAgentProfile(bypassCache: Bool = false, background: Bool = false) async {
        guard walletAddr != nil else { return }
        await runWalletRead("agentProfile", background: background, { dir in
            struct P: Encodable {
                let dataDir: String
                let bypassCache: Bool
            }
            return try CloakFFI.invoke("taskmarket.get_agent_profile", params: P(dataDir: dir, bypassCache: bypassCache)) as TMAgentProfile
        }) { prof in
            agentProfile = prof
            syncField("displayName", &displayNameDraft, incoming: prof.displayName ?? "")
            if lastSyncedListed == nil || listingListed == lastSyncedListed { listingListed = prof.listed }
            lastSyncedListed = prof.listed
            let incomingAvail = TaskmarketHelpers.nonEmpty(prof.availability) ?? "available"
            if lastSyncedAvailability == nil || listingAvailability == lastSyncedAvailability { listingAvailability = incomingAvail }
            lastSyncedAvailability = incomingAvail
            syncField("listingDesc", &listingDescription, incoming: prof.description ?? "")
            syncField("listingSpecs", &listingSpecialtiesText, incoming: prof.specialties.joined(separator: ", "))
            syncField("listingRoles", &listingRolesText, incoming: prof.roles.isEmpty ? "worker" : prof.roles.joined(separator: ", "))
            syncField("listingCap", &listingCapacityText, incoming: prof.capacity.map(String.init) ?? "2")
        }
    }

    func saveAgentDisplayName() async {
        guard await ensureReadyForWriteAction() else { return }
        let clean = TaskmarketHelpers.nonEmpty(displayNameDraft)
        let dir = dataDir
        await runFFI {
            struct P: Encodable {
                let dataDir: String
                let displayName: String?
            }
            _ = try CloakFFI.invokeRawJSONData("taskmarket.set_display_name", params: P(dataDir: dir, displayName: clean))
            return true
        } onSuccess: { _ in
            lastSyncedFields["displayName"] = nil
            notice = clean.map { "Updated agent display name to “\($0)”." } ?? "Reset agent display name."
            await loadAgentProfile(bypassCache: true, background: true)
        }
    }

    func saveAgentListing() async {
        guard await ensureReadyForWriteAction() else { return }
        let specs = Self.splitCSV(listingSpecialtiesText)
        let roles = Self.splitCSV(listingRolesText)
        let cap = Int(listingCapacityText.trimmingCharacters(in: .whitespacesAndNewlines))
        var change: [String: Any] = [
            "action": listingListed ? "upsert" : "unlist",
            "listed": listingListed,
            "availability": listingAvailability,
            "roles": roles.isEmpty ? ["worker"] : roles,
            "specialties": specs,
        ]
        if let desc = TaskmarketHelpers.nonEmpty(listingDescription) { change["description"] = desc }
        if let cap, cap > 0 { change["capacity"] = cap }
        let payload: [String: Any] = ["dataDir": dataDir, "change": change]
        guard let data = try? JSONSerialization.data(withJSONObject: payload),
              let json = String(data: data, encoding: .utf8) else { return }
        await runFFI {
            _ = try CloakFFI.invokeRawJSONData("taskmarket.update_agent_listing", rawParamsJSON: json)
            return true
        } onSuccess: { _ in
            lastSyncedListed = nil
            lastSyncedAvailability = nil
            lastSyncedFields["listingDesc"] = nil
            lastSyncedFields["listingSpecs"] = nil
            lastSyncedFields["listingRoles"] = nil
            lastSyncedFields["listingCap"] = nil
            notice = listingListed ? "Published agent storefront listing." : "Updated storefront listing (unlisted)."
            await loadAgentProfile(bypassCache: true, background: true)
        }
    }

    func loadSponsoredVaults(background: Bool = false) async {
        await runWalletRead("vaults", background: background, { dir in
            let data = try CloakFFI.invokeRawJSONData("taskmarket.list_sponsored_vaults", params: TMDirReq(dataDir: dir))
            return TMSponsoredVaultsOverview.parse(data)
        }) { sponsoredVaults = $0 }
    }

    func loadWakeupFilters(background: Bool = false) async {
        await runWalletRead("wakeups", background: background, { dir in
            TMWakeupFilterRow.parseList(try CloakFFI.invokeRawJSONData("taskmarket.list_wakeup_filters", params: TMDirReq(dataDir: dir)))
        }) { wakeupFilters = $0 }
    }

    func createWakeupFilter() async {
        guard await ensureReadyForWriteAction() else { return }
        let name = newWakeupName.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else {
            errorText = "Enter a name for the wakeup filter rule."
            return
        }
        var matcher: [String: Any] = [:]
        if !newWakeupMode.isEmpty { matcher["mode"] = newWakeupMode }
        let minR = TaskmarketHelpers.parseMicro(newWakeupMinRewardUSD)
        if minR > 0 { matcher["minRewardMicroUsd"] = minR }
        let tags = Self.splitCSV(newWakeupTagsText)
        if !tags.isEmpty { matcher["tags"] = tags }
        let payload: [String: Any] = ["dataDir": dataDir, "name": name, "matcher": matcher]
        guard let data = try? JSONSerialization.data(withJSONObject: payload),
              let json = String(data: data, encoding: .utf8) else { return }
        await runFFI {
            _ = try CloakFFI.invokeRawJSONData("taskmarket.create_wakeup_filter", rawParamsJSON: json)
            return true
        } onSuccess: { _ in
            newWakeupName = ""
            newWakeupTagsText = ""
            notice = "Created wakeup filter “\(name)”."
            await loadWakeupFilters(background: true)
        }
    }

    func clearLocalCache() async {
        let dir = dataDir
        await runFFI {
            _ = try CloakFFI.invokeRawJSONData("taskmarket.clear_cache", params: TMDirReq(dataDir: dir))
            return true
        } onSuccess: { _ in
            notice = "Cleared local Taskmarket cache."
            if snap?.networkGate.allowed == true { await browsePublicTasks(bypassCache: true) }
        }
    }

    // MARK: - Wave C: Pi MicroVM Autonomous Solver, Auto-Detected Deliverables & Rich Previews

    func scanWorkspaceDeliverables(taskID: String) async {
        let dir = dataDir
        if let res: TMWorkspaceDeliverablesRes = try? await ffi.run({
            try CloakFFI.invoke("taskmarket.scan_workspace_deliverables", params: TMTaskIDReq(dataDir: dir, taskId: taskID))
        }) {
            workspaceFilesByTask[taskID] = res.files
            if var b = selectedTaskBundle, b.id == taskID {
                b.workspaceFiles = res.files
                selectedTaskBundle = b
            }
        }
    }

    private func stageArtifactFile(
        taskID: String,
        sourcePath: String,
        fileName: String,
        mimeType: String,
        role: String,
        checkJSON: String,
        onStaged: @MainActor (TMArtifact) async -> Void
    ) async {
        let fileURL = URL(fileURLWithPath: sourcePath)
        let probe = (try? Data(contentsOf: fileURL, options: [.mappedIfSafe]))
            .flatMap { String(data: $0.prefix(8_000), encoding: .utf8) } ?? ""
        let corpus = await buildLocalPrivateCorpus(probeText: probe)
        let req = TMStageArtifactReq(
            dataDir: dataDir,
            taskId: taskID,
            sourcePath: sourcePath,
            fileName: fileName,
            mimeType: mimeType,
            role: role,
            checks: CloakFFIRawValue(checkJSON),
            scrubMetadata: stageScrubMetadata,
            privateCorpus: corpus
        )
        await invokeWithSnapshot("taskmarket.stage_and_check_artifact", params: req, as: TMArtifact.self) { art, _ in
            await scanWorkspaceDeliverables(taskID: taskID)
            await onStaged(art)
        }
    }

    private func stagingNotice(verb: String, fileName: String, artifact: TMArtifact, successText: String) -> String {
        if artifact.leakScan.secretCount > 0 {
            let suffix = verb == "Re-scanned" ? ": still blocked by Private Data Mask" : ", but blocked by Private Data Mask"
            return "\(verb) \(fileName)\(suffix) (\(artifact.leakScan.findings.joined(separator: ", ")))."
        }
        if !artifact.checkReport.passed {
            let failedCount = max(1, artifact.checkReport.results.filter { $0.status.lowercased() != "passed" }.count)
            let countLabel = TaskmarketHelpers.plural(failedCount, "acceptance check")
            return verb == "Re-scanned"
                ? "Re-scanned \(fileName): \(countLabel) still failing."
                : "\(verb) \(fileName), but \(countLabel) failed — fix before submitting."
        }
        return successText
    }

    func stageWorkspaceFile(taskID: String, file: TMWorkspaceDeliverable, submitImmediately: Bool) async {
        if submitImmediately {
            guard await ensureReadyForWriteAction() else { return }
        }
        await stageArtifactFile(
            taskID: taskID,
            sourcePath: file.fullPath,
            fileName: file.fileName,
            mimeType: file.mimeType,
            role: "final",
            checkJSON: workspaceCheckJSON(for: taskID)
        ) { art in
            if submitImmediately && art.checkReport.passed && art.leakScan.secretCount == 0 {
                await prepareOp(
                    kind: "submitWork", taskID: taskID, worker: walletAddr,
                    artifactID: art.artifactId, bodyJSON: "{}",
                    escrowMicro: 0, feeMicro: TaskmarketHelpers.parseMicro(actionFeeUSD)
                )
            } else {
                notice = stagingNotice(
                    verb: "Staged",
                    fileName: file.fileName,
                    artifact: art,
                    successText: "Staged & verified \(file.fileName)."
                )
            }
        }
    }

    func revealArtifactInFinder(_ art: TMArtifact) {
        let targetURL = TaskmarketHelpers.nonEmpty(art.stagedPath).map(URL.init(fileURLWithPath:)) ?? workspaceURL(for: art.taskId)
        if FileManager.default.fileExists(atPath: targetURL.path) {
            NSWorkspace.shared.activateFileViewerSelecting([targetURL])
        } else {
            let parent = targetURL.deletingLastPathComponent()
            if FileManager.default.fileExists(atPath: parent.path) {
                NSWorkspace.shared.activateFileViewerSelecting([parent])
            } else {
                errorText = "Could not locate \(art.fileName) on disk."
            }
        }
    }

    func rescanStagedArtifact(_ art: TMArtifact) async {
        let wsURL = workspaceURL(for: art.taskId)
        let candidatePaths: [String] = [
            (workspaceFilesByTask[art.taskId] ?? []).first(where: { $0.fileName == art.fileName })?.fullPath,
            wsURL.appendingPathComponent(art.fileName).path,
            art.stagedPath,
        ].compactMap { $0 }.filter { FileManager.default.fileExists(atPath: $0) }
        guard let sourcePath = candidatePaths.first else {
            errorText = "Source file for \(art.fileName) could not be found. Pick a replacement file to re-stage."
            return
        }
        await stageArtifactFile(
            taskID: art.taskId,
            sourcePath: sourcePath,
            fileName: art.fileName,
            mimeType: art.mimeType,
            role: art.role,
            checkJSON: workspaceCheckJSON(for: art.taskId)
        ) { updated in
            notice = stagingNotice(
                verb: "Re-scanned",
                fileName: updated.fileName,
                artifact: updated,
                successText: "Re-scanned & verified \(updated.fileName)."
            )
        }
    }

    private func failSandboxPreflight(
        taskID: String,
        runID: UUID,
        model: String,
        error: String,
        needsMicroVM: Bool = false,
        needsDoor: Bool = false,
        needsCompute: Bool = false
    ) {
        sandboxRuns[taskID] = TMSandboxRunState(
            runID: runID,
            taskId: taskID, stage: .failed, workspacePath: "", model: model,
            steps: [], logLines: [], errorText: error,
            needsMicroVMStart: needsMicroVM, needsDoorStart: needsDoor, needsComputeSetup: needsCompute,
            startedAt: .now, finishedAt: .now
        )
    }

    private func finishSandboxRun(
        taskID: String,
        runID: UUID,
        stage: TMSandboxRunState.Stage,
        error: String? = nil,
        needsMicroVM: Bool = false,
        needsDoor: Bool = false
    ) {
        mutateSandboxRun(taskID: taskID, runID: runID) {
            $0.stage = stage
            if let error { $0.errorText = error }
            if needsMicroVM { $0.needsMicroVMStart = true }
            if needsDoor { $0.needsDoorStart = true }
            $0.finishedAt = .now
        }
    }

    func solveInPiSandbox(taskID: String, rawJSON: String?) async {
        notice = nil
        errorText = nil
        cancelSandboxRun(taskID: taskID)

        let dir = dataDir
        let rec = selectedTaskBundle?.id == taskID ? selectedTaskBundle?.recommendation : browseResult?.recommendations[taskID]
        let installed = installedModelIDs
        let chosenModel: String
        if let rec, rec.installed && rec.fitsHardware {
            chosenModel = rec.modelId
        } else if let ans = settings.answerModel, !ans.isEmpty, installed.contains(ans) {
            chosenModel = ans
        } else {
            chosenModel = "cloak-auto-economy"
        }
        let runID = UUID()
        let executor = ffi
        let sup = supervisor

        // Pre-flight checks BEFORE mutating workspace on disk
        guard sup.phase == .running else {
            failSandboxPreflight(
                taskID: taskID, runID: runID, model: chosenModel,
                error: "Isolated Linux MicroVM isn't running yet. Start the MicroVM to run Pi in a NIC-less sandbox, "
                    + "or open the task in Isolated Chat.",
                needsMicroVM: true
            )
            return
        }
        guard let door = AppDelegate.current?.door, door.state == .open else {
            failSandboxPreflight(
                taskID: taskID, runID: runID, model: chosenModel,
                error: "Cloak Incognito gateway isn't open. Open Cloak Incognito so Pi can reach your models, or work in Isolated Chat.",
                needsDoor: true
            )
            return
        }
        let (preferredRoute, hasCloudRoute) = await preferredSandboxDoorRoute()
        hasAnyConfiguredCloudRoute = hasCloudRoute
        guard !installed.isEmpty || hasCloudRoute else {
            failSandboxPreflight(
                taskID: taskID, runID: runID, model: chosenModel,
                error: "No local model is installed and no Cloud AI route is configured. "
                    + "Install a $0 local model in Local Models or fund a Cloud wallet first.",
                needsCompute: true
            )
            return
        }

        sandboxRuns[taskID] = TMSandboxRunState(
            runID: runID,
            taskId: taskID, stage: .preparingWorkspace, workspacePath: "", model: chosenModel,
            steps: ["Creating isolated workspace & registering margin guardrail"],
            logLines: [], errorText: nil, needsMicroVMStart: false, needsDoorStart: false, needsComputeSetup: false,
            startedAt: .now, finishedAt: nil
        )

        let task = Task { [weak self] in
            defer {
                self?.taskBag.withLock { bag in
                    if bag.sandboxTasks[taskID]?.runID == runID {
                        bag.sandboxTasks[taskID] = nil
                    }
                }
            }

            // Step 1: Build sandbox solve plan via Rust FFI (cancellable inside tracked task)
            let plan: TMSandboxSolvePlan
            do {
                try Task.checkCancellation()
                plan = try await executor.run {
                    if let rawJSON, !rawJSON.isEmpty {
                        struct P: Encodable {
                            let dataDir: String
                            let rawTask: CloakFFIRawValue
                            let recommendedModel: String
                        }
                        return try CloakFFI.invoke(
                            "taskmarket.build_sandbox_solve_plan",
                            params: P(dataDir: dir, rawTask: CloakFFIRawValue(rawJSON), recommendedModel: chosenModel)
                        )
                    } else {
                        struct P: Encodable { let dataDir, taskId, recommendedModel: String }
                        let params = P(dataDir: dir, taskId: taskID, recommendedModel: chosenModel)
                        return try CloakFFI.invoke("taskmarket.build_sandbox_solve_plan", params: params)
                    }
                }
            } catch is CancellationError {
                self?.finishSandboxRun(taskID: taskID, runID: runID, stage: .cancelled)
                return
            } catch {
                self?.finishSandboxRun(
                    taskID: taskID,
                    runID: runID,
                    stage: .failed,
                    error: "Couldn't prepare sandbox workspace: \(error.localizedDescription)"
                )
                return
            }

            guard !Task.isCancelled else {
                self?.finishSandboxRun(taskID: taskID, runID: runID, stage: .cancelled)
                return
            }

            // Prepare Step 2 without retaining `self` across the upcoming stream suspension
            let streamConfig: (sessionID: UUID, runnerModel: String, pass: String)? = {
                guard let s = self, s.sandboxRuns[taskID]?.runID == runID else { return nil }
                s.registerMarginBudgetIfKnown(taskID: plan.taskId, rewardMicroUSD: plan.rewardMicroUsd, harnessID: "pi-microvm")
                let safeModel: String
                if let rec, rec.installed && rec.fitsHardware {
                    safeModel = rec.modelId
                } else if !plan.recommendedModel.isEmpty,
                          installed.contains(plan.recommendedModel) || plan.recommendedModel == "cloak-auto-economy" {
                    safeModel = plan.recommendedModel
                } else {
                    safeModel = chosenModel
                }
                s.mutateSandboxRun(taskID: taskID, runID: runID) {
                    $0.workspacePath = plan.workspacePath
                    $0.model = safeModel
                    $0.appendStep("Workspace ready at \(plan.workspacePath)")
                }
                guard sup.phase == .running else {
                    s.finishSandboxRun(
                        taskID: taskID, runID: runID, stage: .failed,
                        error: "Cloak's isolated Linux MicroVM stopped before launch. Start the MicroVM below to continue.",
                        needsMicroVM: true
                    )
                    return nil
                }
                let sessionID = UUID()
                guard let door = AppDelegate.current?.door,
                      let pass = door.pass(for: sessionID, route: preferredRoute)
                else {
                    s.finishSandboxRun(
                        taskID: taskID, runID: runID, stage: .failed,
                        error: "Cloak Incognito gateway isn't open. Open Cloak Incognito below or work in Local Chat.",
                        needsDoor: true
                    )
                    return nil
                }
                s.mutateSandboxRun(taskID: taskID, runID: runID) {
                    $0.stage = .runningInSandbox
                    $0.appendStep("Running Pi agent inside isolated Linux MicroVM")
                }
                let runnerModel = safeModel.isEmpty ? "cloak-auto-economy" : safeModel
                return (sessionID, runnerModel, pass)
            }()
            guard let cfg = streamConfig else { return }
            let stream = sup.run(.init(task: plan.prompt, session: cfg.sessionID.uuidString, model: cfg.runnerModel, pass: cfg.pass))

            var exitCode: Int32?
            var pendingLogs: [String] = []
            var pendingSteps: [String] = []
            let clock = ContinuousClock()
            var lastFlush = clock.now

            @MainActor func flushBuffers() {
                guard !pendingLogs.isEmpty || !pendingSteps.isEmpty else { return }
                let logs = pendingLogs
                let steps = pendingSteps
                pendingLogs.removeAll(keepingCapacity: true)
                pendingSteps.removeAll(keepingCapacity: true)
                lastFlush = clock.now
                self?.mutateSandboxRun(taskID: taskID, runID: runID) { run in
                    for st in steps { run.appendStep(st) }
                    run.appendLogs(logs)
                }
            }

            do {
                for try await event in stream {
                    guard !Task.isCancelled else { break }
                    if self?.sandboxRuns[taskID]?.runID != runID { break }
                    switch event {
                    case .output(let data):
                        if let pi = PiEvent(line: data) {
                            switch pi {
                            case .step(let step):
                                let label = step.detail.map { "\(step.tool): \($0)" } ?? step.tool
                                pendingSteps.append(label)
                                pendingLogs.append("▸ \(label)")
                                flushBuffers()
                            case .answer(let ans):
                                pendingLogs.append(ans)
                            case .failure(let msg):
                                if let msg { pendingLogs.append("⚠ \(msg)") }
                                flushBuffers()
                            }
                        } else {
                            pendingLogs.append(String(decoding: data.prefix(8_192), as: UTF8.self))
                        }
                    case .error(let data):
                        pendingLogs.append("[stderr] \(String(decoding: data.prefix(8_192), as: UTF8.self))")
                    case .exited(let term):
                        exitCode = term.status
                    }
                    if pendingLogs.count >= 24 || clock.now - lastFlush >= .milliseconds(100) {
                        flushBuffers()
                    }
                }
                flushBuffers()

                guard !Task.isCancelled else {
                    self?.finishSandboxRun(taskID: taskID, runID: runID, stage: .cancelled)
                    return
                }
                self?.mutateSandboxRun(taskID: taskID, runID: runID) {
                    $0.stage = .scanningOutput
                    $0.appendStep("Scanning workspace for generated deliverables")
                }
                await self?.scanWorkspaceDeliverables(taskID: taskID)
                guard !Task.isCancelled else {
                    self?.finishSandboxRun(taskID: taskID, runID: runID, stage: .cancelled)
                    return
                }
                if let s = self {
                    let foundCount = s.workspaceFilesByTask[taskID]?.count ?? 0
                    s.mutateSandboxRun(taskID: taskID, runID: runID) {
                        if let code = exitCode, code != 0, foundCount == 0 {
                            $0.stage = .failed
                            $0.errorText = "Sandbox exited with code \(code) without producing workspace files. Inspect the log below."
                        } else {
                            $0.stage = .readyForSubmit
                            $0.appendStep("Detected \(TaskmarketHelpers.plural(foundCount, "deliverable file")) ready to stage")
                        }
                        $0.finishedAt = .now
                    }
                }
            } catch is CancellationError {
                flushBuffers()
                self?.finishSandboxRun(taskID: taskID, runID: runID, stage: .cancelled)
            } catch {
                flushBuffers()
                self?.finishSandboxRun(
                    taskID: taskID,
                    runID: runID,
                    stage: .failed,
                    error: "Sandbox stopped: \(error.localizedDescription)"
                )
            }
        }
        taskBag.withLock { $0.sandboxTasks[taskID] = (runID, task) }
    }

    private func mutateSandboxRun(taskID: String, runID: UUID, _ update: (inout TMSandboxRunState) -> Void) {
        guard var run = sandboxRuns[taskID], run.runID == runID else { return }
        update(&run)
        sandboxRuns[taskID] = run
    }

    func cancelSandboxRun(taskID: String) {
        taskBag.withLock {
            $0.sandboxTasks[taskID]?.task.cancel()
            $0.sandboxTasks[taskID] = nil
        }
        if sandboxRuns[taskID]?.stage.isActive == true {
            sandboxRuns[taskID]?.stage = .cancelled
            sandboxRuns[taskID]?.finishedAt = .now
        }
    }

    func cancelAllSandboxRuns() {
        let ids: [String] = taskBag.withLock { bag in
            let keys = Array(bag.sandboxTasks.keys)
            for (_, entry) in bag.sandboxTasks { entry.task.cancel() }
            bag.sandboxTasks.removeAll()
            return keys
        }
        for tid in ids where sandboxRuns[tid]?.stage.isActive == true {
            sandboxRuns[tid]?.stage = .cancelled
            sandboxRuns[tid]?.finishedAt = .now
        }
    }

    func startSealedMicroVM() {
        if let refusal = supervisor.send(.start) {
            errorText = "Couldn't start Sealed MicroVM (\(refusal)). Check Settings → General."
        } else {
            notice = "Starting Cloak's isolated Linux MicroVM…"
        }
    }

    func artifactPreview(taskID: String, submissionID: String?, artifactID: String) -> TMArtifactPreview? {
        let key = TaskmarketHelpers.artifactPreviewCacheKey(
            chainID: activeChainID,
            taskID: taskID,
            submissionID: submissionID,
            artifactID: artifactID
        )
        if let found = artifactPreviews[key] { return found }
        if isBreakUIActive, let fallback = artifactPreviews[artifactID] { return fallback }
        return nil
    }

    private func storeArtifactPreview(_ preview: TMArtifactPreview, forKey key: String) {
        artifactPreviews[key] = preview
        artifactPreviewOrder.removeAll { $0 == key }
        artifactPreviewOrder.append(key)
        while artifactPreviewOrder.count > 12 {
            let oldest = artifactPreviewOrder.removeFirst()
            artifactPreviews.removeValue(forKey: oldest)
        }
    }

    func fetchArtifactPreview(
        taskID: String,
        submissionID: String?,
        artifactID: String,
        fileName: String?,
        mimeType: String?,
        expectedSha256: String? = nil
    ) async {
        await runTrackedTask(.preview) {
            await $0.performFetchArtifactPreview(
                taskID: taskID,
                submissionID: submissionID,
                artifactID: artifactID,
                fileName: fileName,
                mimeType: mimeType,
                expectedSha256: expectedSha256
            )
        }
    }

    private func performFetchArtifactPreview(
        taskID: String,
        submissionID: String?,
        artifactID: String,
        fileName: String?,
        mimeType: String?,
        expectedSha256: String?
    ) async {
        let token = beginRead("artifactPreview")
        defer { endRead("artifactPreview", token) }
        selectedPreviewArtifactID = artifactID
        loadingPreviewArtifactID = nil
        previewError = nil

        let cid = activeChainID
        let cacheKey = TaskmarketHelpers.artifactPreviewCacheKey(
            chainID: cid,
            taskID: taskID,
            submissionID: submissionID,
            artifactID: artifactID
        )
        if artifactPreview(taskID: taskID, submissionID: submissionID, artifactID: artifactID) != nil {
            return
        }
        if isBreakUIActive { return }

        loadingPreviewArtifactID = artifactID
        let dir = dataDir
        let cleanSha = TaskmarketHelpers.nonEmpty(expectedSha256)
        do {
            let preview: TMArtifactPreview = try await ffi.run {
                struct P: Encodable {
                    let dataDir, taskId, artifactId: String
                    let submissionId, fileName, mimeType, expectedSha256: String?
                }
                return try CloakFFI.invoke("taskmarket.fetch_artifact_preview", params: P(
                    dataDir: dir, taskId: taskID, artifactId: artifactID,
                    submissionId: submissionID, fileName: fileName, mimeType: mimeType,
                    expectedSha256: cleanSha
                ))
            }
            if isCurrentRead("artifactPreview", token) && activeChainID == cid {
                storeArtifactPreview(preview, forKey: cacheKey)
                loadingPreviewArtifactID = nil
            }
        } catch is CancellationError {
            if loadingPreviewArtifactID == artifactID { loadingPreviewArtifactID = nil }
        } catch {
            if isCurrentRead("artifactPreview", token) && activeChainID == cid {
                previewError = error.localizedDescription
                loadingPreviewArtifactID = nil
            }
        }
    }

    func loadSandboxHoldoutVerdicts(taskID: String, submissionID: String) async {
        let dir = dataDir
        if let res: TMSandboxHoldoutVerdictsRes = try? await ffi.run({
            let params = TMTaskSubReq(dataDir: dir, taskId: taskID, submissionId: submissionID)
            return try CloakFFI.invoke("taskmarket.load_sandbox_holdout_results", params: params)
        }) {
            if reviewList?.taskId == taskID, selectedSubmission?.submissionId == submissionID {
                sandboxHoldoutVerdicts = res.verdicts
            }
        }
    }

    func cancelSandboxHoldouts() {
        taskBag.withLock {
            $0.sandboxHoldouts?.cancel()
            $0.sandboxHoldouts = nil
        }
        runningSandboxHoldouts = false
    }

    /// Executes `SandboxedCommand` hidden holdout checks strictly inside the isolated Linux MicroVM
    /// (never host shell) and persists the verified verdict via `taskmarket.record_sandbox_holdout_result`.
    func runSandboxHoldoutsInPi(taskID: String, submissionID: String, checks: [(id: String, command: String)]) async {
        let validChecks: [(id: String, command: String)] = checks.compactMap { chk in
            guard let cmd = TaskmarketHelpers.nonEmpty(chk.command) else { return nil }
            return (chk.id, cmd)
        }
        guard !validChecks.isEmpty else {
            errorText = "No executable sandboxed holdout command was provided for this submission."
            return
        }
        guard !runningSandboxHoldouts else { return }
        guard supervisor.phase == .running else {
            errorText = "Hidden test commands require Cloak's isolated Linux MicroVM "
                + "(never run on your Mac host shell). Start the MicroVM first."
            return
        }
        guard let door = AppDelegate.current?.door, door.state == .open else {
            errorText = "Cloak Incognito gateway must be open to run Pi MicroVM verification."
            return
        }
        let (preferredRoute, hasCloudRoute) = await preferredSandboxDoorRoute()
        guard !installedModelIDs.isEmpty || hasCloudRoute else {
            errorText = "Install a local model in Local Models or configure a Cloud AI route before running Pi MicroVM verification."
            return
        }

        let dir = dataDir
        let sup = supervisor
        let executor = ffi
        runningSandboxHoldouts = true
        errorText = nil

        let task = Task { [weak self] in
            defer {
                self?.taskBag.withLock { $0.sandboxHoldouts = nil }
                self?.runningSandboxHoldouts = false
            }
            var completed = 0
            for chk in validChecks {
                guard !Task.isCancelled else { break }
                let sessionID = UUID()
                guard let pass = door.pass(for: sessionID, route: preferredRoute)
                else {
                    self?.errorText = "Cloak Incognito gateway must be open to run Pi MicroVM verification."
                    return
                }
                let prompt = "Run this single verification command in the quarantined submission directory "
                    + "and exit with its exact status code: \(chk.command)"
                let stream = sup.run(.init(task: prompt, session: sessionID.uuidString, model: "cloak-auto-economy", pass: pass))
                var stdoutBuf = "", stderrBuf = "", exitStatus: Int32 = 1
                func appendChunk(_ data: Data, to buffer: inout String) {
                    let rem = 4_000 - buffer.count
                    guard rem > 0 else { return }
                    buffer += String(String(decoding: data.prefix(rem * 4), as: UTF8.self).prefix(rem)) + "\n"
                }
                do {
                    for try await ev in stream {
                        guard !Task.isCancelled else { break }
                        switch ev {
                        case .output(let d): appendChunk(d, to: &stdoutBuf)
                        case .error(let d): appendChunk(d, to: &stderrBuf)
                        case .exited(let t): exitStatus = t.status
                        }
                    }
                } catch is CancellationError {
                    break
                } catch {
                    let rem = 4_000 - stderrBuf.count
                    if rem > 0 { stderrBuf += String("\nSandbox error: \(error.localizedDescription)".prefix(rem)) }
                }
                guard !Task.isCancelled else { break }
                let outEx = String(stdoutBuf.prefix(4_000)), errEx = String(stderrBuf.prefix(4_000)), finalExit = exitStatus
                let _ = try? await executor.run {
                    struct P: Encodable {
                        let dataDir, taskId, submissionId, checkId, command, stdoutExcerpt, stderrExcerpt: String
                        let exitStatus: Int32
                        let executedInSandbox: Bool
                    }
                    return try CloakFFI.invoke("taskmarket.record_sandbox_holdout_result", params: P(
                        dataDir: dir, taskId: taskID, submissionId: submissionID,
                        checkId: chk.id, command: chk.command,
                        stdoutExcerpt: outEx, stderrExcerpt: errEx,
                        exitStatus: finalExit, executedInSandbox: true
                    )) as TMSandboxHoldoutVerdict
                }
                completed += 1
            }
            if !Task.isCancelled {
                await self?.loadSandboxHoldoutVerdicts(taskID: taskID, submissionID: submissionID)
                self?.notice = "Completed \(TaskmarketHelpers.plural(completed, "sandboxed hidden test")) inside Pi MicroVM."
            }
        }
        taskBag.withLock {
            $0.sandboxHoldouts?.cancel()
            $0.sandboxHoldouts = task
        }
        await task.value
    }

    // MARK: - Harnesses & Local Work Launch

    var preferredHarnessTool: DetectedCodingTool? {
        guard let want = snap?.config.defaultAgentHarness?.trimmingCharacters(in: .whitespacesAndNewlines), !want.isEmpty else { return nil }
        return allDetectedTools.first(where: { $0.id == want })
    }

    var missingDefaultHarnessID: String? {
        guard let want = snap?.config.defaultAgentHarness?.trimmingCharacters(in: .whitespacesAndNewlines), !want.isEmpty else { return nil }
        return allDetectedTools.contains(where: { $0.id == want }) ? nil : want
    }

    func workInPreferredHarness(taskID: String, rawJSON: String?) async {
        await startWork(taskID: taskID, rawJSON: rawJSON, tool: preferredHarnessTool)
    }

    private func registerMarginBudgetIfKnown(taskID: String, rewardMicroUSD: UInt64?, harnessID: String?) {
        let reward = rewardMicroUSD
            ?? highlightedTasks.first(where: { $0.id == taskID })?.summary.netRewardMicroUsd
            ?? browseResult?.tasks.first(where: { $0.id == taskID })?.summary.netRewardMicroUsd
            ?? 0
        guard reward > 0 else { return }
        let dir = dataDir, capBps = snap?.config.workerMarginCapBps ?? 5000
        Task.detached(priority: .utility) {
            try? CloakFFI.registerTaskMarginBudget(
                dataDir: dir,
                taskID: taskID,
                rewardMicroUSD: reward,
                marginCapBps: capBps,
                harnessID: harnessID
            )
        }
    }

    private enum PreparedWork: Sendable {
        case chat(Conversation)
        case harness(DetectedCodingTool, HarnessLaunchPlanDTO)
    }

    private func readBrief<T: Sendable>(_ value: String, isLink: Bool = false, decode: @escaping @Sendable (Data) throws -> T) async -> T? {
        let request = beginRead("detail")
        detailError = nil
        defer { endRead("detail", request) }
        let op = isLink ? "taskmarket.get_task_link" : "taskmarket.get_task"
        let key = isLink ? "link" : "taskId"
        let req = "{\"dataDir\":\(TaskmarketHelpers.jsonString(dataDir)),\"\(key)\":\(TaskmarketHelpers.jsonString(value))}"
        do {
            let result = try await ffi.run { try decode(CloakFFI.invokeRawJSONData(op, rawParamsJSON: req)) }
            if isCurrentRead("detail", request) { return result }
        } catch {
            if isCurrentRead("detail", request) { detailError = error.localizedDescription }
        }
        return nil
    }

    func startWork(taskID: String, rawJSON: String?, tool: DetectedCodingTool?) async {
        notice = nil
        if tool == nil {
            guard let app = AppDelegate.current else {
                errorText = "Local Chat is unavailable right now."
                return
            }
            if !app.conversations.isOpen {
                await app.conversations.open()
            }
            guard app.conversations.isOpen else {
                errorText = "Couldn't open Local Chat (Keychain unavailable). Open Chat and try again."
                return
            }
        }
        guard let chainID = snap?.config.chainId else {
            errorText = "Couldn’t confirm the active Taskmarket network. Refresh Taskmarket and try again."
            return
        }
        let json: String
        if let rawJSON, !rawJSON.isEmpty {
            cancelBrief()
            json = rawJSON
        }
        else { guard let brief = await readBrief(taskID, decode: { String(decoding: $0, as: UTF8.self) }) else { return }; json = brief }
        let dir = dataDir, port = settings.doorPort, request = beginRead("work")
        defer { endRead("work", request) }
        let knownSafety = highlightedTasks.first { $0.id == taskID && $0.rawJSON == json }?.summary.briefSafety
            ?? browseResult?.tasks.first { $0.id == taskID && $0.rawJSON == json }?.summary.briefSafety
        await runFFI { () -> (TMIsolatedWorkspace, PreparedWork, UInt64?) in
            let jsonData = Data(json.utf8)
            let root = try JSONSerialization.jsonObject(with: jsonData) as? [String: Any]
            let task = root?["task"] as? [String: Any] ?? root
            let id = (task?["id"] ?? task?["taskId"] ?? task?["task_id"]) as? String
            let refCode = (task?["referenceCode"] ?? task?["reference_code"]) as? String
            let description = (task?["description"] ?? task?["prompt"] ?? task?["brief"]) as? String
            let network = task?["chainId"] ?? task?["chain_id"]
            let taskChain = network as? UInt64 ?? (network as? String).flatMap(UInt64.init)
            let rawReward = task?["netRewardMicroUsd"] ?? task?["rewardMicroUsd"] ?? task?["reward"]
            let parsedReward = (rawReward as? NSNumber)?.uint64Value ?? (rawReward as? String).flatMap(UInt64.init)
            guard let task, taskID != "unknown", (id == taskID || refCode == taskID), let description, TaskmarketHelpers.nonEmpty(description) != nil,
                  taskChain == nil || taskChain == chainID else {
                throw CloakFFIError(code: "wrong_brief", message: "Couldn’t confirm this task on the active network. Refresh the list or check the link.")
            }
            let preparedDraft: Conversation?
            if tool == nil {
                struct Review: Decodable { let briefSafety: TMBriefSafety }
                let safety = knownSafety ?? (try? JSONDecoder().decode(Review.self, from: jsonData).briefSafety) ?? TMBriefSafety(flagged: false, riskLevel: "low", reasons: [])
                preparedDraft = try TaskmarketHelpers.chatDraft(task, id: taskID, chainID: chainID, description: description, safety: safety)
            } else { preparedDraft = nil }
            struct Request: Encodable { let dataDir: String; let rawTask: CloakFFIRawValue }
            let ws: TMIsolatedWorkspace = try CloakFFI.invoke("taskmarket.create_isolated_workspace", params: Request(dataDir: dir, rawTask: CloakFFIRawValue(json)))
            if let draft = preparedDraft { return (ws, .chat(draft), parsedReward) }
            guard let tool else { throw CloakFFIError(code: "wrong_brief", message: "Couldn’t prepare this Taskmarket draft.") }
            do {
                let plan = try CloakFFI.buildHarnessLaunchPlan(toolID: tool.id, toolName: tool.name, toolPath: tool.path, workspacePath: ws.workspacePath, promptSeed: ws.promptSeed, taskID: ws.taskId, doorPort: port)
                return (ws, .harness(tool, plan), parsedReward)
            } catch {
                throw CloakFFIError(code: "launch_plan_failed", message: "Couldn’t prepare the launch for \(tool.name). Open TASK_BRIEF.md in the prepared workspace.\n\(ws.workspacePath)")
            }
        } onSuccess: { ws, prepared, parsedReward in
            if !isCurrentRead("work", request) || activeChainID != chainID { return }
            registerMarginBudgetIfKnown(taskID: ws.taskId, rewardMicroUSD: parsedReward, harnessID: tool?.id ?? "cloak-chat")
            await scanWorkspaceDeliverables(taskID: ws.taskId)
            switch prepared {
            case .chat(let conversation):
                guard let app = AppDelegate.current else {
                    errorText = "Workspace ready at \(ws.workspacePath). Open Chat, then try again."
                    return
                }
                if !app.conversations.isOpen {
                    await app.conversations.open()
                }
                guard app.conversations.isOpen else {
                    errorText = "Workspace ready at \(ws.workspacePath). Open Chat, then try again."
                    return
                }
                activeSheet = nil
                notice = "Workspace ready at \(ws.workspacePath). Review the Taskmarket draft in Local Chat."
                app.openTaskmarketDraft(conversation)
                app.showChat()
            case .harness(let tool, let plan):
                activeSheet = nil
                launch(tool, plan: plan, workspace: ws)
            }
        }
    }

    private func launch(_ tool: DetectedCodingTool, plan: HarnessLaunchPlanDTO, workspace ws: TMIsolatedWorkspace) {
        var message = "Workspace ready at \(ws.workspacePath)\n"
        if plan.mode == "guiFolder" {
            let wsURL = URL(fileURLWithPath: ws.workspacePath, isDirectory: true)
            let appURL = URL(fileURLWithPath: tool.path)
            if FileManager.default.fileExists(atPath: tool.path) {
                NSWorkspace.shared.open([wsURL], withApplicationAt: appURL, configuration: NSWorkspace.OpenConfiguration())
                message += "Asked macOS to open the workspace in \(tool.name). "
            } else {
                NSWorkspace.shared.activateFileViewerSelecting([wsURL])
                message += "Couldn’t find \(tool.name). Asked Finder to show the workspace. "
            }
            message += Clipboard.copy(plan.clipboardPrompt ?? ws.promptSeed)
                ? "Prompt copied." : "Couldn’t copy the prompt. Open TASK_BRIEF.md in the workspace."
        } else {
            message += Clipboard.copy(plan.shellCommand)
                ? "Copied the \(tool.name) launch command. Cloak didn’t run it."
                : "Couldn’t copy the \(tool.name) launch command. Open TASK_BRIEF.md in the workspace."
        }
        notice = message
    }

    // MARK: - Post Task, Auto-Redact & Hidden Auto-Grading Tests

    func compileCleanRoomBrief() async {
        let brief = postDescription.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !brief.isEmpty else {
            errorText = "Enter a task description before running Auto-Redact."
            return
        }
        var customAliases: [[String: Any]] = []
        var autoTerms: [String] = []
        for rawLine in cleanRoomAliasText.split(whereSeparator: \.isNewline) {
            let line = rawLine.trimmingCharacters(in: .whitespacesAndNewlines)
            if line.isEmpty { continue }
            if let range = line.range(of: "=>") ?? line.range(of: "->") {
                let orig = line[..<range.lowerBound].trimmingCharacters(in: .whitespaces)
                let alias = line[range.upperBound...].trimmingCharacters(in: .whitespaces)
                if !orig.isEmpty && !alias.isEmpty { customAliases.append(["original": orig, "alias": alias, "category": "custom"]) }
            } else { autoTerms.append(line) }
        }
        let dir = dataDir, strip = cleanRoomStripComments, corpus = await buildLocalPrivateCorpus(probeText: String(brief.prefix(8_000)))
        let payload: [String: Any] = ["dataDir": dir, "brief": brief, "customAliases": customAliases, "autoTerms": autoTerms, "stripComments": strip, "includeConfigPrivateTerms": true, "privateCorpus": corpus]
        guard let reqData = try? JSONSerialization.data(withJSONObject: payload), let reqJSON = String(data: reqData, encoding: .utf8) else { return }
        await runWithSnapshot({ _ in
            try JSONDecoder().decode(TMCleanRoomAbstractResult.self, from: CloakFFI.invokeRawJSONData("taskmarket.abstract_task", rawParamsJSON: reqJSON))
        }) { res, _ in
            if cleanRoomOriginalBackup == nil { cleanRoomOriginalBackup = postDescription }
            postDescription = res.abstractedBrief
            cleanRoomResult = res
            let aliases = TaskmarketHelpers.plural(res.aliasCount, "alias", "aliases")
            let replacements = TaskmarketHelpers.plural(res.replacementsApplied, "replacement")
            notice = "Auto-redacted brief (\(aliases) sealed locally, \(replacements))."
        }
    }

    func restoreOriginalBriefFromCleanRoom() {
        let orig = cleanRoomOriginalBackup
        cleanRoomOriginalBackup = nil
        cleanRoomResult = nil
        if let orig { postDescription = orig }
    }

    func addHoldoutDraftItem() {
        let lbl = newHoldoutLabel.trimmingCharacters(in: .whitespacesAndNewlines)
        let exp = newHoldoutExpected.trimmingCharacters(in: .whitespacesAndNewlines)
        let maxV = newHoldoutMax.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !exp.isEmpty || (newHoldoutKind == "jsonNumericRange" && !maxV.isEmpty) else {
            errorText = "Enter an expected value, range bound, or sandbox command for the hidden test."
            return
        }
        if newHoldoutKind == "jsonNumericRange" {
            let lo = exp.isEmpty ? nil : Double(exp), hi = maxV.isEmpty ? nil : Double(maxV)
            if (!exp.isEmpty && !(lo?.isFinite ?? false)) || (!maxV.isEmpty && !(hi?.isFinite ?? false)) {
                errorText = "Numeric range bounds must be valid finite numbers (e.g. 0.5 and 100)."
                return
            }
            if let lo, let hi, lo > hi { errorText = "Numeric range minimum cannot exceed maximum."; return }
        }
        let uid = String(UUID().uuidString.prefix(8)).lowercased()
        holdoutItems.append(TMHoldoutDraftItem(
            id: "h-\(uid)",
            label: lbl.isEmpty ? "Hidden test (\(newHoldoutKind))" : lbl,
            kind: newHoldoutKind,
            target: newHoldoutTarget.trimmingCharacters(in: .whitespacesAndNewlines),
            expected: exp,
            maxVal: maxV,
            fileGlob: newHoldoutGlob.trimmingCharacters(in: .whitespacesAndNewlines),
            weight: 1
        ))
        newHoldoutLabel = ""; newHoldoutExpected = ""; newHoldoutMax = ""; errorText = nil
    }

    func removeHoldoutDraftItem(_ id: String) { holdoutItems.removeAll { $0.id == id } }

    func submitPostTaskDraft() async {
        guard await ensureReadyForWriteAction() else { return }
        let rewardMicro = TaskmarketHelpers.parseMicro(postRewardUSD), feeMicro = TaskmarketHelpers.parseMicro(postFeeUSD)
        guard let durSecs = TaskmarketHelpers.parseDurationSeconds(postDurationHours) else { errorText = "Enter a valid positive duration in hours (e.g. 24)."; return }
        let tags = Self.splitCSV(postTags)
        let desc = postDescription.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !desc.isEmpty, rewardMicro > 0 else { errorText = "Enter a task description and a positive reward amount."; return }
        guard desc.count <= 32_000 else { errorText = "Task description exceeds 32,000 characters (\(TaskmarketHelpers.formatCount(desc.count)))."; return }
        guard tags.count <= 12 else { errorText = "Taskmarket allows at most 12 tags (\(tags.count) entered)."; return }
        if activeChainID != postChain.rawValue { guard await patchConfig(chainId: postChain.rawValue) else { return } }
        let effTags = tags.isEmpty ? ["general"] : tags
        let firstLine = desc.split(whereSeparator: \.isNewline).first.map(String.init) ?? "Taskmarket Request"
        let title = String(firstLine.trimmingCharacters(in: CharacterSet(charactersIn: "# ").union(.whitespaces)).prefix(120))
        let thrRaw = holdoutThresholdPct.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let threshold = thrRaw.isEmpty ? 100 : Int(thrRaw), (1...100).contains(threshold) else {
            errorText = "Pass threshold must be an integer between 1 and 100."
            return
        }
        let corpus = await buildLocalPrivateCorpus(probeText: String(desc.prefix(8_000)))
        var draftPayload: [String: Any] = [
            "dataDir": dataDir, "title": title.isEmpty ? "Taskmarket Request" : title, "description": desc,
            "tags": effTags, "rewardMicroUsd": rewardMicro, "durationSecs": durSecs,
            "chainId": postChain.rawValue, "mode": postMode, "termsPreset": postTermsPreset.rawValue,
            "privateHoldoutChecks": holdoutItems.map { $0.toWireObject() }, "holdoutPassThresholdPct": threshold,
            "privateCorpus": corpus,
        ]
        if let cr = cleanRoomResult?.cleanRoomId { draftPayload["cleanRoomId"] = cr }
        guard let draftJSONData = try? JSONSerialization.data(withJSONObject: draftPayload),
              let draftJSON = String(data: draftJSONData, encoding: .utf8) else { return }
        let hadProtections = cleanRoomResult != nil || !holdoutItems.isEmpty
        await runWithSnapshot({ dir in
            let draft = try JSONDecoder().decode(TMTaskRequestDraft.self, from: CloakFFI.invokeRawJSONData("taskmarket.draft_task_request", rawParamsJSON: draftJSON))
            if !draft.readyToPropose {
                let findings = draft.disclosureScan.findings.joined(separator: "; ")
                throw CloakFFIError(code: "disclosure_blocked", message: "Blocked before posting: \(findings)")
            }
            struct PrepDraft: Encodable { let dataDir, draftId: String; let feeCeilingMicroUsd: UInt64 }
            return try CloakFFI.invoke("taskmarket.prepare_create_task_from_draft", params: PrepDraft(dataDir: dir, draftId: draft.draftId, feeCeilingMicroUsd: feeMicro)) as TMOp
        }) { op, _ in
            cleanRoomResult = nil; cleanRoomOriginalBackup = nil; holdoutItems = []
            activeSheet = .approval(op)
            notice = hadProtections
                ? "Draft checked with local protections sealed. Confirm with Touch ID to fund."
                : "Draft checked. Confirm with Touch ID to fund."
        }
    }

    // MARK: - Review Submissions Studio

    private func clearSelectedSubmissionState() {
        cancelArtifactPreviewLoad()
        cancelSandboxHoldouts()
        reviewedManifest = nil
        quarantinedReport = nil
        sandboxHoldoutVerdicts = []
        selectedPreviewArtifactID = nil
        loadingPreviewArtifactID = nil
        previewError = nil
        clearPreview()
    }

    private func resetReviewResults() {
        reviewList = nil
        selectedSubmission = nil
        clearSelectedSubmissionState()
        artifactPreviews = [:]
        artifactPreviewOrder = []
    }

    private func resetReview() {
        resetReviewResults()
        reviewFeedback = ""
        deabstractProjectRoot = ""
        reviewEscrowUSD = "1.00"
        reviewFeeUSD = "0.05"
    }

    private func clearPreview() {
        reviewVersion = UUID()
        deabstractResult = nil
        reintegrationOutcome = nil
    }

    func openReviewSubmissions(taskID: String, rewardMicro: UInt64?, evaluatorAddress: String? = nil) {
        resetReview()
        reviewTaskID = taskID
        if let r = rewardMicro, r > 0 { reviewEscrowUSD = ArcUSDC(microUnits: r).plainUSDString }
        activeSheet = .reviewSubmissions(evaluatorAddress: evaluatorAddress)
        if !taskID.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            Task { await loadSubmissions() }
        }
    }

    func loadSubmissions() async {
        let dir = dataDir, tid = reviewTaskID.trimmingCharacters(in: .whitespacesAndNewlines)
        reviewList = nil; selectedSubmission = nil; reviewedManifest = nil; quarantinedReport = nil; clearPreview()
        guard !tid.isEmpty else { return }
        let version = reviewVersion
        await runFFI {
            try CloakFFI.invoke("taskmarket.list_submissions", params: TMTaskIDReq(dataDir: dir, taskId: tid)) as TMSubmissionsRes
        } onSuccess: { res in
            guard reviewVersion == version, case .reviewSubmissions(_) = activeSheet else { return }
            guard res.taskId == tid else { errorText = "The submission list belongs to another task. Reload to retry."; return }
            reviewList = res
            selectedSubmission = res.submissions.first
            if let sid = res.submissions.first?.submissionId {
                await loadSubmissionManifest(taskID: tid, submissionID: sid)
                await loadSandboxHoldoutVerdicts(taskID: tid, submissionID: sid)
            }
        }
    }

    func loadSubmissionManifest(taskID: String, submissionID: String) async {
        let dir = dataDir, tid = taskID.trimmingCharacters(in: .whitespacesAndNewlines)
        guard reviewList?.taskId == tid, selectedSubmission?.submissionId == submissionID else { return }
        let version = reviewVersion
        await runFFI {
            try CloakFFI.invoke("taskmarket.get_submission_manifest", params: TMTaskSubReq(dataDir: dir, taskId: tid, submissionId: submissionID)) as TMSubmissionManifest
        } onSuccess: { manifest in
            guard reviewVersion == version else { return }
            guard manifest.taskId == tid, manifest.submissionId == submissionID else { errorText = "The manifest does not match this submission."; return }
            reviewedManifest = manifest
            if let first = manifest.artifacts.first, let aid = first.previewArtifactID {
                Task {
                    await fetchArtifactPreview(
                        taskID: tid,
                        submissionID: submissionID,
                        artifactID: aid,
                        fileName: first.fileName,
                        mimeType: first.mimeType,
                        expectedSha256: first.sha256
                    )
                }
            }
        }
    }

    func inspectSubmissionQuarantined(taskID: String, submissionID: String) async {
        let dir = dataDir, tid = taskID.trimmingCharacters(in: .whitespacesAndNewlines)
        guard reviewList?.taskId == tid, selectedSubmission?.submissionId == submissionID, !submissionID.isEmpty else { return }
        quarantinedReport = nil; clearPreview()
        let version = reviewVersion
        await runFFI {
            try CloakFFI.invoke("taskmarket.inspect_submission_quarantined", params: TMTaskSubReq(dataDir: dir, taskId: tid, submissionId: submissionID)) as TMQuarantinedReport
        } onSuccess: { rep in
            guard reviewVersion == version else { return }
            guard rep.taskId == tid, rep.submissionId == submissionID else { errorText = "The inspection does not match this submission."; return }
            quarantinedReport = rep
            if let hr = rep.holdoutReport {
                let passed = TaskmarketHelpers.formatCount(hr.passedCount)
                let total = TaskmarketHelpers.formatCount(hr.totalCount)
                let pct = TaskmarketHelpers.formatPct(hr.scorePct)
                notice = "Inspection complete · Hidden Auto-Grading \(passed)/\(total) (\(pct))."
            } else {
                notice = "Inspection complete (\(TaskmarketHelpers.plural(rep.files.count, "file")))."
            }
        }
    }

    func pickReintegrationProjectFolder() async {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        panel.prompt = "Select Project Root"
        let res = await presentPanel(panel)
        if res == .OK, let url = panel.url { deabstractProjectRoot = url.path }
    }

    func deabstractReviewedSubmission(taskID: String, submissionID: String) async {
        let dir = dataDir, tid = taskID.trimmingCharacters(in: .whitespacesAndNewlines)
        let root = deabstractProjectRoot.trimmingCharacters(in: .whitespacesAndNewlines)
        guard reviewList?.taskId == tid, selectedSubmission?.submissionId == submissionID, !submissionID.isEmpty else { return }
        clearPreview()
        let version = reviewVersion
        await runFFI {
            struct P: Encodable { let dataDir, cleanRoomOrTaskId, taskId, submissionId: String; let projectRoot: String? }
            return try CloakFFI.invoke("taskmarket.deabstract_submission", params: P(dataDir: dir, cleanRoomOrTaskId: tid, taskId: tid, submissionId: submissionID, projectRoot: root.isEmpty ? nil : root)) as TMCleanRoomDeabstractResult
        } onSuccess: { res in
            guard reviewVersion == version else { return }
            deabstractResult = res
            let terms = TaskmarketHelpers.plural(res.totalRestored, "redacted term")
            let files = TaskmarketHelpers.plural(res.files.count, "file")
            notice = res.stagedDiffManifest != nil
                ? "Restored \(terms) and staged drift-checked diff preview."
                : "Restored \(terms) across \(files)."
        }
    }

    func applyCleanRoomReintegration() async {
        guard let sess = deabstractResult?.stagedSessionId, let sha = deabstractResult?.stagedDiffManifest?.manifestSha256 else { return }
        let dir = dataDir
        await runFFI {
            struct P: Encodable { let dataDir, sessionId, approvedManifestSha256: String }
            return try CloakFFI.invoke("taskmarket.apply_reintegration", params: P(dataDir: dir, sessionId: sess, approvedManifestSha256: sha)) as TMStagedApplyOutcome
        } onSuccess: { out in
            guard deabstractResult?.stagedSessionId == sess else { return }
            reintegrationOutcome = out
            notice = "Applied restored diff to \(TaskmarketHelpers.plural(out.appliedPaths.count, "file"))."
        }
    }

    func pickAndStageArtifact(initialDirectory: URL? = nil) async {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.allowsMultipleSelection = false
        if let initialDirectory { panel.directoryURL = initialDirectory }
        guard await presentPanel(panel) == .OK, let url = panel.url else { return }
        let checkJSON = TaskmarketHelpers.checkSpecJSON(for: stageCheckKind)
        let mime = UTType(filenameExtension: url.pathExtension)?.preferredMIMEType ?? "application/octet-stream"
        let tid = stageTaskID.trimmingCharacters(in: .whitespacesAndNewlines)
        let name = url.lastPathComponent
        let scrubMeta = stageScrubMetadata
        await stageArtifactFile(
            taskID: tid,
            sourcePath: url.path,
            fileName: name,
            mimeType: mime,
            role: stageRole.rawValue,
            checkJSON: checkJSON
        ) { art in
            notice = stagingNotice(
                verb: "Staged",
                fileName: name,
                artifact: art,
                successText: "Staged, checked\(scrubMeta ? ", metadata-scrubbed" : ""), and verified \(name)."
            )
        }
    }

    private func buildLocalPrivateCorpus(probeText: String) async -> [[String]] {
        let d = UserDefaults.standard
        let mem = AppSettings.localUseMemory(in: d) ? LocalMemoryStore().load(syncHermes: AppSettings.localSyncHermesMemory(in: d)) : .init()
        let activeProj = AppSettings.activeProjectProfile(in: d)
        let folders = ProjectProfileResolver.effectiveApprovedFolders(active: activeProj, globalFolders: AppSettings.localApprovedFolders(in: d))
        return await Task.detached(priority: .utility) {
            LocalFolderRAGIndex.shared.buildPrivateCorpus(
                probeText: probeText, userMarkdown: mem.user, memoryMarkdown: mem.memory,
                projectName: activeProj?.name, projectNotes: activeProj?.localNotes, folders: folders
            )
        }.value
    }

    func runAdvisoryDisclosureReview(for op: TMOp, linkedArtifact: TMArtifact?) async {
        let rule = (snap?.config.disclosureReviewRule ?? disclosureRuleText).trimmingCharacters(in: .whitespacesAndNewlines)
        guard !rule.isEmpty else {
            errorText = "Set a plain-English Disclosure Review Rule in Agents & Setup first."
            return
        }
        var draft = op.createTaskDescriptionPreview ?? ""
        if draft.isEmpty, let art = linkedArtifact {
            let stagedURL: URL
            if let sp = art.stagedPath, !sp.isEmpty {
                stagedURL = URL(fileURLWithPath: sp)
            } else {
                let raw = String(art.fileName.map { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "." || $0 == "-" || $0 == "_") ? $0 : "_" }.prefix(96))
                let clean = raw.drop(while: { $0 == "." })
                stagedURL = URL(fileURLWithPath: dataDir).appending(path: "taskmarket/staging/\(art.artifactId)-\(clean.isEmpty ? "artifact.bin" : String(clean))")
            }
            draft = (try? String(contentsOf: stagedURL, encoding: .utf8)) ?? ""
        }
        if draft.isEmpty { draft = op.exactEffect }
        advisoryReviewLoading = true; errorText = nil; defer { advisoryReviewLoading = false }
        let target: (baseURL: String, modelID: String)? = await {
            if let ext = AppSettings.externalLocalSelection(in: .standard) { return (ext.baseURL.absoluteString, ext.modelID) }
            #if DARKBLOOM
            if let dm = AppDelegate.current?.madeDarkbloomMode, dm.isOn, let ep = dm.localEndpointURL, let mid = dm.activeServingModelIDs.first { return (ep.absoluteString, mid) }
            #endif
            if let s = await LocalServerDiscovery.discover(includeAuxiliary: true).first { return (s.baseURL.absoluteString, s.modelID) }
            return nil
        }()
        guard let target else {
            errorText = "No local OpenAI-compatible model endpoint found on 127.0.0.1. Start a local model server (Ollama / LM Studio / llama-server / Darkbloom) to run $0 local disclosure review."
            return
        }
        let dText = draft
        let res = await Task.detached(priority: .userInitiated) {
            Result { try CloakFFI.runLocalDisclosureReview(baseURL: target.baseURL, modelID: target.modelID, draftText: dText, userRule: rule) }
        }.value
        switch res {
        case .success(let review): advisoryReview = review; advisoryReviewOpID = op.opId
        case .failure(let err): errorText = err.localizedDescription
        }
    }

    // MARK: - One-Click Touch ID Operations (Prepare -> Confirm Sheet -> Approve + Execute)

    /// Ensures wallet, activation, and legal terms are ready before preparing a write action.
    func ensureReadyForWriteAction() async -> Bool {
        if isBreakUIActive { return true }
        if isOfflineSessionActive {
            errorText = "Offline Session is active — end Offline Session to perform Taskmarket actions."
            return false
        }
        guard snap?.networkGate.allowed == true else {
            errorText = snap?.networkGate.reason ?? "Switch to All modes in Settings → General to perform Taskmarket actions."
            return false
        }
        if !vaultWalletSealed {
            notice = "Set up a vault-sealed Base wallet first to perform Taskmarket actions."
            openTour()
            return false
        }
        if snap?.config.enabled != true {
            guard await patchConfig(enabled: true) else { return false }
        }
        if legalNeedsAction {
            openLegalConsent()
            return false
        }
        return true
    }

    func prepareActionWithGate(
        kind: String,
        taskID: String?,
        worker: String? = nil,
        submissionID: String? = nil,
        artifactID: String? = nil,
        bodyJSON: String = "{}",
        escrowMicro: UInt64 = 0,
        feeMicro: UInt64? = nil
    ) async {
        guard await ensureReadyForWriteAction() else { return }
        await prepareOp(
            kind: kind,
            taskID: taskID,
            worker: worker ?? walletAddr,
            submissionID: submissionID,
            artifactID: artifactID,
            bodyJSON: bodyJSON,
            escrowMicro: escrowMicro,
            feeMicro: feeMicro ?? TaskmarketHelpers.parseMicro(actionFeeUSD)
        )
    }

    func prepareOp(kind: String, taskID: String?, worker: String?, submissionID: String? = nil, artifactID: String?, bodyJSON: String, escrowMicro: UInt64, feeMicro: UInt64) async {
        struct P: Encodable, Sendable {
            let dataDir, kind: String
            let taskId, workerAddress, submissionId, artifactId: String?
            let body: CloakFFIRawValue
            let escrowMicroUsd, feeCeilingMicroUsd: UInt64
        }
        await invokeWithSnapshot("taskmarket.prepare_op", params: P(
            dataDir: dataDir, kind: kind, taskId: taskID, workerAddress: worker,
            submissionId: submissionID, artifactId: artifactID,
            body: CloakFFIRawValue(bodyJSON), escrowMicroUsd: escrowMicro, feeCeilingMicroUsd: feeMicro
        ), as: TMOp.self) { op, _ in
            activeSheet = .approval(op)
        }
    }

    func approveOp(_ op: TMOp, executeAfter: Bool) async -> Bool {
        let liveOp = snap?.operations.first(where: { $0.opId == op.opId }) ?? op
        if liveOp.phase == "approved" && executeAfter {
            await executeOp(liveOp.opId)
            return true
        }
        guard liveOp.phase == "prepared" else {
            errorText = "Operation \(liveOp.opId.prefix(8)) is already \(liveOp.phase)."
            return false
        }
        var biometricVerified = false
        if (snap?.config.requireBiometricOnFinancialOps ?? true) && TaskmarketHelpers.isFinancial(liveOp.kind) {
            do {
                try await OwnerAuth.authenticateForSigning(reason: "Confirm Taskmarket action: \(liveOp.exactEffect)", bypassGrace: true)
                biometricVerified = true
            } catch {
                errorText = "Touch ID / password verification cancelled — nothing was signed or sent."
                return false
            }
        }
        struct P: Encodable, Sendable { let dataDir, opId: String; let artifactId: String?; let biometricVerified: Bool }
        let opID = liveOp.opId
        var succeeded = false
        let approveParams = P(
            dataDir: dataDir,
            opId: opID,
            artifactId: liveOp.artifactId,
            biometricVerified: biometricVerified
        )
        await invokeWithSnapshot("taskmarket.approve_op", params: approveParams, as: TMOp.self) { _, _ in
            succeeded = true
            if executeAfter {
                await executeOp(opID)
            } else {
                notice = "Approved action \(opID.prefix(8))."
                activeSheet = nil
            }
        }
        return succeeded
    }

    private func runOpWithSnapshotRefresh<T: Sendable>(
        _ work: @escaping @Sendable (String) throws -> T
    ) async -> T? {
        let dir = dataDir
        inFlightCount += 1
        errorText = nil
        defer { inFlightCount = max(0, inFlightCount - 1) }

        let outcome: (Result<T, Error>, TMSnapshot?)
        do {
            outcome = try await ffi.run {
                let result = Result { try work(dir) }
                let refreshed: TMSnapshot? = try? CloakFFI.invoke("taskmarket.snapshot", params: TMDirReq(dataDir: dir))
                return (result, refreshed)
            }
        } catch is CancellationError {
            return nil
        } catch {
            errorText = error.localizedDescription
            return nil
        }

        if let latestSnap = outcome.1 { applySnapshot(latestSnap) }
        switch outcome.0 {
        case .failure(let err):
            errorText = err.localizedDescription
            return nil
        case .success(let value):
            return value
        }
    }

    func executeOp(_ opID: String) async {
        guard vaultWalletSealed else {
            errorText = "Create or seal a Taskmarket wallet first."
            return
        }
        var effectivePolicy = AppSettings.spendPolicy(in: .standard)
        if effectivePolicy.enabled, let door = AppDelegate.current?.door {
            await door.refreshSpendSnapshot()
            let shared = door.spendSnapshot
            if shared.corruption != nil {
                errorText = "Blocked by Cloak Spend Guardrails: shared spending ledger could not be verified. "
                    + "Recover it in Connected Apps first."
                return
            }
            let (tSum, tOv) = shared.spentTodayMicroUSD.addingReportingOverflow(shared.reservedMicroUSD)
            let otherToday = tOv ? UInt64.max : tSum
            effectivePolicy.dailyLimitMicroUSD = effectivePolicy.dailyLimitMicroUSD > otherToday ? effectivePolicy.dailyLimitMicroUSD - otherToday : 0
            if let mLim = effectivePolicy.monthlyLimitMicroUSD {
                let (mSum, mOv) = shared.spentThisMonthMicroUSD.addingReportingOverflow(shared.reservedThisMonthMicroUSD)
                let otherMonth = mOv ? UInt64.max : mSum
                effectivePolicy.monthlyLimitMicroUSD = mLim > otherMonth ? mLim - otherMonth : 0
            }
        }
        let spendPolicy = TMFFISpendPolicy(from: effectivePolicy)
        let fallbackPin = pinAddressText
        guard let (op, opData) = await runOpWithSnapshotRefresh({ dir -> (TMOp, Data) in
            struct P: Encodable { let dataDir, opId: String; let spendPolicy: TMFFISpendPolicy }
            let opData = try CloakFFI.invokeRawJSONData(
                "taskmarket.execute_op",
                params: P(dataDir: dir, opId: opID, spendPolicy: spendPolicy)
            )
            return (try JSONDecoder().decode(TMOp.self, from: opData), opData)
        }) else { return }

        switch op.phase {
        case "completed":
            notice = "Completed \(op.approvalSummary)."
            if op.kind == "setWithdrawalAddress", let rec = TaskmarketHelpers.extractRecoveryCode(fromExecuteOpData: opData) {
                recoverySavedAcknowledged = false
                activeSheet = .recoveryCode(TMRecoveryCodeInfo(chainID: op.chainId, address: rec.address ?? fallbackPin, code: rec.code))
            } else {
                activeSheet = nil
            }
            if snap?.networkGate.allowed == true {
                await refreshWalletBalance(background: true)
                await loadMyWorkOverview(background: true)
                if let tid = op.taskId, tid == selectedTaskID {
                    await launchSelectedTaskHydration(
                        taskID: tid,
                        isLink: false,
                        linkValue: tid,
                        initialSummary: selectedTaskBundle?.detail.summary,
                        bypassCache: true
                    )
                }
            }
        case let phase where TaskmarketHelpers.isRecoverable(phase):
            let fallbackMsg = "Action needs reconciliation (\(phase)) — do not repay. "
                + "Use Reconcile Intent to verify server status."
            errorText = op.userMessage ?? op.lastError ?? fallbackMsg
            if case .approval(let cur) = activeSheet, cur.opId == op.opId { activeSheet = .approval(op) }
        case "failed":
            errorText = op.userMessage ?? op.lastError ?? "Action failed. Review details before retrying."
            if case .approval(let cur) = activeSheet, cur.opId == op.opId { activeSheet = .approval(op) }
        case "cancelled":
            notice = "Operation \(op.opId.prefix(8)) was cancelled."
            if case .approval(let cur) = activeSheet, cur.opId == op.opId { activeSheet = nil }
        default:
            errorText = op.userMessage ?? op.lastError ?? "Action is in \(op.phase) state and has not completed yet."
            if case .approval(let cur) = activeSheet, cur.opId == op.opId { activeSheet = .approval(op) }
        }
    }

    func retryOp(_ opID: String) async {
        guard let op = await runOpWithSnapshotRefresh({ dir in
            try CloakFFI.invoke("taskmarket.retry_op", params: TMOpIDReq(dataDir: dir, opId: opID)) as TMOp
        }) else { return }
        if op.phase == "completed" {
            notice = "Reconciled and completed \(op.approvalSummary)."
            if case .approval(let cur) = activeSheet, cur.opId == op.opId { activeSheet = nil }
            if snap?.networkGate.allowed == true {
                await refreshWalletBalance(background: true)
                await loadMyWorkOverview(background: true)
            }
        } else if op.phase == "failed" {
            errorText = op.userMessage ?? op.lastError ?? "Reconciliation reported failure."
        } else {
            notice = "Reconciliation checked (\(op.phase)). \(op.userMessage ?? "")".trimmingCharacters(in: .whitespaces)
        }
    }

    func cancelOp(_ opID: String) async {
        await invokeWithSnapshot("taskmarket.cancel_op", params: TMOpIDReq(dataDir: dataDir, opId: opID), as: TMOp.self) { _, _ in
            notice = "Cancelled operation \(opID.prefix(8))."
        }
    }

    func pollEvents() async {
        let dir = dataDir, tids = Array(Set((snap?.operations ?? []).compactMap(\.taskId)))
        await runFFI {
            try CloakFFI.invoke("taskmarket.poll_events", params: TMPollEventsReq(dataDir: dir, trackedTaskIds: tids)) as TMPollRes
        } onSuccess: {
            applySnapshot($0.snapshot)
            watcherLastPollAt = .now
            notice = "Polled event feed: \(TaskmarketHelpers.plural($0.added.count, "new event"))."
        }
    }

    func ackNotifications() async {
        let dir = dataDir
        await runFFI {
            struct P: Encodable {
                let dataDir: String
                let ids: [String]
            }
            return try CloakFFI.invoke("taskmarket.ack_notifications", params: P(dataDir: dir, ids: [])) as TMAckNotifsRes
        } onSuccess: {
            applySnapshot($0.snapshot)
            notice = "Cleared \(TaskmarketHelpers.plural($0.cleared, "unread notification"))."
        }
    }

    func loadActionQueue() async {
        await runWalletRead("actionQueue", skipInBreakUI: false, { dir in
            struct P: Encodable {
                let dataDir: String
                let limit: UInt32
            }
            return try CloakFFI.invoke("taskmarket.action_queue", params: P(dataDir: dir, limit: 20)) as TMActionQueueRes
        }) { res in
            actionQueue = res.items ?? []
            notice = "Loaded \(TaskmarketHelpers.plural(actionQueue.count, "action item"))."
        }
    }

    // MARK: - Playbook, LoRA Flywheel & Dead-End Memory

    func recordOutcome() async {
        struct P: Encodable, Sendable {
            let dataDir, taskId, category, modelId, winningNotes: String
            let tags: [String]
            let adapterId: String?
            let accepted: Bool
            let rating: Int
            let netRewardMicroUsd, bonusMicroUsd, cloudSpendMicroUsd, feesMicroUsd, computeSecs: UInt64
        }
        let rRaw = outcomeRating.trimmingCharacters(in: .whitespacesAndNewlines)
        let sRaw = outcomeSecs.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let rating = Int(rRaw), (0...100).contains(rating) else { errorText = "Outcome rating must be an integer between 0 and 100."; return }
        guard let secs = sRaw.isEmpty ? 0 : UInt64(sRaw) else { errorText = "Compute seconds must be a non-negative integer."; return }
        let tags = Self.splitCSV(outcomeTags)
        let params = P(
            dataDir: dataDir, taskId: outcomeTaskID.trimmingCharacters(in: .whitespacesAndNewlines),
            category: outcomeCategory.trimmingCharacters(in: .whitespacesAndNewlines),
            modelId: outcomeModelID.trimmingCharacters(in: .whitespacesAndNewlines),
            winningNotes: outcomeNotes, tags: tags, adapterId: TaskmarketHelpers.nonEmpty(outcomeAdapterID),
            accepted: outcomeAccepted, rating: rating,
            netRewardMicroUsd: TaskmarketHelpers.parseMicro(outcomeNetUSD),
            bonusMicroUsd: TaskmarketHelpers.parseMicro(outcomeBonusUSD),
            cloudSpendMicroUsd: TaskmarketHelpers.parseMicro(outcomeCloudUSD),
            feesMicroUsd: TaskmarketHelpers.parseMicro(outcomeFeesUSD), computeSecs: secs
        )
        await invokeWithSnapshot("taskmarket.record_outcome", params: params, as: TMRecordOutcomeRes.self) { _, _ in
            outcomeTaskID = ""; outcomeNotes = ""; notice = "Recorded outcome in local Taskmarket playbook."
        }
    }

    func exportLoraJSONL() async {
        let panel = NSSavePanel()
        panel.nameFieldStringValue = "taskmarket-lora-training.jsonl"
        panel.allowedContentTypes = [.plainText]
        guard await presentPanel(panel) == .OK, let url = panel.url else { return }
        let dir = dataDir, outPath = url.path
        await runFFI {
            struct P: Encodable { let dataDir, outputPath: String }
            return try CloakFFI.invoke("taskmarket.export_lora_jsonl", params: P(dataDir: dir, outputPath: outPath)) as TMExportLoraRes
        } onSuccess: {
            let rows = TaskmarketHelpers.plural($0.exportedCount, "LoRA training row")
            notice = "Exported \(rows) to \($0.outputPath)."
        }
    }

    func prepareLoraFlywheel(category: String, baseModel: String?) async {
        let cat = category.trimmingCharacters(in: .whitespacesAndNewlines), base = baseModel?.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cat.isEmpty else { return }
        struct P: Encodable, Sendable { let dataDir, category: String; let baseModelId: String?; let hostRamBytes: UInt64 }
        await invokeWithSnapshot("taskmarket.prepare_lora_flywheel", params: P(dataDir: dataDir, category: cat, baseModelId: base?.isEmpty == true ? nil : base, hostRamBytes: ProcessInfo.processInfo.physicalMemory), as: TMLoraFlywheelPrep.self) { rep, _ in
            loraPrepReport = rep; promoteCategory = rep.category; promoteBaseModel = rep.baseModelId
            if promoteAdapterID.isEmpty { promoteAdapterID = "\(rep.category)-lora-v1" }
            notice = "Prepared scrubbed LoRA dataset (\(TaskmarketHelpers.plural(rep.dataset.rowCount, "row"))) & Apple Silicon RAM plan for \(rep.category)."
        }
    }

    func promoteSpecialistAdapter() async {
        let cat = promoteCategory.trimmingCharacters(in: .whitespacesAndNewlines), base = promoteBaseModel.trimmingCharacters(in: .whitespacesAndNewlines), adp = promoteAdapterID.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cat.isEmpty, !base.isEmpty, !adp.isEmpty else { errorText = "Category, base model ID, and LoRA adapter ID are required."; return }
        guard let bp = Double(promoteBasePass.trimmingCharacters(in: .whitespacesAndNewlines)), bp.isFinite, (0...100).contains(bp),
              let ap = Double(promoteAdapterPass.trimmingCharacters(in: .whitespacesAndNewlines)), ap.isFinite, (0...100).contains(ap),
              let bt = Double(promoteBaseTps.trimmingCharacters(in: .whitespacesAndNewlines)), bt.isFinite, bt > 0,
              let at = Double(promoteAdapterTps.trimmingCharacters(in: .whitespacesAndNewlines)), at.isFinite, at > 0
        else {
            errorText = "Enter valid finite metrics: pass rates between 0 and 100%, and throughput > 0 tok/s."
            return
        }
        struct P: Encodable, Sendable { let dataDir, category, baseModelId, adapterId: String; let datasetSha256: String?; let basePassPct, adapterPassPct, baseTps, adapterTps: Double }
        let dsSha = loraPrepReport?.category == cat ? loraPrepReport?.dataset.datasetSha256 : nil
        await invokeWithSnapshot("taskmarket.promote_specialist_adapter", params: P(dataDir: dataDir, category: cat, baseModelId: base, adapterId: adp, datasetSha256: dsSha, basePassPct: bp, adapterPassPct: ap, baseTps: bt, adapterTps: at), as: TMPromoteAdapterRes.self) { res, _ in
            lastPromotionSummary = res.decision.summary
            let delta = TaskmarketHelpers.formatPct(res.decision.qualityDeltaPct, signed: true, decimals: 1)
            notice = res.decision.promoteRecommended
                ? "Promoted specialist LoRA \(adp) for \(cat) (\(delta))."
                : "Promotion blocked: \(res.decision.summary)"
        }
    }

    func rollbackSpecialistAdapter(category: String) async {
        await updateAndRefresh { dir in
            struct P: Encodable { let dataDir, category: String }
            struct R: Decodable { let rolledBack: Bool }
            let result: R = try CloakFFI.invoke("taskmarket.rollback_specialist_adapter", params: P(dataDir: dir, category: category))
            return result.rolledBack ? "Rolled back the specialist for \(category)." : "No specialist was rolled back for \(category)."
        }
    }

    func recordDeadEnd() async {
        let sc = deadEndScope.trimmingCharacters(in: .whitespacesAndNewlines), ti = deadEndTitle.trimmingCharacters(in: .whitespacesAndNewlines)
        let ap = deadEndApproach.trimmingCharacters(in: .whitespacesAndNewlines), sy = deadEndSymptom.trimmingCharacters(in: .whitespacesAndNewlines), ru = deadEndRule.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !sc.isEmpty, !ti.isEmpty, !ru.isEmpty else { errorText = "Scope, title, and avoidance rule are required to record a dead-end."; return }
        let tags = Self.splitCSV(deadEndTags)
        if sc.count > 80 || ti.count > 140 || ap.count > 800 || sy.count > 800 || ru.count > 600 || tags.count > 12 || tags.contains(where: { $0.count > 40 }) {
            errorText = "Dead-end exceeds limits (scope ≤ 80, title ≤ 140, approach/symptom ≤ 800, rule ≤ 600, ≤ 12 tags of ≤ 40 chars)."
            return
        }
        struct P: Encodable, Sendable { let dataDir, scope, title, attemptedApproach, failureSymptom, avoidanceRule, callerLabel: String; let tags: [String] }
        await invokeWithSnapshot("taskmarket.record_dead_end", params: P(dataDir: dataDir, scope: sc, title: ti, attemptedApproach: ap, failureSymptom: sy, avoidanceRule: ru, callerLabel: "desktop-owner", tags: tags), as: TMDeadEnd.self) { _, _ in
            deadEndTitle = ""; deadEndApproach = ""; deadEndSymptom = ""; deadEndRule = ""; deadEndTags = ""
            notice = "Recorded cross-harness dead-end (secrets scrubbed; auto-injected into future workspaces)."
        }
    }

    func dismissScoutAlert(_ alertID: String) async {
        await updateAndRefresh { dir in
            struct P: Encodable { let dataDir, alertId: String }
            struct R: Decodable { let dismissed: Bool }
            let result: R = try CloakFFI.invoke("taskmarket.dismiss_scout_alert", params: P(dataDir: dir, alertId: alertID))
            return result.dismissed ? "Dismissed scout alert." : "No scout alert was dismissed."
        }
    }

    private func runWithSnapshot<R: Sendable>(
        _ work: @escaping @Sendable (String) throws -> R,
        onSuccess: @MainActor (R, TMSnapshot) async -> Void
    ) async {
        let dir = dataDir
        await runFFI({
            let result = try work(dir)
            let snapshot: TMSnapshot = try CloakFFI.invoke("taskmarket.snapshot", params: TMDirReq(dataDir: dir))
            return (result, snapshot)
        }) { r, s in
            applySnapshot(s)
            await onSuccess(r, s)
        }
    }

    private func invokeWithSnapshot<P: Encodable & Sendable, R: Decodable & Sendable>(
        _ op: String,
        params: P,
        as _: R.Type = R.self,
        onSuccess: @MainActor (R, TMSnapshot) async -> Void
    ) async {
        await runWithSnapshot({ _ in try CloakFFI.invoke(op, params: params) as R }, onSuccess: onSuccess)
    }

    private func updateAndRefresh(_ update: @escaping @Sendable (String) throws -> String) async {
        let dir = dataDir
        notice = nil
        await runFFI {
            let message = try update(dir)
            let snapshot = Result { try CloakFFI.invoke("taskmarket.snapshot", params: TMDirReq(dataDir: dir)) as TMSnapshot }
            return (message, snapshot)
        } onSuccess: { message, snapshot in
            notice = message
            switch snapshot {
            case .success(let state): applySnapshot(state)
            case .failure(let error): errorText = "Couldn’t refresh Taskmarket. \(error.localizedDescription)"
            }
        }
    }

    func copyEconomyAutoModelID() {
        copyToPasteboard("cloak-auto-economy", label: "Copied `cloak-auto-economy` — set as model in any local harness for $0 Local-First auto-escalation.")
    }

    func copyToPasteboard(_ text: String, label: String) {
        notice = Clipboard.copy(text) ? label : "Copy failed. Try again."
    }

    // MARK: - FFI Runner

    private func runFFI<T: Sendable>(background: Bool = false, _ work: @escaping @Sendable () throws -> T, onSuccess: @MainActor (T) async -> Void) async {
        if !background { inFlightCount += 1; errorText = nil }
        defer { if !background { inFlightCount = max(0, inFlightCount - 1) } }
        do {
            let result = try await ffi.run(work)
            guard !Task.isCancelled else { return }
            await onSuccess(result)
        } catch is CancellationError {
            return
        } catch {
            if !background { errorText = error.localizedDescription }
        }
    }

    // MARK: - Break-UI Dev Overlay

    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    private struct SavedBreakUILive {
        let snap: TMSnapshot?
        let bal: TMWalletBalance?
        let aq: [TMActionQueueItem]
        let err: String?
        let desc: String
        let tags: String
        let browse: TMBrowseResult?
        let highlighted: [TMTaskListing]
        let highlightedErr: String?
        let selectedID: String?
        let bundle: TMTaskDetailBundle?
        let profile: TMAgentProfile?
        let myWork: TMMyWorkOverview?
        let vaults: TMSponsoredVaultsOverview?
        let wakeups: [TMWakeupFilterRow]
        let runs: [String: TMSandboxRunState]
        let wsFiles: [String: [TMWorkspaceDeliverable]]
        let previews: [String: TMArtifactPreview]
        let previewOrder: [String]
        let displayNameDraft: String
        let listingListed: Bool
        let listingAvailability: String
        let listingDescription: String
        let listingSpecialtiesText: String
        let listingRolesText: String
        let listingCapacityText: String
        let reviewTaskID: String
        let reviewList: TMSubmissionsRes?
        let selectedSubmission: TMSubmissionSummary?
        let reviewedManifest: TMSubmissionManifest?
        let quarantinedReport: TMQuarantinedReport?
        let sandboxHoldoutVerdicts: [TMSandboxHoldoutVerdict]
        let selectedPreviewArtifactID: String?
        let autoRedactEnabled: Bool
        let cleanRoomOriginalBackup: String?
        let cleanRoomResult: TMCleanRoomAbstractResult?
        let actionGraph: TMActionGraphReport?
        let localModelCountOverride: Int?
        let offlineSessionOverride: Bool?
        let legalNeedsActionOverride: Bool?
    }

    @ObservationIgnored private var savedBreakUILive: SavedBreakUILive?

    func applyBreakUIOverlay(_ ov: TMTaskmarketBreakUIOverlay?) {
        guard let ov else {
            if let s = savedBreakUILive {
                snap = s.snap
                walletBalance = s.bal
                actionQueue = s.aq
                errorText = s.err
                postDescription = s.desc
                postTags = s.tags
                browseResult = s.browse
                highlightedTasks = s.highlighted
                highlightedError = s.highlightedErr
                selectedTaskID = s.selectedID
                selectedTaskBundle = s.bundle
                agentProfile = s.profile
                myWorkOverview = s.myWork
                sponsoredVaults = s.vaults
                wakeupFilters = s.wakeups
                sandboxRuns = s.runs
                workspaceFilesByTask = s.wsFiles
                displayNameDraft = s.displayNameDraft
                listingListed = s.listingListed
                listingAvailability = s.listingAvailability
                listingDescription = s.listingDescription
                listingSpecialtiesText = s.listingSpecialtiesText
                listingRolesText = s.listingRolesText
                listingCapacityText = s.listingCapacityText
                reviewTaskID = s.reviewTaskID
                reviewList = s.reviewList
                selectedSubmission = s.selectedSubmission
                reviewedManifest = s.reviewedManifest
                quarantinedReport = s.quarantinedReport
                sandboxHoldoutVerdicts = s.sandboxHoldoutVerdicts
                selectedPreviewArtifactID = s.selectedPreviewArtifactID
                artifactPreviews = s.previews
                artifactPreviewOrder = s.previewOrder
                autoRedactEnabled = s.autoRedactEnabled
                cleanRoomOriginalBackup = s.cleanRoomOriginalBackup
                cleanRoomResult = s.cleanRoomResult
                actionGraph = s.actionGraph
                breakUILocalModelCountOverride = s.localModelCountOverride
                breakUIOfflineSessionOverride = s.offlineSessionOverride
                breakUILegalNeedsActionOverride = s.legalNeedsActionOverride
                savedBreakUILive = nil
                if snap == nil {
                    Task { await syncProfileAndLoad() }
                } else if isWorkbenchVisible {
                    startWatcherIfNeeded()
                }
            }
            return
        }
        if savedBreakUILive == nil {
            savedBreakUILive = SavedBreakUILive(
                snap: snap, bal: walletBalance, aq: actionQueue, err: errorText, desc: postDescription, tags: postTags,
                browse: browseResult, highlighted: highlightedTasks, highlightedErr: highlightedError,
                selectedID: selectedTaskID, bundle: selectedTaskBundle, profile: agentProfile,
                myWork: myWorkOverview, vaults: sponsoredVaults, wakeups: wakeupFilters,
                runs: sandboxRuns, wsFiles: workspaceFilesByTask, previews: artifactPreviews, previewOrder: artifactPreviewOrder,
                displayNameDraft: displayNameDraft, listingListed: listingListed, listingAvailability: listingAvailability,
                listingDescription: listingDescription, listingSpecialtiesText: listingSpecialtiesText,
                listingRolesText: listingRolesText, listingCapacityText: listingCapacityText,
                reviewTaskID: reviewTaskID, reviewList: reviewList, selectedSubmission: selectedSubmission,
                reviewedManifest: reviewedManifest, quarantinedReport: quarantinedReport,
                sandboxHoldoutVerdicts: sandboxHoldoutVerdicts, selectedPreviewArtifactID: selectedPreviewArtifactID,
                autoRedactEnabled: autoRedactEnabled,
                cleanRoomOriginalBackup: cleanRoomOriginalBackup, cleanRoomResult: cleanRoomResult,
                actionGraph: actionGraph,
                localModelCountOverride: breakUILocalModelCountOverride,
                offlineSessionOverride: breakUIOfflineSessionOverride,
                legalNeedsActionOverride: breakUILegalNeedsActionOverride
            )
        }
        stopWatcher()
        if let s = ov.snap { snap = s }
        walletBalance = ov.balance
        actionQueue = ov.queue
        errorText = ov.err
        postDescription = ov.desc
        postTags = ov.tags
        browseResult = ov.browseResult
        highlightedTasks = ov.highlightedTasks
        highlightedError = nil
        selectedTaskBundle = ov.selectedBundle
        selectedTaskID = ov.selectedBundle?.id
        agentProfile = ov.agentProfile
        myWorkOverview = ov.myWorkOverview
        sponsoredVaults = ov.sponsoredVaults
        wakeupFilters = ov.wakeupFilters
        sandboxRuns = ov.sandboxRuns
        workspaceFilesByTask = ov.workspaceFilesByTask
        artifactPreviews = ov.artifactPreviews
        artifactPreviewOrder = Array(ov.artifactPreviews.keys)
        if let p = ov.agentProfile {
            displayNameDraft = p.displayName ?? ""
            listingListed = p.listed
            listingAvailability = p.availability ?? "available"
            listingDescription = p.description ?? ""
            listingSpecialtiesText = p.specialties.joined(separator: ", ")
            listingRolesText = p.roles.joined(separator: ", ")
            listingCapacityText = p.capacity.map(String.init) ?? "2"
        }
        if let rl = ov.reviewList {
            reviewTaskID = rl.taskId
            reviewList = rl
            selectedSubmission = ov.selectedSubmission
            reviewedManifest = ov.reviewedManifest
            quarantinedReport = ov.quarantinedReport
            sandboxHoldoutVerdicts = ov.sandboxHoldoutVerdicts
            selectedPreviewArtifactID = ov.reviewedManifest?.artifacts.first?.previewArtifactID
            artifactPreviews = ov.artifactPreviews
            artifactPreviewOrder = Array(ov.artifactPreviews.keys)
        }
        cleanRoomOriginalBackup = ov.cleanRoomOriginalBackup
        cleanRoomResult = ov.cleanRoomResult
        if ov.cleanRoomResult != nil { autoRedactEnabled = true }
        actionGraph = ov.actionGraph
        breakUILocalModelCountOverride = ov.localModelCountOverride
        breakUIOfflineSessionOverride = ov.offlineSessionOverride
        breakUILegalNeedsActionOverride = ov.legalNeedsActionOverride
    }
    #endif
}
