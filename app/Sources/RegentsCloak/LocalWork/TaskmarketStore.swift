import AppKit
import CloakChat
import CloakControl
import CloakFFI
import CloakSupervisor
import Foundation
import LocalAuthentication
import Observation
import UniformTypeIdentifiers
/// Dedicated cooperative actor running synchronous Rust FFI off the `@MainActor` while inheriting caller cancellation.
private actor TaskmarketFFIExecutor { func run<T: Sendable>(_ work: @Sendable () throws -> T) throws -> T { try Task.checkCancellation(); return try work() } }
@MainActor @Observable final class TaskmarketStore {
    let settings: AppSettings; let supervisor: Supervisor; private let ffi = TaskmarketFFIExecutor()
    var snap: TMSnapshot?; var walletBalance: TMWalletBalance?; var legalStatus: TMLegalStatus?; var combinedLegalDoc: TMCombinedLegalDocument?; var loadingLegalDoc = false; var actionQueue: [TMActionQueueItem] = []; var notice: String?; var errorText: String?; var activeSheet: TaskmarketSheet?; var selectedSubTab: TaskmarketSubTab = .earn
    private static let tourCompletedKey = "sh.regents.cloak.taskmarket.tourCompleted.v1"
    var hasCompletedTour: Bool { get { UserDefaults.standard.bool(forKey: Self.tourCompletedKey) } set { UserDefaults.standard.set(newValue, forKey: Self.tourCompletedKey) } }
    private var inFlightCount = 0; private var lastSyncedGrantCategories: String?; private var lastSyncedFeeCapUSD: String?; private var lastSyncedDisclosureRule: String?
    var isBusy: Bool { inFlightCount > 0 }
    var torPortText = ""; var showImportWallet = false; var showSwitchWallet = false; var importKeyHex = ""; var cliPathText = ""; var cliWalletDirText = ""; var disclosureRuleText = ""; var existingCloakBaseWallets: [ExistingCloakBaseWallet] = []
    var advisoryReview: CloakFFI.AdvisoryDisclosureReviewDTO?; var advisoryReviewOpID: String?; var advisoryReviewLoading = false
    var allDetectedTools: [DetectedCodingTool] = []; var mcpTools: [DetectedCodingTool] = []; var wiredMcpToolIDs: Set<String> = []; var wiringMcpToolID: String?
    // Grants & withdrawal pin inputs
    var feeCapUSD = "0.50"; var grantCategoriesText = "data-cleaning, json-extraction, csv-normalization, text-summary"; var grantExpiryPreset: TaskmarketGrantExpiryPreset = .h24; var grantExpiryHours = "24"; var pinAddressText = ""; var pinVerifyNote: String?; var withdrawAmountUSD = "1.00"; var legalHumanConfirmed = false; var recoverySavedAcknowledged = false
    // Browse & recommendations
    var browseModeFilter = "" { didSet { cancelBrief() } }
    var browseSearchQuery = "" { didSet { cancelBrief() } }
    private(set) var browseResult: TMBrowseResult?
    private(set) var highlightedTasks: [TMTaskListing] = []
    private(set) var highlightedError: String?
    // A page link opens a brief. Only submitted text belongs to the live list.
    private var submittedQuery = ""
    private var browseRequest: UUID?
    private var highlightRequest: UUID?
    private var detailRequest: UUID?
    private var workRequest: UUID?
    var loadingBrowse: Bool { browseRequest != nil }
    var loadingHighlighted: Bool { highlightRequest != nil }
    var loadingDetail: Bool { detailRequest != nil }
    var browseError: String?
    var detailError: String?
    // Post task draft + Wave 2 Clean-Room & Private Holdout state
    var postDescription = ""; var postRewardUSD = "1.00"; var postFeeUSD = "0.05"; var postDurationHours = "24"; var postTags = "data-cleaning, json-extraction"; var postChain: TaskmarketNetwork = .base; var postMode = "claim"; var postTermsPreset: TaskmarketTermsPreset = .standard
    var cleanRoomAliasText = ""; var cleanRoomStripComments = true; var cleanRoomOriginalBackup: String?; var cleanRoomResult: TMCleanRoomAbstractResult?
    var holdoutItems: [TMHoldoutDraftItem] = []; var holdoutThresholdPct = "100"; var newHoldoutKind = "jsonPointerEquals"; var newHoldoutLabel = ""; var newHoldoutTarget = "/metrics/score"; var newHoldoutExpected = ""; var newHoldoutMax = ""; var newHoldoutGlob = ""
    // Review submissions draft + Quarantined Holdout / Clean-Room De-Abstraction
    var reviewTaskID = "" { didSet { resetReview() } }
    private(set) var reviewList: TMSubmissionsRes?
    var selectedSubmission: TMSubmissionSummary? {
        didSet {
            if oldValue?.id != selectedSubmission?.id { reviewFeedback = "" }
            reviewedManifest = nil; quarantinedReport = nil
            clearPreview()
        }
    }
    var reviewedManifest: TMSubmissionManifest?
    var quarantinedReport: TMQuarantinedReport?
    var deabstractProjectRoot = "" {
        didSet { if oldValue != deabstractProjectRoot { clearPreview() } }
    }
    var deabstractResult: TMCleanRoomDeabstractResult?
    var reintegrationOutcome: TMStagedApplyOutcome?
    var reviewEscrowUSD = "1.00"; var reviewFeeUSD = "0.05"; var reviewFeedback = ""
    // A task, submission or folder can change back to its old value during a read.
    private var reviewVersion = UUID()
    // Manual operation & artifact staging draft
    var manualAction: TaskmarketManualAction = .claimTask; var actionTaskID = ""; var actionWorker = ""; var actionNote = ""; var actionArtifactID = ""; var actionEscrowUSD = "0.00"; var actionFeeUSD = "0.05"; var stageTaskID = ""; var stageCheckKind = "nonEmptyText"; var stageRole: TaskmarketArtifactRole = .final; var stageScrubMetadata = true
    // Playbook outcome draft + Wave 3 LoRA Flywheel & Anti-Basin Dead-End state
    var outcomeTaskID = ""; var outcomeCategory = "json-extraction"; var outcomeTags = ""; var outcomeModelID = "inkling-mini-ora-2.6bpw"; var outcomeAdapterID = ""; var outcomeAccepted = true; var outcomeRating = "90"; var outcomeNetUSD = "1.00"; var outcomeBonusUSD = "0.00"; var outcomeCloudUSD = "0.00"; var outcomeFeesUSD = "0.02"; var outcomeSecs = "60"; var outcomeNotes = ""
    var loraPrepReport: TMLoraFlywheelPrep?; var promoteCategory = ""; var promoteBaseModel = ""; var promoteAdapterID = ""; var promoteBasePass = "70"; var promoteAdapterPass = "88"; var promoteBaseTps = "25"; var promoteAdapterTps = "24"; var lastPromotionSummary: String?
    var deadEndScope = ""; var deadEndTitle = ""; var deadEndApproach = ""; var deadEndSymptom = ""; var deadEndRule = ""; var deadEndTags = ""
    init(settings: AppSettings, supervisor: Supervisor) { self.settings = settings; self.supervisor = supervisor; if let cur = settings.answerModel, !cur.isEmpty { self.outcomeModelID = cur } }
    // Derived state
    var dataDir: String { Launch.layout.support.path }; var hostRamGiB: UInt64 { max(1, UInt64(ProcessInfo.processInfo.physicalMemory / (1024 * 1024 * 1024))) }; var installedModelIDs: [String] { (AppDelegate.current?.downloads ?? []).filter { $0.state == .installed }.map(\.model.name) }; var interruptedOps: [TMOp] { (snap?.operations ?? []).filter { TaskmarketHelpers.isRecoverable($0.phase) } }; var pendingApprovals: [TMOp] { (snap?.operations ?? []).filter { $0.phase == "prepared" } }
    var vaultWalletSealed: Bool { snap?.walletStatus?.keyStoredInVault == true }; var walletAddr: String? { snap?.walletStatus?.walletAddress ?? snap?.config.wallet.walletAddress }; var activeChainID: UInt64 { snap?.config.chainId ?? TaskmarketNetwork.base.rawValue }; var activePin: TMPin? { snap?.config.withdrawalPins[String(activeChainID)] }
    var isBaseSepoliaTesting: Bool { activeChainID == TaskmarketNetwork.baseSepolia.rawValue || activeChainID == TaskmarketNetwork.tempoModerato.rawValue }
    var legalAccepted: Bool { legalStatus != nil ? (legalStatus?.accepted == true) : (snap?.hasLegalReceipt == true) }
    var legalIsDraftNotRequired: Bool { legalStatus?.isDraftNotRequired == true }
    var legalNeedsAction: Bool { isLegalAcceptanceError || (legalStatus.map { !$0.accepted && $0.isEnforcementEnabled && $0.isAcceptanceAvailable } ?? false) }
    var isLegalAcceptanceError: Bool { (snap?.operations ?? []).first?.errorClass == "legalAcceptanceRequired" || (errorText?.localizedCaseInsensitiveContains("legal_acceptance_required") ?? false) }
    var legalUpdateNotice: String? {
        if legalStatus?.enforcementActivated == true || combinedLegalDoc?.enforcementActivatedSinceCache == true { return "Taskmarket activated legal signing for \(legalStatus?.currentBundleVersion ?? combinedLegalDoc?.bundleVersion ?? "latest"). Review & sign terms." }
        if legalStatus?.versionChanged == true || combinedLegalDoc?.versionChangedSinceCache == true { return "Taskmarket published updated legal terms (\(legalStatus?.currentBundleVersion ?? combinedLegalDoc?.bundleVersion ?? "new"))." }
        return nil
    }
    var activeCommitments: [TMOp] {
        let ops = snap?.operations ?? []
        let closed = Set(ops.compactMap { op -> String? in
            guard let tid = op.taskId, !tid.isEmpty, op.phase == "completed", ["submitWork", "cancelTask", "settleTask"].contains(op.kind) else { return nil }
            return "\(op.chainId):\(tid)"
        })
        var seen = Set<String>()
        return ops.filter { op in
            guard let tid = op.taskId, !tid.isEmpty, op.chainId == activeChainID, !["prepared", "cancelled", "failed"].contains(op.phase) else { return false }
            let key = "\(op.chainId):\(tid)"
            guard !closed.contains(key) else { return false }
            guard op.kind == "claimTask" || (op.kind == "submitWork" && op.phase != "completed") else { return false }
            return seen.insert(key).inserted
        }
    }
    var hasCorruptSpendLedger: Bool { snap?.lastSpendPersistenceError != nil || snap?.spendSnapshot?.corruption != nil }
    var agentMcpEndpoint: String { "http://127.0.0.1:\(settings.doorPort)/v1/context/mcp" }
    var agentMcpConfigJSON: String { "{\n  \"mcpServers\": {\n    \"cloak-taskmarket\": {\n      \"type\": \"http\",\n      \"url\": \"\(agentMcpEndpoint)\",\n      \"headers\": { \"Authorization\": \"Bearer <YOUR_CLOAK_APP_KEY>\" }\n    }\n  }\n}" }
    var agentCliQuickstart: String { "cloak taskmarket status\ncloak taskmarket browse\ncloak taskmarket workspace --task-id <TASK_ID>\ncloak taskmarket stage --task-id <TASK_ID> --file ./out.csv\ncloak taskmarket propose --kind submitWork --task-id <TASK_ID> --artifact-id <ARTIFACT_ID>" }
    func syncProfileAndLoad(refresh: Bool = false) async {
        let dir = dataDir, profile = settings.securityProfile.rawValue, port = UInt16(torPortText.trimmingCharacters(in: .whitespaces)), torUnix = supervisor.torSocket
        await runFFI { struct P: Encodable { let dataDir, securityProfile: String; let torSocksPort: UInt16?; let torSocksUnixPath: String? }; return try CloakFFI.invoke("taskmarket.update_config", params: P(dataDir: dir, securityProfile: profile, torSocksPort: port, torSocksUnixPath: torUnix)) as TMSnapshot } onSuccess: { s in
            applySnapshot(s); await discoverExistingCloakBaseWallets(); await refreshMcpHarnesses()
            if s.networkGate.allowed {
                if walletAddr != nil { await refreshWalletBalance() }
                await loadLegalStatusQuietly()
                await refreshEarn(on: s.config.chainId, browse: s.config.enabled && (refresh || browseResult == nil))
            }
            maybePresentFirstTimeTour()
        }
    }
    func refreshMcpHarnesses() async {
        let mcpURL = agentMcpEndpoint
        let (allTools, tools, wired) = await Task.detached(priority: .utility) {
            let detected = LocalToolDetector.detectInstalled()
            let found = detected.filter { AgentAutoWirer.supportsNativeContextMCP(toolID: $0.id) }
            let set = Set(found.filter { AgentAutoWirer.isContextMCPWired(toolID: $0.id, contextMCPURL: mcpURL) }.map(\.id))
            return (detected, found, set)
        }.value
        allDetectedTools = allTools; mcpTools = tools; wiredMcpToolIDs = wired
    }
    func connectAgentHarnessMCP(_ tool: DetectedCodingTool) async {
        guard wiringMcpToolID == nil else { return }
        wiringMcpToolID = tool.id; errorText = nil; defer { wiringMcpToolID = nil }
        let mcpURL = agentMcpEndpoint
        var apiKey = await Task.detached(priority: .userInitiated) { AgentAutoWirer.wiredAPIKey(toolID: tool.id) }.value
        if apiKey == nil || apiKey?.isEmpty == true {
            guard let door = AppDelegate.current?.door, let minted = await door.add("\(tool.name) · Taskmarket MCP") else { errorText = "Could not issue a Cloak Incognito app key for \(tool.name)."; return }
            apiKey = minted
        }
        guard let key = apiKey else { return }
        do {
            let out = try await Task.detached(priority: .userInitiated) { try AgentAutoWirer.wireContextMCP(toolID: tool.id, toolName: tool.name, contextMCPURL: mcpURL, apiKey: key) }.value
            wiredMcpToolIDs.insert(tool.id); notice = "Connected \(tool.name) to Taskmarket MCP (\(out.configPath))."
        } catch { errorText = "Couldn't wire \(tool.name): \(error.localizedDescription)" }
    }
    func copyLiveMcpConfigWithRealKey() async {
        guard let door = AppDelegate.current?.door else { copyToPasteboard(agentMcpConfigJSON, label: "Copied MCP config template."); return }
        guard let minted = await door.add("Taskmarket MCP") else { errorText = door.problem ?? "Could not mint Cloak Incognito MCP key."; return }
        let liveJSON = "{\n  \"mcpServers\": {\n    \"cloak-taskmarket\": {\n      \"type\": \"http\",\n      \"url\": \"\(agentMcpEndpoint)\",\n      \"headers\": { \"Authorization\": \"Bearer \(minted)\" }\n    }\n  }\n}"
        ConcealedClipboard.copy(liveJSON, clearAfter: 60)
        notice = "Minted real Cloak Incognito key & copied ready-to-paste MCP JSON (auto-clears in 60s)."
    }
    func stageForCommittedTask(_ taskID: String) async {
        stageTaskID = taskID
        let safeID = String(taskID.map { ($0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-" || $0 == "_")) ? $0 : "_" }.prefix(64))
        let wsURL = URL(fileURLWithPath: dataDir).appendingPathComponent("taskmarket/workspaces/\(safeID)", isDirectory: true)
        if let checksData = try? Data(contentsOf: wsURL.appendingPathComponent("CHECKS.json")),
           let root = try? JSONSerialization.jsonObject(with: checksData) as? [String: Any],
           let list = root["checks"] as? [[String: Any]], let firstKind = list.first?["kind"] as? String,
           ["nonEmptyText", "jsonValid", "csvNormalized", "fileSizeBounds"].contains(firstKind) { stageCheckKind = firstKind }
        await pickAndStageArtifact(initialDirectory: FileManager.default.fileExists(atPath: wsURL.path) ? wsURL : nil)
    }
    func setBaseSepoliaTesting(_ enabled: Bool) async { await switchNetwork(to: enabled ? .baseSepolia : .base) }
    func switchNetwork(to network: TaskmarketNetwork) async {
        walletBalance = nil
        invalidateEarnReads()
        guard await patchConfig(chainId: network.rawValue) else { return }
        postChain = network
        guard snap?.networkGate.allowed == true else { return }
        if walletAddr != nil { await refreshWalletBalance() }
        await loadLegalStatusQuietly()
        await refreshEarn(on: network.rawValue, browse: true)
    }
    func discoverExistingCloakBaseWallets() async {
        var found: [ExistingCloakBaseWallet] = []; var seen = Set<String>()
        let sources: [(String, ExistingCloakBaseWallet.Kind, @Sendable () async -> String?)] = [
            ("Venice Base Wallet", .venice, { try? await VeniceWalletKeychain.address() }),
            ("Surplus Base Wallet", .surplus, { try? await SurplusWalletKeychain.address() }),
            ("OpenGradient Base Wallet", .openGradient, { try? await OpenGradientWalletKeychain.address() }),
        ]
        for (label, kind, fetch) in sources { if let addr = await fetch(), !addr.isEmpty, seen.insert(addr.lowercased()).inserted { found.append(ExistingCloakBaseWallet(id: "\(kind.rawValue)-\(addr.lowercased())", label: label, address: addr, kind: kind)) } }
        existingCloakBaseWallets = found
    }
    func reuseExistingCloakBaseWallet(_ candidate: ExistingCloakBaseWallet) async {
        let dir = dataDir
        await runFFI {
            let keyData: Data = switch candidate.kind { case .venice: try VeniceWalletKeychain.key(); case .surplus: try SurplusWalletKeychain.key(); case .openGradient: try OpenGradientWalletKeychain.key() }
            struct P: Encodable { let dataDir, privateKeyHex: String }
            let st: TMWalletStatus = try CloakFFI.invoke("taskmarket.import_wallet", params: P(dataDir: dir, privateKeyHex: "0x" + keyData.map { String(format: "%02x", $0) }.joined()))
            return (st, try CloakFFI.invoke("taskmarket.snapshot", params: TMDirReq(dataDir: dir)) as TMSnapshot)
        } onSuccess: { st, s in
            applySnapshot(s); showImportWallet = false; showSwitchWallet = false; notice = "Sealed \(candidate.label) (\(st.walletAddress ?? candidate.address)) for Taskmarket."
            if s.networkGate.allowed { await refreshWalletBalance() }
        }
    }
    @discardableResult func patchConfig(enabled: Bool? = nil, paused: Bool? = nil, workerPaused: Bool? = nil, agentRequesterEnabled: Bool? = nil, maxAgentProposedEscrowMicroUsd: UInt64? = nil, workerMarginCapBps: UInt16? = nil, disclosureReviewRule: String?? = nil, defaultAgentHarness: String?? = nil, adapter: String? = nil, chainId: UInt64? = nil, requireTor: Bool? = nil, torSocksPort: UInt16?? = nil, torSocksUnixPath: String?? = nil, requireBiometricOnFinancialOps: Bool? = nil, walletAddress: String? = nil, bundledCliPath: String? = nil, bundledCliWalletDir: String? = nil) async -> Bool {
        let dir = dataDir; var ok = false
        await runFFI {
            struct P: Encodable { let dataDir: String; let enabled, paused, workerPaused, agentRequesterEnabled, requireTor, requireBiometricOnFinancialOps: Bool?; let maxAgentProposedEscrowMicroUsd: UInt64?; let workerMarginCapBps: UInt16?; let disclosureReviewRule, defaultAgentHarness: String??; let adapter, walletAddress, bundledCliPath, bundledCliWalletDir: String?; let chainId: UInt64?; let torSocksPort: UInt16??; let torSocksUnixPath: String?? }
            return try CloakFFI.invoke("taskmarket.update_config", params: P(dataDir: dir, enabled: enabled, paused: paused, workerPaused: workerPaused, agentRequesterEnabled: agentRequesterEnabled, requireTor: requireTor, requireBiometricOnFinancialOps: requireBiometricOnFinancialOps, maxAgentProposedEscrowMicroUsd: maxAgentProposedEscrowMicroUsd, workerMarginCapBps: workerMarginCapBps, disclosureReviewRule: disclosureReviewRule, defaultAgentHarness: defaultAgentHarness, adapter: adapter, walletAddress: walletAddress, bundledCliPath: bundledCliPath, bundledCliWalletDir: bundledCliWalletDir, chainId: chainId, torSocksPort: torSocksPort, torSocksUnixPath: torSocksUnixPath)) as TMSnapshot
        } onSuccess: { applySnapshot($0); notice = "Saved Taskmarket configuration."; ok = true }
        return ok
    }
    private func applySnapshot(_ s: TMSnapshot) {
        let prevChain = snap?.config.chainId, prevProfile = snap?.config.securityProfile, wasAllowed = snap?.networkGate.allowed
        snap = s
        if let p = s.config.torSocksPort { torPortText = String(p) }
        cliPathText = s.config.bundledCliPath ?? ""; cliWalletDirText = s.config.bundledCliWalletDir ?? ""
        let incomingRule = s.config.disclosureReviewRule ?? ""
        if lastSyncedDisclosureRule == nil || disclosureRuleText == lastSyncedDisclosureRule { disclosureRuleText = incomingRule }
        lastSyncedDisclosureRule = incomingRule
        let incomingFee = String(format: "%.2f", Double(s.config.grant.rollingFeeAllowanceMicroUsd) / 1_000_000)
        if lastSyncedFeeCapUSD == nil || feeCapUSD == lastSyncedFeeCapUSD { feeCapUSD = incomingFee }
        lastSyncedFeeCapUSD = incomingFee
        let incomingCats = s.config.grant.allowedCategories.sorted().joined(separator: ", ")
        if lastSyncedGrantCategories == nil || grantCategoriesText == lastSyncedGrantCategories { grantCategoriesText = incomingCats }
        lastSyncedGrantCategories = incomingCats
        // Hydrate grant expiry preset/hours from persisted expiresAt so saving feeCap never silently resets expiry.
        if let expISO = s.config.grant.expiresAt, let expDate = ISO8601DateFormatter().date(from: expISO) {
            let remHrs = max(1, Int((expDate.timeIntervalSinceNow / 3600).rounded()))
            if abs(remHrs - 24) <= 1 { grantExpiryPreset = .h24; grantExpiryHours = "24" }
            else if abs(remHrs - 168) <= 2 { grantExpiryPreset = .d7; grantExpiryHours = "168" }
            else if abs(remHrs - 720) <= 6 { grantExpiryPreset = .d30; grantExpiryHours = "720" }
            else { grantExpiryPreset = .custom; grantExpiryHours = String(remHrs) }
        } else {
            grantExpiryPreset = .never; grantExpiryHours = "24"
        }
        let contextChanged = prevChain != s.config.chainId || prevProfile != s.config.securityProfile
        if contextChanged || wasAllowed != s.networkGate.allowed {
            invalidateEarnReads()
            resetReview()
            browseResult = nil; browseError = nil
            highlightedTasks = []; highlightedError = nil; actionQueue = []
            if !s.networkGate.allowed, case .inspector = activeSheet { activeSheet = nil }
        }
        if contextChanged {
            pinAddressText = s.config.withdrawalPins[String(s.config.chainId)]?.pinnedAddress ?? ""; pinVerifyNote = nil
        }
    }
    // MARK: - Wallet, Legal & Withdrawal Pin
    func refreshWalletBalance() async {
        guard let addr = walletAddr, !addr.isEmpty else { return }
        let dir = dataDir, cid = activeChainID
        await runFFI {
            struct P: Encodable { let dataDir: String; let chainId: UInt64; let walletAddress: String }
            return try CloakFFI.invoke("taskmarket.wallet_balance", params: P(dataDir: dir, chainId: cid, walletAddress: addr)) as TMWalletBalance
        } onSuccess: { walletBalance = $0 }
    }
    func createDedicatedWallet() async {
        let dir = dataDir
        await runFFI { let st: TMWalletStatus = try CloakFFI.invoke("taskmarket.create_wallet", params: TMDirReq(dataDir: dir)); let s: TMSnapshot = try CloakFFI.invoke("taskmarket.snapshot", params: TMDirReq(dataDir: dir)); return (st, s) } onSuccess: { st, s in
            applySnapshot(s)
            notice = "Vault-sealed wallet ready: \(st.walletAddress ?? "") (\(st.secretBacking))."
            if s.networkGate.allowed { await refreshWalletBalance() }
        }
    }
    func importDedicatedWallet() async {
        let key = importKeyHex.trimmingCharacters(in: .whitespacesAndNewlines)
        importKeyHex = ""
        guard !key.isEmpty else { return }
        let dir = dataDir
        await runFFI {
            struct P: Encodable { let dataDir, privateKeyHex: String }
            let st: TMWalletStatus = try CloakFFI.invoke("taskmarket.import_wallet", params: P(dataDir: dir, privateKeyHex: key)); let s: TMSnapshot = try CloakFFI.invoke("taskmarket.snapshot", params: TMDirReq(dataDir: dir)); return (st, s)
        } onSuccess: { st, s in
            applySnapshot(s)
            showImportWallet = false; showSwitchWallet = false; notice = "Sealed imported Base wallet \(st.walletAddress ?? "") in vault (\(st.secretBacking))."
            if s.networkGate.allowed { await refreshWalletBalance() }
        }
    }
    func openTour() { activeSheet = .tour; Task { await loadCombinedLegalDocument() } }
    func openSendToPrivate() { activeSheet = .sendToPrivate }
    func markTourCompleted() { hasCompletedTour = true }
    func maybePresentFirstTimeTour() { guard !hasCompletedTour, !vaultWalletSealed, activeSheet == nil else { return }; activeSheet = .tour; Task { await loadCombinedLegalDocument() } }
    func openLegalConsent() { legalHumanConfirmed = false; activeSheet = .legalConsent; Task { await loadLegalStatus(); await loadCombinedLegalDocument() } }
    func loadLegalStatus() async { let dir = dataDir; await runFFI { try CloakFFI.invoke("taskmarket.legal_status", params: TMDirReq(dataDir: dir)) as TMLegalStatus } onSuccess: { legalStatus = $0 } }
    func loadLegalStatusQuietly() async { let dir = dataDir; if let st: TMLegalStatus = try? await ffi.run({ try CloakFFI.invoke("taskmarket.legal_status", params: TMDirReq(dataDir: dir)) }) { legalStatus = st } }
    func loadCombinedLegalDocument() async {
        guard !loadingLegalDoc else { return }; loadingLegalDoc = true; defer { loadingLegalDoc = false }
        let dir = dataDir; if let doc: TMCombinedLegalDocument = try? await ffi.run({ try CloakFFI.invoke("taskmarket.legal_documents", params: TMDirReq(dataDir: dir)) }) { combinedLegalDoc = doc }
    }
    func acceptLegalBundle() async {
        if legalStatus?.isAcceptanceAvailable == false && legalStatus?.isEnforcementEnabled == false { activeSheet = nil; notice = "Taskmarket's legal bundle is still in draft and not yet required."; return }
        guard legalHumanConfirmed else { return }
        let dir = dataDir
        await runFFI { struct P: Encodable { let dataDir: String; let confirmedByHuman: Bool }; return (try CloakFFI.invoke("taskmarket.legal_accept", params: P(dataDir: dir, confirmedByHuman: true)) as TMLegalStatus, try CloakFFI.invoke("taskmarket.snapshot", params: TMDirReq(dataDir: dir)) as TMSnapshot) } onSuccess: { st, s in
            legalStatus = st; applySnapshot(s); activeSheet = nil; notice = st.accepted ? "Accepted Taskmarket legal terms & sealed receipt." : "Taskmarket's legal bundle is currently in draft and does not require signing yet."
        }
    }
    func pinWithdrawal(chainID: UInt64) async {
        let dir = dataDir, addr = pinAddressText.trimmingCharacters(in: .whitespaces)
        await runFFI { struct P: Encodable { let dataDir, address: String; let chainId: UInt64 }; let _: TMPin = try CloakFFI.invoke("taskmarket.pin_withdrawal", params: P(dataDir: dir, address: addr, chainId: chainID)); return try CloakFFI.invoke("taskmarket.snapshot", params: TMDirReq(dataDir: dir)) as TMSnapshot } onSuccess: { applySnapshot($0); notice = "Pinned withdrawal address locally for chain \(chainID)." }
    }
    func verifyWithdrawalAgainstServer(chainID: UInt64) async {
        let dir = dataDir
        await runFFI { struct P: Encodable { let dataDir: String; let chainId: UInt64 }; return try CloakFFI.invoke("taskmarket.verify_withdrawal", params: P(dataDir: dir, chainId: chainID)) as TMVerifyRes } onSuccess: { pinVerifyNote = $0.verified ? "Verified against live server & local pin: \($0.pinnedAddress ?? "")" : "Server pin mismatch: \($0.reason ?? "unverified")" }
    }
    func resetCorruptSpendLedger() async { let dir = dataDir; await runFFI { try CloakFFI.invoke("taskmarket.reset_corrupt_spend_ledger", params: TMDirReq(dataDir: dir)) as TMSnapshot } onSuccess: { applySnapshot($0); notice = "Reset corrupt spend ledger quarantine." } }
    func saveGrant() async {
        let expiresISO: String?
        switch grantExpiryPreset {
        case .never: expiresISO = nil
        case .h24: expiresISO = ISO8601DateFormatter().string(from: Date.now.addingTimeInterval(24 * 3600))
        case .d7: expiresISO = ISO8601DateFormatter().string(from: Date.now.addingTimeInterval(168 * 3600))
        case .d30: expiresISO = ISO8601DateFormatter().string(from: Date.now.addingTimeInterval(720 * 3600))
        case .custom: guard let secs = TaskmarketHelpers.parseDurationSeconds(grantExpiryHours) else { errorText = "Enter valid custom grant expiry hours (e.g. 24)."; return }; expiresISO = ISO8601DateFormatter().string(from: Date.now.addingTimeInterval(Double(secs)))
        }
        let cats = grantCategoriesText.split(separator: ",").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
        lastSyncedGrantCategories = nil; lastSyncedFeeCapUSD = nil
        await updateGrant(allowedCategories: cats.isEmpty ? nil : cats, feeMicro: TaskmarketHelpers.parseMicro(feeCapUSD), expiresAt: expiresISO, clearExpiry: grantExpiryPreset == .never)
    }
    func updateGrant(allowedCategories: [String]? = nil, feeMicro: UInt64? = nil, expiresAt: String? = nil, clearExpiry: Bool = false, maxCommitments: Int? = nil) async {
        let dir = dataDir, expiryParam: String?? = clearExpiry ? .some(nil) : (expiresAt != nil ? .some(expiresAt) : nil)
        await runFFI { struct P: Encodable { let dataDir: String; let allowedCategories: [String]?; let rollingFeeAllowanceMicroUsd: UInt64?; let expiresAt: String??; let maxActiveCommitments: Int? }; return try CloakFFI.invoke("taskmarket.update_grant", params: P(dataDir: dir, allowedCategories: allowedCategories, rollingFeeAllowanceMicroUsd: feeMicro, expiresAt: expiryParam, maxActiveCommitments: maxCommitments)) as TMSnapshot } onSuccess: { applySnapshot($0); notice = "Updated Taskmarket device grant." }
    }
    // MARK: - Browse, Inspect, Submissions, Post & Stage
    private func refreshEarn(on chainID: UInt64, browse: Bool) async {
        var current: Bool { !Task.isCancelled && activeChainID == chainID && snap?.networkGate.allowed == true }
        if current && browse && !loadingBrowse { await browsePublicTasks() }
        if current && !loadingHighlighted { await loadHighlightedTasks() }
    }
    func cancelBrief() {
        detailRequest = nil; detailError = nil
    }
    // The synchronous bridge may finish after the view or its network has changed.
    func invalidateEarnReads() {
        browseRequest = nil; highlightRequest = nil; workRequest = nil; cancelBrief()
    }
    nonisolated private static func recommendation(for json: String, in dir: String, ram: UInt64, installed: [String]) -> TMModelRec? {
        struct Request: Encodable { let dataDir: String; let rawTask: CloakFFIRawValue; let hostRamGib: UInt64; let installedModels: [String] }
        let request = Request(dataDir: dir, rawTask: CloakFFIRawValue(json), hostRamGib: ram, installedModels: installed)
        return try? CloakFFI.invoke("taskmarket.recommend_model", params: request)
    }
    func browsePublicTasks() async {
        let request = UUID()
        browseRequest = request
        defer { if browseRequest == request { browseRequest = nil } }
        browseResult = nil; browseError = nil
        let dir = dataDir, cid = activeChainID, mode = browseModeFilter, query = submittedQuery, ram = hostRamGiB, installed = installedModelIDs
        let modePart = mode.isEmpty ? "" : ",\"mode\":\(TaskmarketHelpers.jsonString(mode))"
        let queryPart = query.isEmpty ? "" : ",\"q\":\(TaskmarketHelpers.jsonString(query))"
        let raw = "{\"dataDir\":\(TaskmarketHelpers.jsonString(dir)),\"filter\":{\"chainId\":\(cid),\"status\":\"open\"\(modePart)\(queryPart),\"limit\":50}}"
        do {
            let result = try await ffi.run {
                let data = try CloakFFI.invokeRawJSONData("taskmarket.browse_tasks", rawParamsJSON: raw)
                let tasks = try TMTaskListing.decode(data)
                var recs: [String: TMModelRec] = [:]
                for task in tasks.prefix(12) {
                    if Task.isCancelled { break }
                    let json = task.rawJSON ?? (try? String(decoding: JSONEncoder().encode(task.summary), as: UTF8.self)) ?? "{}"
                    if let rec = Self.recommendation(for: json, in: dir, ram: ram, installed: installed) { recs[task.id] = rec }
                }
                return TMBrowseResult(mode: mode, query: query, tasks: tasks, recommendations: recs)
            }
            if browseRequest == request && !Task.isCancelled && mode == browseModeFilter { browseResult = result }
        } catch {
            if browseRequest == request && !Task.isCancelled { browseError = error.localizedDescription }
        }
    }
    /// Opens a pasted Taskmarket task link directly; any other text searches open tasks on the active network.
    func searchTasks() async {
        let query = browseSearchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        if query.contains("/tasks/") {
            await inspectTaskLink(query)
        } else {
            cancelBrief()
            submittedQuery = query
            await browsePublicTasks()
        }
    }
    func loadHighlightedTasks() async {
        let request = UUID()
        highlightRequest = request
        highlightedTasks = []; highlightedError = nil
        defer { if highlightRequest == request { highlightRequest = nil } }
        let req = "{\"dataDir\":\(TaskmarketHelpers.jsonString(dataDir))}"
        do {
            let tasks = try await ffi.run {
                let data = try CloakFFI.invokeRawJSONData("taskmarket.highlighted_tasks", rawParamsJSON: req)
                return try TMTaskListing.decode(data)
            }
            if highlightRequest == request && !Task.isCancelled { highlightedTasks = tasks }
        } catch {
            if highlightRequest == request && !Task.isCancelled { highlightedError = error.localizedDescription }
        }
    }
    func inspectTask(_ taskID: String) async { await inspect(taskID, isLink: false) }
    /// Reads a task from its Taskmarket page link, through the API serving that page (it may be on another network).
    func inspectTaskLink(_ link: String) async { await inspect(link, isLink: true) }
    private func inspect(_ value: String, isLink: Bool) async {
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        let expectedID = isLink ? URLComponents(string: trimmed)?.path.split(separator: "/").last.map(String.init) : trimmed
        let dir = dataDir, ram = hostRamGiB, installed = installedModelIDs
        let brief = await readBrief(trimmed, isLink: isLink) { data -> TMInspectState in
            let detail = try JSONDecoder().decode(TMRichTaskDetail.self, from: data)
            let matchesID = expectedID.map { detail.id == $0 || detail.summary.referenceCode == $0 } ?? false
            if detail.id == "unknown" || !matchesID || detail.description.isEmpty {
                throw CloakFFIError(code: "missing_brief", message: "Couldn’t confirm the task brief. Check the full link or refresh the list.")
            }
            let pretty = (try? JSONSerialization.jsonObject(with: data)).flatMap { try? JSONSerialization.data(withJSONObject: $0, options: [.prettyPrinted, .sortedKeys]) }.flatMap { String(data: $0, encoding: .utf8) } ?? String(decoding: data, as: UTF8.self)
            let rec = Self.recommendation(for: pretty, in: dir, ram: ram, installed: installed)
            return TMInspectState(detail: detail, rawJSON: pretty, recommendation: rec)
        }
        guard let brief else { return }
        if isLink, brief.detail.summary.chainId == activeChainID, browseSearchQuery.trimmingCharacters(in: .whitespacesAndNewlines) == trimmed {
            browseSearchQuery = submittedQuery
        }
        activeSheet = .inspector(brief)
    }
    private func readBrief<T: Sendable>(_ value: String, isLink: Bool = false, decode: @escaping @Sendable (Data) throws -> T) async -> T? {
        let request = UUID()
        detailRequest = request; detailError = nil
        defer { if detailRequest == request { detailRequest = nil } }
        let op = isLink ? "taskmarket.get_task_link" : "taskmarket.get_task"
        let key = isLink ? "link" : "taskId"
        let req = "{\"dataDir\":\(TaskmarketHelpers.jsonString(dataDir)),\"\(key)\":\(TaskmarketHelpers.jsonString(value))}"
        do {
            let result = try await ffi.run { try decode(CloakFFI.invokeRawJSONData(op, rawParamsJSON: req)) }
            if detailRequest == request && !Task.isCancelled && activeSheet == nil { return result }
        } catch {
            if detailRequest == request && !Task.isCancelled { detailError = error.localizedDescription }
        }
        return nil
    }
    var preferredHarnessTool: DetectedCodingTool? {
        guard let want = snap?.config.defaultAgentHarness?.trimmingCharacters(in: .whitespacesAndNewlines), !want.isEmpty else { return nil }
        return allDetectedTools.first(where: { $0.id == want })
    }
    func workInPreferredHarness(taskID: String, rawJSON: String?) async {
        await startWork(taskID: taskID, rawJSON: rawJSON, tool: preferredHarnessTool)
    }
    private func registerMarginBudgetIfKnown(taskID: String, harnessID: String?) {
        guard let reward = browseResult?.tasks.first(where: { $0.id == taskID })?.summary.netRewardMicroUsd, reward > 0 else { return }
        let dir = dataDir, capBps = snap?.config.workerMarginCapBps ?? 5000
        Task.detached(priority: .utility) { try? CloakFFI.registerTaskMarginBudget(dataDir: dir, taskID: taskID, rewardMicroUSD: reward, marginCapBps: capBps, harnessID: harnessID) }
    }
    private enum PreparedWork: Sendable {
        case chat(Conversation)
        case harness(DetectedCodingTool, HarnessLaunchPlanDTO)
    }

    func startWork(taskID: String, rawJSON: String?, tool: DetectedCodingTool?) async {
        notice = nil
        if tool == nil, AppDelegate.current?.conversations.isOpen != true {
            errorText = "Open Chat to draft this task locally, then try again."
            return
        }
        guard let chainID = snap?.config.chainId else {
            errorText = "Couldn’t confirm the active Taskmarket network. Refresh Taskmarket and try again."
            return
        }
        let json: String
        if let rawJSON {
            cancelBrief()
            json = rawJSON
        } else {
            guard let brief = await readBrief(taskID, decode: { String(decoding: $0, as: UTF8.self) }) else { return }
            json = brief
        }
        let dir = dataDir, port = settings.doorPort
        let request = UUID()
        workRequest = request
        defer { if workRequest == request { workRequest = nil } }
        let highlighted = highlightedTasks.first { $0.id == taskID && $0.rawJSON == json }?.summary.briefSafety
        await runFFI { () -> (TMIsolatedWorkspace, PreparedWork) in
            let jsonData = Data(json.utf8)
            let root = try JSONSerialization.jsonObject(with: jsonData) as? [String: Any]
            let task = root?["task"] as? [String: Any] ?? root
            let id = (task?["id"] ?? task?["taskId"] ?? task?["task_id"]) as? String
            let refCode = (task?["referenceCode"] ?? task?["reference_code"]) as? String
            let description = (task?["description"] ?? task?["prompt"] ?? task?["brief"]) as? String
            let network = task?["chainId"] ?? task?["chain_id"]
            let taskChain = network as? UInt64 ?? (network as? String).flatMap(UInt64.init)
            guard let task, taskID != "unknown", (id == taskID || refCode == taskID), let description, TaskmarketHelpers.nonEmpty(description) != nil,
                  taskChain == nil || taskChain == chainID else {
                throw CloakFFIError(code: "wrong_brief", message: "Couldn’t confirm this task on the active network. Refresh the list or check the link.")
            }
            let preparedDraft: Conversation?
            if tool == nil {
                struct Review: Decodable { let briefSafety: TMBriefSafety }
                let safety = highlighted ?? (try? JSONDecoder().decode(Review.self, from: jsonData).briefSafety) ?? TMBriefSafety(flagged: false, riskLevel: "low", reasons: [])
                preparedDraft = try TaskmarketHelpers.chatDraft(task, id: taskID, chainID: chainID, description: description, safety: safety)
            } else {
                preparedDraft = nil
            }
            struct Request: Encodable { let dataDir: String; let rawTask: CloakFFIRawValue }
            let request = Request(dataDir: dir, rawTask: CloakFFIRawValue(json))
            let ws: TMIsolatedWorkspace = try CloakFFI.invoke("taskmarket.create_isolated_workspace", params: request)
            if let draft = preparedDraft { return (ws, .chat(draft)) }
            guard let tool else { throw CloakFFIError(code: "wrong_brief", message: "Couldn’t prepare this Taskmarket draft.") }
            do {
                let plan = try CloakFFI.buildHarnessLaunchPlan(toolID: tool.id, toolName: tool.name, toolPath: tool.path, workspacePath: ws.workspacePath, promptSeed: ws.promptSeed, taskID: ws.taskId, doorPort: port)
                return (ws, .harness(tool, plan))
            } catch {
                throw CloakFFIError(code: "launch_plan_failed", message: "Couldn’t prepare the launch for \(tool.name). Open TASK_BRIEF.md in the prepared workspace.\n\(ws.workspacePath)")
            }
        } onSuccess: { ws, prepared in
            if workRequest != request || activeChainID != chainID { return }
            registerMarginBudgetIfKnown(taskID: ws.taskId, harnessID: tool?.id ?? "cloak-chat")
            switch prepared {
            case .chat(let conversation):
                guard let app = AppDelegate.current, app.conversations.isOpen else {
                    errorText = "Workspace ready at \(ws.workspacePath). Open Chat, then try again."
                    return
                }
                activeSheet = nil
                notice = "Workspace ready at \(ws.workspacePath). Review the Taskmarket draft in Local Chat."
                app.openTaskmarketDraft(conversation)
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
    func compileCleanRoomBrief() async {
        let brief = postDescription.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !brief.isEmpty else { errorText = "Enter a task description before running the Clean-Room Abstraction Compiler."; return }
        var customAliases: [[String: Any]] = []; var autoTerms: [String] = []
        for rawLine in cleanRoomAliasText.split(whereSeparator: \.isNewline) {
            let line = rawLine.trimmingCharacters(in: .whitespacesAndNewlines)
            if line.isEmpty { continue }
            if let range = line.range(of: "=>") ?? line.range(of: "->") {
                let orig = line[..<range.lowerBound].trimmingCharacters(in: .whitespaces)
                let alias = line[range.upperBound...].trimmingCharacters(in: .whitespaces)
                if !orig.isEmpty && !alias.isEmpty { customAliases.append(["original": orig, "alias": alias, "category": "custom"]) }
            } else { autoTerms.append(line) }
        }
        let dir = dataDir, strip = cleanRoomStripComments
        let payload: [String: Any] = ["dataDir": dir, "brief": brief, "customAliases": customAliases, "autoTerms": autoTerms, "stripComments": strip, "includeConfigPrivateTerms": true]
        guard let reqData = try? JSONSerialization.data(withJSONObject: payload), let reqJSON = String(data: reqData, encoding: .utf8) else { return }
        await runFFI { () -> (TMCleanRoomAbstractResult, TMSnapshot) in
            let outData = try CloakFFI.invokeRawJSONData("taskmarket.abstract_task", rawParamsJSON: reqJSON)
            let res = try JSONDecoder().decode(TMCleanRoomAbstractResult.self, from: outData)
            let snap: TMSnapshot = try CloakFFI.invoke("taskmarket.snapshot", params: TMDirReq(dataDir: dir))
            return (res, snap)
        } onSuccess: { res, snap in
            if cleanRoomOriginalBackup == nil { cleanRoomOriginalBackup = postDescription }
            cleanRoomResult = res
            postDescription = res.abstractedBrief
            applySnapshot(snap)
            notice = "Clean-room compiled (\(res.aliasCount) aliases sealed locally, \(res.replacementsApplied) replacement(s))."
        }
    }
    func restoreOriginalBriefFromCleanRoom() {
        if let orig = cleanRoomOriginalBackup { postDescription = orig }
        cleanRoomOriginalBackup = nil; cleanRoomResult = nil
    }
    func addHoldoutDraftItem() {
        let lbl = newHoldoutLabel.trimmingCharacters(in: .whitespacesAndNewlines)
        let exp = newHoldoutExpected.trimmingCharacters(in: .whitespacesAndNewlines)
        let maxV = newHoldoutMax.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !exp.isEmpty || (newHoldoutKind == "jsonNumericRange" && !maxV.isEmpty) else { errorText = "Enter an expected value or range bound for the private holdout check."; return }
        if newHoldoutKind == "jsonNumericRange" {
            let lo = exp.isEmpty ? nil : Double(exp), hi = maxV.isEmpty ? nil : Double(maxV)
            if (!exp.isEmpty && !(lo?.isFinite ?? false)) || (!maxV.isEmpty && !(hi?.isFinite ?? false)) {
                errorText = "Numeric range bounds must be valid finite numbers (e.g. 0.5 and 100)."; return
            }
            if let lo, let hi, lo > hi { errorText = "Numeric range minimum cannot exceed maximum."; return }
        }
        let uid = String(UUID().uuidString.prefix(8)).lowercased()
        holdoutItems.append(TMHoldoutDraftItem(
            id: "h-\(uid)",
            label: lbl.isEmpty ? "Private holdout (\(newHoldoutKind))" : lbl,
            kind: newHoldoutKind, target: newHoldoutTarget.trimmingCharacters(in: .whitespacesAndNewlines),
            expected: exp, maxVal: maxV, fileGlob: newHoldoutGlob.trimmingCharacters(in: .whitespacesAndNewlines), weight: 1
        ))
        newHoldoutLabel = ""; newHoldoutExpected = ""; newHoldoutMax = ""; errorText = nil
    }
    func removeHoldoutDraftItem(_ id: String) { holdoutItems.removeAll { $0.id == id } }
    /// Bug 29.1 & 29.3 + Wave 2: Routes through vetted draft + Clean-Room + Private Holdout sealing
    /// when Clean-Room or Private Holdouts are configured (never leaks private holdouts into POST /tasks).
    func submitPostTaskDraft() async {
        let rewardMicro = TaskmarketHelpers.parseMicro(postRewardUSD); let feeMicro = TaskmarketHelpers.parseMicro(postFeeUSD)
        guard let durSecs = TaskmarketHelpers.parseDurationSeconds(postDurationHours) else { errorText = "Enter a valid positive duration in hours (e.g. 24)."; return }
        let tags = postTags.split(separator: ",").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
        let desc = postDescription.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !desc.isEmpty, rewardMicro > 0 else { errorText = "Enter a task description and a positive reward amount."; return }
        if activeChainID != postChain.rawValue { guard await patchConfig(chainId: postChain.rawValue) else { return } }
        let effTags = tags.isEmpty ? ["general"] : tags
        if cleanRoomResult != nil || !holdoutItems.isEmpty {
            let firstLine = desc.split(whereSeparator: \.isNewline).first.map(String.init) ?? "Taskmarket Request"
            let title = String(firstLine.trimmingCharacters(in: CharacterSet(charactersIn: "# ").union(.whitespaces)).prefix(120))
            let threshold = max(1, min(100, Int(holdoutThresholdPct.trimmingCharacters(in: .whitespaces)) ?? 100))
            var draftPayload: [String: Any] = [
                "dataDir": dataDir, "title": title.isEmpty ? "Taskmarket Request" : title, "description": desc,
                "tags": effTags, "rewardMicroUsd": rewardMicro, "durationSecs": durSecs,
                "chainId": postChain.rawValue, "mode": postMode, "termsPreset": postTermsPreset.rawValue,
                "privateHoldoutChecks": holdoutItems.map { $0.toWireObject() }, "holdoutPassThresholdPct": threshold,
            ]
            if let cr = cleanRoomResult?.cleanRoomId { draftPayload["cleanRoomId"] = cr }
            guard let draftJSONData = try? JSONSerialization.data(withJSONObject: draftPayload),
                  let draftJSON = String(data: draftJSONData, encoding: .utf8) else { return }
            let dir = dataDir
            await runFFI { () -> (TMOp, TMSnapshot) in
                let dData = try CloakFFI.invokeRawJSONData("taskmarket.draft_task_request", rawParamsJSON: draftJSON)
                let draft = try JSONDecoder().decode(TMTaskRequestDraft.self, from: dData)
                if !draft.readyToPropose {
                    throw CloakFFIError(code: "disclosure_blocked", message: "Draft blocked by Disclosure Firewall: \(draft.disclosureScan.findings.joined(separator: "; "))")
                }
                struct PrepDraft: Encodable { let dataDir, draftId: String; let feeCeilingMicroUsd: UInt64 }
                let op: TMOp = try CloakFFI.invoke("taskmarket.prepare_create_task_from_draft", params: PrepDraft(dataDir: dir, draftId: draft.draftId, feeCeilingMicroUsd: feeMicro))
                let snap: TMSnapshot = try CloakFFI.invoke("taskmarket.snapshot", params: TMDirReq(dataDir: dir))
                return (op, snap)
            } onSuccess: { op, snap in
                applySnapshot(snap); activeSheet = .approval(op)
                notice = "Prepared task with sealed local protections (never uploaded). Review and approve to fund."
            }
            return
        }
        struct Body: Encodable { let description, reward, mode, termsPreset: String; let duration, chainId: UInt64; let tags: [String] }
        let payload = Body(description: desc, reward: String(rewardMicro), mode: postMode, termsPreset: postTermsPreset.rawValue, duration: durSecs, chainId: postChain.rawValue, tags: effTags); let bodyJSON = (try? String(data: JSONEncoder().encode(payload), encoding: .utf8)) ?? "{}"
        await prepareOp(kind: "createTask", taskID: nil, worker: nil, submissionID: nil, artifactID: nil, bodyJSON: bodyJSON, escrowMicro: rewardMicro, feeMicro: feeMicro)
    }
    private func resetReview() {
        reviewList = nil; selectedSubmission = nil
        deabstractProjectRoot = ""
        reviewEscrowUSD = "1.00"; reviewFeeUSD = "0.05"
    }
    private func clearPreview() {
        reviewVersion = UUID()
        deabstractResult = nil; reintegrationOutcome = nil
    }
    func openReviewSubmissions(taskID: String, rewardMicro: UInt64?) {
        reviewTaskID = taskID
        if let r = rewardMicro, r > 0 { reviewEscrowUSD = String(format: "%.2f", Double(r) / 1_000_000) }
        activeSheet = .reviewSubmissions
        if !taskID.trimmingCharacters(in: .whitespaces).isEmpty { Task { await loadSubmissions() } }
    }
    func loadSubmissions() async {
        let dir = dataDir, tid = reviewTaskID.trimmingCharacters(in: .whitespaces)
        reviewList = nil; selectedSubmission = nil
        guard !tid.isEmpty else { return }
        let version = reviewVersion
        await runFFI {
            struct P: Encodable { let dataDir, taskId: String }
            return try CloakFFI.invoke("taskmarket.list_submissions", params: P(dataDir: dir, taskId: tid)) as TMSubmissionsRes
        } onSuccess: { res in
            guard reviewVersion == version, case .reviewSubmissions = activeSheet else { return }
            guard res.taskId == tid else { errorText = "The submission list belongs to another task. Reload to retry."; return }
            reviewList = res; selectedSubmission = res.submissions.first
            if let sid = res.submissions.first?.submissionId { await loadSubmissionManifest(taskID: tid, submissionID: sid) }
        }
    }
    func loadSubmissionManifest(taskID: String, submissionID: String) async {
        let dir = dataDir, tid = taskID.trimmingCharacters(in: .whitespaces)
        guard reviewList?.taskId == tid, selectedSubmission?.submissionId == submissionID else { return }
        let version = reviewVersion
        await runFFI {
            struct P: Encodable { let dataDir, taskId, submissionId: String }
            return try CloakFFI.invoke("taskmarket.get_submission_manifest", params: P(dataDir: dir, taskId: tid, submissionId: submissionID)) as TMSubmissionManifest
        } onSuccess: { manifest in
            guard reviewVersion == version else { return }
            guard manifest.taskId == tid, manifest.submissionId == submissionID else { errorText = "The manifest does not match this submission."; return }
            reviewedManifest = manifest
        }
    }
    func inspectSubmissionQuarantined(taskID: String, submissionID: String) async {
        let dir = dataDir, tid = taskID.trimmingCharacters(in: .whitespaces)
        guard reviewList?.taskId == tid, selectedSubmission?.submissionId == submissionID, !submissionID.isEmpty else { return }
        quarantinedReport = nil
        clearPreview()
        let version = reviewVersion
        await runFFI {
            struct P: Encodable { let dataDir, taskId, submissionId: String }
            return try CloakFFI.invoke("taskmarket.inspect_submission_quarantined", params: P(dataDir: dir, taskId: tid, submissionId: submissionID)) as TMQuarantinedReport
        } onSuccess: { rep in
            guard reviewVersion == version else { return }
            guard rep.taskId == tid, rep.submissionId == submissionID else { errorText = "The inspection does not match this submission."; return }
            quarantinedReport = rep
            if let hr = rep.holdoutReport { notice = "Quarantined inspect complete · Private Holdout \(hr.passedCount)/\(hr.totalCount) (\(hr.scorePct)%)." }
            else { notice = "Quarantined inspect complete (\(rep.files.count) file(s))." }
        }
    }
    func pickReintegrationProjectFolder() {
        let panel = NSOpenPanel(); panel.canChooseFiles = false; panel.canChooseDirectories = true; panel.allowsMultipleSelection = false
        panel.prompt = "Select Project Root"
        if panel.runModal() == .OK, let url = panel.url { deabstractProjectRoot = url.path }
    }
    func deabstractReviewedSubmission(taskID: String, submissionID: String) async {
        let dir = dataDir, tid = taskID.trimmingCharacters(in: .whitespaces)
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
            notice = res.stagedDiffManifest != nil ? "De-abstracted (\(res.totalRestored) term(s) restored) and staged drift-guarded diff preview." : "De-abstracted \(res.files.count) file(s) (\(res.totalRestored) term(s) restored)."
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
            notice = "Applied de-abstracted diff to \(out.appliedPaths.count) file(s) with drift protection."
        }
    }
    func pickAndStageArtifact(initialDirectory: URL? = nil) async {
        NSApp.activate(ignoringOtherApps: true)
        let panel = NSOpenPanel()
        panel.canChooseFiles = true; panel.allowsMultipleSelection = false
        if let initialDirectory { panel.directoryURL = initialDirectory }
        let response: NSApplication.ModalResponse = if let win = NSApp.keyWindow { await panel.beginSheetModal(for: win) } else { await panel.begin() }
        guard response == .OK, let url = panel.url else { return }
        let checkJSON = TaskmarketHelpers.checkSpecJSON(for: stageCheckKind); let mime = UTType(filenameExtension: url.pathExtension)?.preferredMIMEType ?? "application/octet-stream"; let dir = dataDir, tid = stageTaskID.trimmingCharacters(in: .whitespaces); let src = url.path, name = url.lastPathComponent, role = stageRole.rawValue, scrubMeta = stageScrubMetadata
        let corpus = await buildLocalPrivateCorpus(forFileURL: url)
        await runFFI {
            struct P: Encodable { let dataDir, taskId, sourcePath, fileName, mimeType, role: String; let checks: CloakFFIRawValue; let scrubMetadata: Bool; let privateCorpus: [[String]] }
            let _: TMArtifact = try CloakFFI.invoke("taskmarket.stage_and_check_artifact", params: P(dataDir: dir, taskId: tid, sourcePath: src, fileName: name, mimeType: mime, role: role, checks: CloakFFIRawValue(checkJSON), scrubMetadata: scrubMeta, privateCorpus: corpus)); return try CloakFFI.invoke("taskmarket.snapshot", params: TMDirReq(dataDir: dir)) as TMSnapshot
        } onSuccess: {
            applySnapshot($0)
            notice = "Staged, checked\(scrubMeta ? ", metadata-scrubbed" : ""), and leak-scanned \(name) (role: \(role))."
        }
    }
    private func buildLocalPrivateCorpus(forFileURL url: URL) async -> [[String]] {
        let d = UserDefaults.standard
        let mem = AppSettings.localUseMemory(in: d) ? LocalMemoryStore().load(syncHermes: AppSettings.localSyncHermesMemory(in: d)) : .init()
        let activeProj = AppSettings.activeProjectProfile(in: d)
        let folders = ProjectProfileResolver.effectiveApprovedFolders(active: activeProj, globalFolders: AppSettings.localApprovedFolders(in: d))
        let probe = (try? Data(contentsOf: url, options: [.mappedIfSafe])).flatMap { String(data: $0.prefix(8_000), encoding: .utf8) } ?? ""
        return await Task.detached(priority: .utility) {
            var docs: [[String]] = []
            if !mem.user.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { docs.append(["USER.md", mem.user]) }
            if !mem.memory.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { docs.append(["MEMORY.md", mem.memory]) }
            if let p = activeProj, !p.localNotes.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { docs.append(["Project: \(p.name)", p.localNotes]) }
            let words = probe.split { !$0.isLetter && !$0.isNumber && $0 != "_" }.map { $0.lowercased() }.filter { $0.count >= 5 }
            let q = Array(NSOrderedSet(array: words).compactMap { $0 as? String }.prefix(14)).joined(separator: " ")
            if !folders.isEmpty && !q.isEmpty {
                for h in LocalFolderRAGIndex.shared.search(query: q, folders: folders, limit: 12, refreshIndex: false, includeWikilinkNeighbors: false) {
                    docs.append(["Library: \(h.relativePath)", h.passage])
                }
            }
            return docs
        }.value
    }
    func runAdvisoryDisclosureReview(for op: TMOp, linkedArtifact: TMArtifact?) async {
        let rule = (snap?.config.disclosureReviewRule ?? disclosureRuleText).trimmingCharacters(in: .whitespacesAndNewlines)
        guard !rule.isEmpty else { errorText = "Set a plain-English Disclosure Review Rule in Wallet & Settings first."; return }
        var draft = op.createTaskDescriptionPreview ?? ""
        if draft.isEmpty, let art = linkedArtifact {
            let safeName = String(art.fileName.map { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "." || $0 == "-" || $0 == "_") ? $0 : "_" })
            let stagedURL = URL(fileURLWithPath: dataDir).appending(path: "taskmarket/staging/\(art.artifactId)-\(safeName)")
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
    // MARK: - Operations (Prepare, Approve, Execute with real SpendPolicy, Cancel, Reconcile)
    func prepareOp(kind: String, taskID: String?, worker: String?, submissionID: String? = nil, artifactID: String?, bodyJSON: String, escrowMicro: UInt64, feeMicro: UInt64) async {
        let dir = dataDir
        await runFFI {
            struct P: Encodable { let dataDir, kind: String; let taskId, workerAddress, submissionId, artifactId: String?; let body: CloakFFIRawValue; let escrowMicroUsd, feeCeilingMicroUsd: UInt64 }
            return (try CloakFFI.invoke("taskmarket.prepare_op", params: P(dataDir: dir, kind: kind, taskId: taskID, workerAddress: worker, submissionId: submissionID, artifactId: artifactID, body: CloakFFIRawValue(bodyJSON), escrowMicroUsd: escrowMicro, feeCeilingMicroUsd: feeMicro)) as TMOp, try CloakFFI.invoke("taskmarket.snapshot", params: TMDirReq(dataDir: dir)) as TMSnapshot)
        } onSuccess: { applySnapshot($1); activeSheet = .approval($0) }
    }
    func approveOp(_ op: TMOp, executeAfter: Bool) async -> Bool {
        guard op.phase == "prepared" else { errorText = "Operation \(op.opId.prefix(8)) is already \(op.phase)."; return false }
        var biometricVerified = false
        if (snap?.config.requireBiometricOnFinancialOps ?? true) && TaskmarketHelpers.isFinancial(op.kind) {
            do { guard try await LAContext().evaluatePolicy(.deviceOwnerAuthentication, localizedReason: "Approve Taskmarket financial action: \(op.exactEffect)") else { errorText = "Biometric authentication did not succeed — action was NOT approved."; return false }; biometricVerified = true } catch {
                errorText = "Biometric / password authentication cancelled or failed (\(error.localizedDescription)) — action was NOT approved."; return false
            }
        }
        let dir = dataDir, opID = op.opId, artID = op.artifactId, bio = biometricVerified; var succeeded = false
        await runFFI {
            struct P: Encodable { let dataDir, opId: String; let artifactId: String?; let biometricVerified: Bool }
            let _: TMOp = try CloakFFI.invoke("taskmarket.approve_op", params: P(dataDir: dir, opId: opID, artifactId: artID, biometricVerified: bio)); return try CloakFFI.invoke("taskmarket.snapshot", params: TMDirReq(dataDir: dir)) as TMSnapshot
        } onSuccess: { s in
            applySnapshot(s)
            notice = "Approved action \(opID.prefix(8))."; succeeded = true
            if executeAfter { await executeOp(opID) } else { activeSheet = nil }
        }
        return succeeded
    }
    /// Passes Cloak's shared SpendPolicy aligned against the main Door/QuickBar ledger (no duplicate daily/monthly cap).
    func executeOp(_ opID: String) async {
        guard vaultWalletSealed else { errorText = "No vault-sealed Taskmarket wallet yet. Click \"Create Dedicated Wallet\" at the top of Taskmarket first."; return }
        var effectivePolicy = AppSettings.spendPolicy(in: .standard)
        if effectivePolicy.enabled, let door = AppDelegate.current?.door {
            await door.refreshSpendSnapshot(); let shared = door.spendSnapshot
            if shared.corruption != nil { errorText = "Blocked by Cloak Spend Guardrails: shared spending ledger could not be verified. Recover it in Connected Apps first."; return }
            let (tSum, tOv) = shared.spentTodayMicroUSD.addingReportingOverflow(shared.reservedMicroUSD); let otherToday = tOv ? UInt64.max : tSum
            effectivePolicy.dailyLimitMicroUSD = effectivePolicy.dailyLimitMicroUSD > otherToday ? effectivePolicy.dailyLimitMicroUSD - otherToday : 0
            if let mLim = effectivePolicy.monthlyLimitMicroUSD {
                let (mSum, mOv) = shared.spentThisMonthMicroUSD.addingReportingOverflow(shared.reservedThisMonthMicroUSD); let otherMonth = mOv ? UInt64.max : mSum
                effectivePolicy.monthlyLimitMicroUSD = mLim > otherMonth ? mLim - otherMonth : 0
            }
        }
        let dir = dataDir; let spendPolicy = TMFFISpendPolicy(from: effectivePolicy); let fallbackPin = pinAddressText
        await runFFI { () -> (TMOp, Data, TMSnapshot) in
            struct P: Encodable { let dataDir, opId: String; let spendPolicy: TMFFISpendPolicy }
            let encoded = try JSONEncoder().encode(P(dataDir: dir, opId: opID, spendPolicy: spendPolicy)); let rawParams = String(decoding: encoded, as: UTF8.self); let opData = try CloakFFI.invokeRawJSONData("taskmarket.execute_op", rawParamsJSON: rawParams); let op = try JSONDecoder().decode(TMOp.self, from: opData)
            let s: TMSnapshot = try CloakFFI.invoke("taskmarket.snapshot", params: TMDirReq(dataDir: dir)); return (op, opData, s)
        } onSuccess: { op, opData, s in
            applySnapshot(s)
            notice = "Executed action \(opID.prefix(8)) (\(op.phase))."; if op.kind == "setWithdrawalAddress",
               let rec = TaskmarketHelpers.extractRecoveryCode(fromExecuteOpData: opData) { recoverySavedAcknowledged = false; activeSheet = .recoveryCode(TMRecoveryCodeInfo(chainID: op.chainId, address: rec.address ?? fallbackPin, code: rec.code)) } else { activeSheet = nil }
        }
    }
    func retryOp(_ opID: String) async { let dir = dataDir; await runFFI { struct P: Encodable { let dataDir, opId: String }; let _: TMOp = try CloakFFI.invoke("taskmarket.retry_op", params: P(dataDir: dir, opId: opID)); return try CloakFFI.invoke("taskmarket.snapshot", params: TMDirReq(dataDir: dir)) as TMSnapshot } onSuccess: { applySnapshot($0); notice = "Reconciled action \(opID.prefix(8)) via GET /api/intents & frozen idempotency key." } }
    func cancelOp(_ opID: String) async { let dir = dataDir; await runFFI { struct P: Encodable { let dataDir, opId: String }; let _: TMOp = try CloakFFI.invoke("taskmarket.cancel_op", params: P(dataDir: dir, opId: opID)); return try CloakFFI.invoke("taskmarket.snapshot", params: TMDirReq(dataDir: dir)) as TMSnapshot } onSuccess: { applySnapshot($0); notice = "Cancelled operation \(opID.prefix(8))." } }
    func pollEvents() async { let dir = dataDir, tids = Array(Set((snap?.operations ?? []).compactMap(\.taskId))); await runFFI { struct P: Encodable { let dataDir: String; let trackedTaskIds: [String] }; return try CloakFFI.invoke("taskmarket.poll_events", params: P(dataDir: dir, trackedTaskIds: tids)) as TMPollRes } onSuccess: { applySnapshot($0.snapshot); notice = "Polled HTTP event feed: \($0.added.count) new event(s)." } }
    func ackNotifications() async { let dir = dataDir; await runFFI { struct P: Encodable { let dataDir: String; let ids: [String] }; return try CloakFFI.invoke("taskmarket.ack_notifications", params: P(dataDir: dir, ids: [])) as TMAckNotifsRes } onSuccess: { applySnapshot($0.snapshot); notice = "Cleared \($0.cleared) queued notification(s)." } }
    func loadActionQueue() async { let dir = dataDir; await runFFI { struct P: Encodable { let dataDir: String; let limit: UInt32 }; return try CloakFFI.invoke("taskmarket.action_queue", params: P(dataDir: dir, limit: 20)) as TMActionQueueRes } onSuccess: { actionQueue = $0.items ?? []; notice = "Loaded \(actionQueue.count) action-queue item(s)." } }
    func recordOutcome() async {
        let dir = dataDir; let tags = outcomeTags.split(separator: ",").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
        let tid = outcomeTaskID.trimmingCharacters(in: .whitespaces), cat = outcomeCategory.trimmingCharacters(in: .whitespaces); let mid = outcomeModelID.trimmingCharacters(in: .whitespaces), adp = TaskmarketHelpers.nonEmpty(outcomeAdapterID)
        let acc = outcomeAccepted, rating = min(100, max(0, Int(outcomeRating) ?? 0)); let net = TaskmarketHelpers.parseMicro(outcomeNetUSD), bonus = TaskmarketHelpers.parseMicro(outcomeBonusUSD)
        let cloud = TaskmarketHelpers.parseMicro(outcomeCloudUSD), fees = TaskmarketHelpers.parseMicro(outcomeFeesUSD); let secs = UInt64(outcomeSecs.trimmingCharacters(in: .whitespaces)) ?? 0, notes = outcomeNotes
        await runFFI {
            struct P: Encodable { let dataDir, taskId, category, modelId, winningNotes: String; let tags: [String]; let adapterId: String?; let accepted: Bool; let rating: Int; let netRewardMicroUsd, bonusMicroUsd, cloudSpendMicroUsd, feesMicroUsd, computeSecs: UInt64 }
            let _: TMRecordOutcomeRes = try CloakFFI.invoke("taskmarket.record_outcome", params: P(dataDir: dir, taskId: tid, category: cat, modelId: mid, winningNotes: notes, tags: tags, adapterId: adp, accepted: acc, rating: rating, netRewardMicroUsd: net, bonusMicroUsd: bonus, cloudSpendMicroUsd: cloud, feesMicroUsd: fees, computeSecs: secs))
            return try CloakFFI.invoke("taskmarket.snapshot", params: TMDirReq(dataDir: dir)) as TMSnapshot
        } onSuccess: {
            applySnapshot($0)
            outcomeTaskID = ""; outcomeNotes = ""; notice = "Recorded outcome in local Taskmarket playbook."
        }
    }
    func exportLoraJSONL() async {
        NSApp.activate(ignoringOtherApps: true)
        let panel = NSSavePanel()
        panel.nameFieldStringValue = "taskmarket-lora-training.jsonl"; panel.allowedContentTypes = [.plainText]
        let response: NSApplication.ModalResponse = if let win = NSApp.keyWindow { await panel.beginSheetModal(for: win) } else { await panel.begin() }
        guard response == .OK, let url = panel.url else { return }
        let dir = dataDir, outPath = url.path
        await runFFI {
            struct P: Encodable { let dataDir, outputPath: String }
            return try CloakFFI.invoke("taskmarket.export_lora_jsonl", params: P(dataDir: dir, outputPath: outPath)) as TMExportLoraRes
        } onSuccess: { notice = "Exported \(TaskmarketHelpers.formatCount($0.exportedCount)) LoRA training \($0.exportedCount == 1 ? "row" : "rows") to \($0.outputPath)." }
    }
    func prepareLoraFlywheel(category: String, baseModel: String?) async {
        let dir = dataDir, cat = category.trimmingCharacters(in: .whitespacesAndNewlines), base = baseModel?.trimmingCharacters(in: .whitespacesAndNewlines), ramBytes = ProcessInfo.processInfo.physicalMemory
        guard !cat.isEmpty else { return }
        await runFFI { () -> (TMLoraFlywheelPrep, TMSnapshot) in
            struct P: Encodable { let dataDir, category: String; let baseModelId: String?; let hostRamBytes: UInt64 }
            let rep: TMLoraFlywheelPrep = try CloakFFI.invoke("taskmarket.prepare_lora_flywheel", params: P(dataDir: dir, category: cat, baseModelId: base?.isEmpty == true ? nil : base, hostRamBytes: ramBytes))
            let s: TMSnapshot = try CloakFFI.invoke("taskmarket.snapshot", params: TMDirReq(dataDir: dir))
            return (rep, s)
        } onSuccess: { rep, s in
            loraPrepReport = rep
            promoteCategory = rep.category; promoteBaseModel = rep.baseModelId
            if promoteAdapterID.isEmpty { promoteAdapterID = "\(rep.category)-lora-v1" }
            applySnapshot(s)
            notice = "Prepared scrubbed LoRA dataset (\(rep.dataset.rowCount) rows) & Apple Silicon RAM plan for \(rep.category)."
        }
    }
    func promoteSpecialistAdapter() async {
        let dir = dataDir, cat = promoteCategory.trimmingCharacters(in: .whitespacesAndNewlines), base = promoteBaseModel.trimmingCharacters(in: .whitespacesAndNewlines), adp = promoteAdapterID.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cat.isEmpty, !base.isEmpty, !adp.isEmpty else { errorText = "Category, base model ID, and LoRA adapter ID are required."; return }
        guard let bp = Double(promoteBasePass.trimmingCharacters(in: .whitespaces)), bp.isFinite, (0...100).contains(bp),
              let ap = Double(promoteAdapterPass.trimmingCharacters(in: .whitespaces)), ap.isFinite, (0...100).contains(ap),
              let bt = Double(promoteBaseTps.trimmingCharacters(in: .whitespaces)), bt.isFinite, bt > 0,
              let at = Double(promoteAdapterTps.trimmingCharacters(in: .whitespaces)), at.isFinite, at > 0 else {
            errorText = "Enter valid finite metrics: pass rates between 0 and 100%, and throughput > 0 tok/s."; return
        }
        let dsSha = loraPrepReport?.category == cat ? loraPrepReport?.dataset.datasetSha256 : nil
        await runFFI { () -> (TMPromoteAdapterRes, TMSnapshot) in
            struct P: Encodable { let dataDir, category, baseModelId, adapterId: String; let datasetSha256: String?; let basePassPct, adapterPassPct, baseTps, adapterTps: Double }
            let res: TMPromoteAdapterRes = try CloakFFI.invoke("taskmarket.promote_specialist_adapter", params: P(dataDir: dir, category: cat, baseModelId: base, adapterId: adp, datasetSha256: dsSha, basePassPct: bp, adapterPassPct: ap, baseTps: bt, adapterTps: at))
            let s: TMSnapshot = try CloakFFI.invoke("taskmarket.snapshot", params: TMDirReq(dataDir: dir))
            return (res, s)
        } onSuccess: { res, s in
            applySnapshot(s)
            lastPromotionSummary = res.decision.summary
            notice = res.decision.promoteRecommended ? "Promoted specialist LoRA \(adp) for \(cat) (+\(String(format: "%.1f", res.decision.qualityDeltaPct))%)." : "Promotion blocked (fail-closed): \(res.decision.summary)"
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
        let dir = dataDir, sc = deadEndScope.trimmingCharacters(in: .whitespacesAndNewlines), ti = deadEndTitle.trimmingCharacters(in: .whitespacesAndNewlines)
        let ap = deadEndApproach.trimmingCharacters(in: .whitespacesAndNewlines), sy = deadEndSymptom.trimmingCharacters(in: .whitespacesAndNewlines), ru = deadEndRule.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !sc.isEmpty, !ti.isEmpty, !ru.isEmpty else { errorText = "Scope, title, and avoidance rule are required to record a dead-end."; return }
        let tags = deadEndTags.split(separator: ",").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
        await runFFI { () -> TMSnapshot in
            struct P: Encodable { let dataDir, scope, title, attemptedApproach, failureSymptom, avoidanceRule, callerLabel: String; let tags: [String] }
            let _: TMDeadEnd = try CloakFFI.invoke("taskmarket.record_dead_end", params: P(dataDir: dir, scope: sc, title: ti, attemptedApproach: ap, failureSymptom: sy, avoidanceRule: ru, callerLabel: "desktop-owner", tags: tags))
            return try CloakFFI.invoke("taskmarket.snapshot", params: TMDirReq(dataDir: dir))
        } onSuccess: {
            applySnapshot($0)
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
    // MARK: - FFI Runner (structured cooperative concurrency via dedicated executor actor)
    private func runFFI<T: Sendable>(_ work: @escaping @Sendable () throws -> T, onSuccess: @MainActor (T) async -> Void) async {
        inFlightCount += 1; errorText = nil; defer { inFlightCount = max(0, inFlightCount - 1) }
        do {
            let result = try await ffi.run(work)
            guard !Task.isCancelled else { return }
            await onSuccess(result)
        } catch is CancellationError {
            return
        } catch {
            errorText = error.localizedDescription
        }
    }
}
