import AppKit
import CloakChat
import CloakControl
import CloakFFI
import CloakSupervisor
import Foundation
import Observation
import UniformTypeIdentifiers
private struct TMImportWalletReq: Encodable, Sendable { let dataDir, privateKeyHex: String }
private struct TMTaskSubReq: Encodable, Sendable { let dataDir, taskId, submissionId: String }
private struct TMOpIDReq: Encodable, Sendable { let dataDir, opId: String }
/// Dedicated cooperative actor running synchronous Rust FFI off the `@MainActor` while inheriting caller cancellation.
private actor TaskmarketFFIExecutor { func run<T: Sendable>(_ work: @Sendable () throws -> T) throws -> T { try Task.checkCancellation(); return try work() } }
@MainActor @Observable final class TaskmarketStore {
    let settings: AppSettings; let supervisor: Supervisor; private let ffi = TaskmarketFFIExecutor()
    var snap: TMSnapshot?; var walletBalance: TMWalletBalance?; var legalStatus: TMLegalStatus?; var combinedLegalDoc: TMCombinedLegalDocument?; var actionQueue: [TMActionQueueItem] = []; var notice: String?; var errorText: String?; var activeSheet: TaskmarketSheet?; var selectedSubTab: TaskmarketSubTab = .earn
    private static let tourCompletedKey = "sh.regents.cloak.taskmarket.tourCompleted.v1"
    var hasCompletedTour: Bool { get { UserDefaults.standard.bool(forKey: Self.tourCompletedKey) } set { UserDefaults.standard.set(newValue, forKey: Self.tourCompletedKey) } }
    private var inFlightCount = 0; private var lastSyncedFields: [String: String] = [:]; private var lastSyncedGrantExpiresAt: String??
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
    private var readTokens: [String: UUID] = [:]
    var loadingBrowse: Bool { readTokens["browse"] != nil }
    var loadingHighlighted: Bool { readTokens["highlight"] != nil }
    var loadingDetail: Bool { readTokens["detail"] != nil }
    var loadingLegalDoc: Bool { readTokens["legalDoc"] != nil }
    var browseError: String?
    var detailError: String?
    // Post task draft + Wave 2 Clean-Room & Private Holdout state
    var postDescription = "" {
        didSet {
            if let cr = cleanRoomResult, postDescription != cr.abstractedBrief {
                cleanRoomResult = nil; cleanRoomOriginalBackup = nil
            }
        }
    }
    var postRewardUSD = "1.00"; var postFeeUSD = "0.05"; var postDurationHours = "24"; var postTags = "data-cleaning, json-extraction"; var postChain: TaskmarketNetwork = .base; var postMode = "claim"; var postTermsPreset: TaskmarketTermsPreset = .standard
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
    func syncProfileAndLoad(refresh: Bool = false, background: Bool = false) async {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if BreakUIStore.shared.isActive { return }
        #endif
        let dir = dataDir, profile = settings.effectiveSecurityProfile.rawValue, port = UInt16(torPortText.trimmingCharacters(in: .whitespacesAndNewlines)), torUnix = supervisor.torSocket
        await runFFI(background: background) { struct P: Encodable { let dataDir, securityProfile: String; let torSocksPort: UInt16?; let torSocksUnixPath: String? }; return try CloakFFI.invoke("taskmarket.update_config", params: P(dataDir: dir, securityProfile: profile, torSocksPort: port, torSocksUnixPath: torUnix)) as TMSnapshot } onSuccess: { s in
            applySnapshot(s); await discoverExistingCloakBaseWallets(); await refreshMcpHarnesses()
            if s.networkGate.allowed {
                if walletAddr != nil { await refreshWalletBalance(background: background) }
                await loadLegalStatusQuietly()
                await refreshEarn(on: s.config.chainId, browse: s.config.enabled && (refresh || browseResult == nil))
            }
            if !background { maybePresentFirstTimeTour() }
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
        await runWithSnapshot({ dir in
            let keyData: Data = switch candidate.kind { case .venice: try VeniceWalletKeychain.key(); case .surplus: try SurplusWalletKeychain.key(); case .openGradient: try OpenGradientWalletKeychain.key() }
            return try CloakFFI.invoke("taskmarket.import_wallet", params: TMImportWalletReq(dataDir: dir, privateKeyHex: "0x" + keyData.cloakHexString)) as TMWalletStatus
        }) { st, s in
            await finishWalletImport(st, snapshot: s, message: "Sealed \(candidate.label) (\(st.walletAddress ?? candidate.address)) for Taskmarket.")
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
    private func applySnapshot(_ s: TMSnapshot) {
        let prevChain = snap?.config.chainId, prevProfile = snap?.config.securityProfile, wasAllowed = snap?.networkGate.allowed, prevWallet = walletAddr
        snap = s
        syncField("torPort", &torPortText, incoming: s.config.torSocksPort.map(String.init) ?? "")
        syncField("cliPath", &cliPathText, incoming: s.config.bundledCliPath ?? "")
        syncField("cliWalletDir", &cliWalletDirText, incoming: s.config.bundledCliWalletDir ?? "")
        syncField("disclosureRule", &disclosureRuleText, incoming: s.config.disclosureReviewRule ?? "")
        syncField("feeCap", &feeCapUSD, incoming: ArcUSDC(microUnits: s.config.grant.rollingFeeAllowanceMicroUsd).plainUSDString)
        syncField("grantCategories", &grantCategoriesText, incoming: s.config.grant.allowedCategories.sorted().joined(separator: ", "))
        // Hydrate grant expiry preset/hours only when persisted expiresAt changed so background sync never clobbers unsaved custom edits.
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
        if contextChanged || walletChanged { walletBalance = nil; legalStatus = nil; combinedLegalDoc = nil; actionQueue = [] }
        if contextChanged || wasAllowed != s.networkGate.allowed {
            invalidateEarnReads(); resetReview()
            browseResult = nil; browseError = nil; highlightedTasks = []; highlightedError = nil; actionQueue = []
            if !s.networkGate.allowed, case .inspector = activeSheet { activeSheet = nil }
        }
        if contextChanged { pinAddressText = s.config.withdrawalPins[String(s.config.chainId)]?.pinnedAddress ?? ""; pinVerifyNote = nil }
    }
    // MARK: - Wallet, Legal & Withdrawal Pin
    func refreshWalletBalance(background: Bool = false) async {
        guard let addr = walletAddr, !addr.isEmpty else { return }
        let dir = dataDir, cid = activeChainID, token = beginRead("balance")
        defer { endRead("balance", token) }
        await runFFI(background: background) {
            struct P: Encodable { let dataDir: String; let chainId: UInt64; let walletAddress: String }
            return try CloakFFI.invoke("taskmarket.wallet_balance", params: P(dataDir: dir, chainId: cid, walletAddress: addr)) as TMWalletBalance
        } onSuccess: { if isCurrentRead("balance", token) && activeChainID == cid && walletAddr == addr { walletBalance = $0 } }
    }
    func createDedicatedWallet() async {
        await invokeWithSnapshot("taskmarket.create_wallet", params: TMDirReq(dataDir: dataDir), as: TMWalletStatus.self) { st, s in
            notice = "Vault-sealed wallet ready: \(st.walletAddress ?? "") (\(st.secretBacking))."
            if s.networkGate.allowed { await refreshWalletBalance() }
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
        if s.networkGate.allowed { await refreshWalletBalance() }
    }
    func openTour() { activeSheet = .tour; Task { await loadCombinedLegalDocument() } }
    func openSendToPrivate() { activeSheet = .sendToPrivate }
    func markTourCompleted() { hasCompletedTour = true }
    func maybePresentFirstTimeTour() { guard !hasCompletedTour, !vaultWalletSealed, activeSheet == nil else { return }; activeSheet = .tour; Task { await loadCombinedLegalDocument() } }
    func openLegalConsent() { legalHumanConfirmed = false; activeSheet = .legalConsent; Task { await loadLegalStatus(); await loadCombinedLegalDocument() } }
    func loadLegalStatus() async {
        let dir = dataDir, cid = activeChainID, addr = walletAddr, token = beginRead("legal")
        defer { endRead("legal", token) }
        await runFFI { try CloakFFI.invoke("taskmarket.legal_status", params: TMDirReq(dataDir: dir)) as TMLegalStatus } onSuccess: {
            if isCurrentRead("legal", token) && activeChainID == cid && walletAddr == addr { legalStatus = $0 }
        }
    }
    func loadLegalStatusQuietly() async {
        let dir = dataDir, cid = activeChainID, addr = walletAddr, token = beginRead("legal")
        defer { endRead("legal", token) }
        if let st: TMLegalStatus = try? await ffi.run({ try CloakFFI.invoke("taskmarket.legal_status", params: TMDirReq(dataDir: dir)) }),
           isCurrentRead("legal", token) && activeChainID == cid && walletAddr == addr { legalStatus = st }
    }
    func loadCombinedLegalDocument() async {
        guard !loadingLegalDoc else { return }
        let dir = dataDir, cid = activeChainID, token = beginRead("legalDoc")
        defer { endRead("legalDoc", token) }
        if let doc: TMCombinedLegalDocument = try? await ffi.run({ try CloakFFI.invoke("taskmarket.legal_documents", params: TMDirReq(dataDir: dir)) }),
           isCurrentRead("legalDoc", token) && activeChainID == cid { combinedLegalDoc = doc }
    }
    func acceptLegalBundle() async {
        if legalStatus?.isAcceptanceAvailable == false && legalStatus?.isEnforcementEnabled == false { activeSheet = nil; notice = "Taskmarket's legal bundle is still in draft and not yet required."; return }
        guard legalHumanConfirmed else { return }
        struct P: Encodable, Sendable { let dataDir: String; let confirmedByHuman: Bool }
        await invokeWithSnapshot("taskmarket.legal_accept", params: P(dataDir: dataDir, confirmedByHuman: true), as: TMLegalStatus.self) { st, _ in
            legalStatus = st; activeSheet = nil; notice = st.accepted ? "Accepted Taskmarket legal terms & sealed receipt." : "Taskmarket's legal bundle is currently in draft and does not require signing yet."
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
        lastSyncedFields["grantCategories"] = nil; lastSyncedFields["feeCap"] = nil; lastSyncedGrantExpiresAt = nil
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
    // The synchronous bridge may finish after the view or its network has changed.
    func invalidateEarnReads() {
        for key in ["browse", "highlight", "work", "balance", "legal", "legalDoc", "actionQueue"] { readTokens[key] = nil }
        cancelBrief()
    }
    nonisolated private static func recommendation(for json: String, in dir: String, ram: UInt64, installed: [String]) -> TMModelRec? {
        struct Request: Encodable { let dataDir: String; let rawTask: CloakFFIRawValue; let hostRamGib: UInt64; let installedModels: [String] }
        let request = Request(dataDir: dir, rawTask: CloakFFIRawValue(json), hostRamGib: ram, installedModels: installed)
        return try? CloakFFI.invoke("taskmarket.recommend_model", params: request)
    }
    nonisolated private static func recommendationsBatch(for tasks: [TMTaskListing], in dir: String, ram: UInt64, installed: [String]) -> [String: TMModelRec] {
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
    func browsePublicTasks() async {
        let request = beginRead("browse"); defer { endRead("browse", request) }
        browseResult = nil; browseError = nil
        let dir = dataDir, cid = activeChainID, mode = browseModeFilter, query = submittedQuery, ram = hostRamGiB, installed = installedModelIDs
        let modePart = mode.isEmpty ? "" : ",\"mode\":\(TaskmarketHelpers.jsonString(mode))"
        let queryPart = query.isEmpty ? "" : ",\"q\":\(TaskmarketHelpers.jsonString(query))"
        let raw = "{\"dataDir\":\(TaskmarketHelpers.jsonString(dir)),\"filter\":{\"chainId\":\(cid),\"status\":\"open\"\(modePart)\(queryPart),\"limit\":50}}"
        do {
            let result = try await ffi.run {
                let data = try CloakFFI.invokeRawJSONData("taskmarket.browse_tasks", rawParamsJSON: raw)
                let tasks = try TMTaskListing.decode(data)
                let recs = Task.isCancelled ? [:] : Self.recommendationsBatch(for: Array(tasks.prefix(12)), in: dir, ram: ram, installed: installed)
                return TMBrowseResult(mode: mode, query: query, tasks: tasks, recommendations: recs)
            }
            if isCurrentRead("browse", request) && mode == browseModeFilter { browseResult = result }
        } catch {
            if isCurrentRead("browse", request) { browseError = error.localizedDescription }
        }
    }
    /// Opens a pasted Taskmarket task link directly; any other text searches open tasks on the active network.
    func searchTasks() async {
        let query = browseSearchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        if query.contains("/tasks/") { await inspectTaskLink(query) }
        else { cancelBrief(); submittedQuery = query; await browsePublicTasks() }
    }
    func loadHighlightedTasks() async {
        let request = beginRead("highlight"); defer { endRead("highlight", request) }
        highlightedTasks = []; highlightedError = nil
        let dir = dataDir
        do {
            let page = try await ffi.run { try TMTaskListing.decodePage(CloakFFI.invokeRawJSONData("taskmarket.highlighted_tasks", params: TMDirReq(dataDir: dir))) }
            if isCurrentRead("highlight", request) { highlightedTasks = page.tasks; highlightedError = page.error }
        } catch {
            if isCurrentRead("highlight", request) { highlightedError = error.localizedDescription }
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
        let request = beginRead("detail"); detailError = nil
        defer { endRead("detail", request) }
        let op = isLink ? "taskmarket.get_task_link" : "taskmarket.get_task"
        let key = isLink ? "link" : "taskId"
        let req = "{\"dataDir\":\(TaskmarketHelpers.jsonString(dataDir)),\"\(key)\":\(TaskmarketHelpers.jsonString(value))}"
        do {
            let result = try await ffi.run { try decode(CloakFFI.invokeRawJSONData(op, rawParamsJSON: req)) }
            if isCurrentRead("detail", request) && activeSheet == nil { return result }
        } catch {
            if isCurrentRead("detail", request) { detailError = error.localizedDescription }
        }
        return nil
    }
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
        Task.detached(priority: .utility) { try? CloakFFI.registerTaskMarginBudget(dataDir: dir, taskID: taskID, rewardMicroUSD: reward, marginCapBps: capBps, harnessID: harnessID) }
    }
    private enum PreparedWork: Sendable {
        case chat(Conversation)
        case harness(DetectedCodingTool, HarnessLaunchPlanDTO)
    }

    func startWork(taskID: String, rawJSON: String?, tool: DetectedCodingTool?) async {
        notice = nil
        if tool == nil, AppDelegate.current?.conversations.isOpen != true { errorText = "Open Chat to draft this task locally, then try again."; return }
        guard let chainID = snap?.config.chainId else { errorText = "Couldn’t confirm the active Taskmarket network. Refresh Taskmarket and try again."; return }
        let json: String
        if let rawJSON { cancelBrief(); json = rawJSON }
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
            switch prepared {
            case .chat(let conversation):
                guard let app = AppDelegate.current, app.conversations.isOpen else { errorText = "Workspace ready at \(ws.workspacePath). Open Chat, then try again."; return }
                activeSheet = nil; notice = "Workspace ready at \(ws.workspacePath). Review the Taskmarket draft in Local Chat."; app.openTaskmarketDraft(conversation)
            case .harness(let tool, let plan):
                activeSheet = nil; launch(tool, plan: plan, workspace: ws)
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
        let dir = dataDir, strip = cleanRoomStripComments, corpus = await buildLocalPrivateCorpus(probeText: String(brief.prefix(8_000)))
        let payload: [String: Any] = ["dataDir": dir, "brief": brief, "customAliases": customAliases, "autoTerms": autoTerms, "stripComments": strip, "includeConfigPrivateTerms": true, "privateCorpus": corpus]
        guard let reqData = try? JSONSerialization.data(withJSONObject: payload), let reqJSON = String(data: reqData, encoding: .utf8) else { return }
        await runWithSnapshot({ _ in
            try JSONDecoder().decode(TMCleanRoomAbstractResult.self, from: CloakFFI.invokeRawJSONData("taskmarket.abstract_task", rawParamsJSON: reqJSON))
        }) { res, _ in
            if cleanRoomOriginalBackup == nil { cleanRoomOriginalBackup = postDescription }
            postDescription = res.abstractedBrief; cleanRoomResult = res
            notice = "Clean-room compiled (\(TaskmarketHelpers.plural(res.aliasCount, "alias", "aliases")) sealed locally, \(TaskmarketHelpers.plural(res.replacementsApplied, "replacement")))."
        }
    }
    func restoreOriginalBriefFromCleanRoom() {
        let orig = cleanRoomOriginalBackup
        cleanRoomOriginalBackup = nil; cleanRoomResult = nil
        if let orig { postDescription = orig }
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
    /// Routes ALL posted tasks through `draft_task_request` (Two-Way Disclosure Firewall + private corpus + optional Clean-Room & Private Holdouts) before preparing the approval op.
    func submitPostTaskDraft() async {
        let rewardMicro = TaskmarketHelpers.parseMicro(postRewardUSD), feeMicro = TaskmarketHelpers.parseMicro(postFeeUSD)
        guard let durSecs = TaskmarketHelpers.parseDurationSeconds(postDurationHours) else { errorText = "Enter a valid positive duration in hours (e.g. 24)."; return }
        let tags = postTags.split(separator: ",").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
        let desc = postDescription.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !desc.isEmpty, rewardMicro > 0 else { errorText = "Enter a task description and a positive reward amount."; return }
        guard desc.count <= 32_000 else { errorText = "Task description exceeds 32,000 characters (\(TaskmarketHelpers.formatCount(desc.count)))."; return }
        guard tags.count <= 12 else { errorText = "Taskmarket allows at most 12 tags (\(tags.count) entered)."; return }
        if activeChainID != postChain.rawValue { guard await patchConfig(chainId: postChain.rawValue) else { return } }
        let effTags = tags.isEmpty ? ["general"] : tags
        let firstLine = desc.split(whereSeparator: \.isNewline).first.map(String.init) ?? "Taskmarket Request"
        let title = String(firstLine.trimmingCharacters(in: CharacterSet(charactersIn: "# ").union(.whitespaces)).prefix(120))
        let thrRaw = holdoutThresholdPct.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let threshold = thrRaw.isEmpty ? 100 : Int(thrRaw), (1...100).contains(threshold) else { errorText = "Holdout pass threshold must be an integer between 1 and 100."; return }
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
        let hadMoats = cleanRoomResult != nil || !holdoutItems.isEmpty
        await runWithSnapshot({ dir in
            let draft = try JSONDecoder().decode(TMTaskRequestDraft.self, from: CloakFFI.invokeRawJSONData("taskmarket.draft_task_request", rawParamsJSON: draftJSON))
            if !draft.readyToPropose {
                throw CloakFFIError(code: "disclosure_blocked", message: "Draft blocked by Disclosure Firewall: \(draft.disclosureScan.findings.joined(separator: "; "))")
            }
            struct PrepDraft: Encodable { let dataDir, draftId: String; let feeCeilingMicroUsd: UInt64 }
            return try CloakFFI.invoke("taskmarket.prepare_create_task_from_draft", params: PrepDraft(dataDir: dir, draftId: draft.draftId, feeCeilingMicroUsd: feeMicro)) as TMOp
        }) { op, _ in
            cleanRoomResult = nil; cleanRoomOriginalBackup = nil; holdoutItems = []
            activeSheet = .approval(op)
            notice = hadMoats ? "Prepared task with sealed local protections (never uploaded). Review and approve to fund." : "Prepared Disclosure-checked task draft. Review and approve to fund."
        }
    }
    private func resetReview() {
        reviewList = nil
        selectedSubmission = nil
        reviewedManifest = nil
        quarantinedReport = nil
        reviewFeedback = ""
        deabstractProjectRoot = ""
        reviewEscrowUSD = "1.00"
        reviewFeeUSD = "0.05"
        clearPreview()
    }
    private func clearPreview() {
        reviewVersion = UUID()
        deabstractResult = nil
        reintegrationOutcome = nil
    }
    func openReviewSubmissions(taskID: String, rewardMicro: UInt64?) {
        resetReview(); reviewTaskID = taskID
        if let r = rewardMicro, r > 0 { reviewEscrowUSD = ArcUSDC(microUnits: r).plainUSDString }
        activeSheet = .reviewSubmissions
        if !taskID.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { Task { await loadSubmissions() } }
    }
    func loadSubmissions() async {
        let dir = dataDir, tid = reviewTaskID.trimmingCharacters(in: .whitespacesAndNewlines)
        reviewList = nil; selectedSubmission = nil; reviewedManifest = nil; quarantinedReport = nil; clearPreview()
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
        let dir = dataDir, tid = taskID.trimmingCharacters(in: .whitespacesAndNewlines)
        guard reviewList?.taskId == tid, selectedSubmission?.submissionId == submissionID else { return }
        let version = reviewVersion
        await runFFI {
            try CloakFFI.invoke("taskmarket.get_submission_manifest", params: TMTaskSubReq(dataDir: dir, taskId: tid, submissionId: submissionID)) as TMSubmissionManifest
        } onSuccess: { manifest in
            guard reviewVersion == version else { return }
            guard manifest.taskId == tid, manifest.submissionId == submissionID else { errorText = "The manifest does not match this submission."; return }
            reviewedManifest = manifest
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
            if let hr = rep.holdoutReport { notice = "Quarantined inspect complete · Private Holdout \(TaskmarketHelpers.formatCount(hr.passedCount))/\(TaskmarketHelpers.formatCount(hr.totalCount)) (\(hr.scorePct)%)." }
            else { notice = "Quarantined inspect complete (\(TaskmarketHelpers.plural(rep.files.count, "file")))." }
        }
    }
    func pickReintegrationProjectFolder() async {
        NSApp.activate(ignoringOtherApps: true)
        let panel = NSOpenPanel(); panel.canChooseFiles = false; panel.canChooseDirectories = true; panel.allowsMultipleSelection = false; panel.prompt = "Select Project Root"
        let res: NSApplication.ModalResponse = if let win = NSApp.keyWindow { await panel.beginSheetModal(for: win) } else { await panel.begin() }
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
            notice = res.stagedDiffManifest != nil ? "De-abstracted (\(TaskmarketHelpers.plural(res.totalRestored, "term")) restored) and staged drift-guarded diff preview." : "De-abstracted \(TaskmarketHelpers.plural(res.files.count, "file")) (\(TaskmarketHelpers.plural(res.totalRestored, "term")) restored)."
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
            notice = "Applied de-abstracted diff to \(TaskmarketHelpers.plural(out.appliedPaths.count, "file")) with drift protection."
        }
    }
    func pickAndStageArtifact(initialDirectory: URL? = nil) async {
        NSApp.activate(ignoringOtherApps: true)
        let panel = NSOpenPanel()
        panel.canChooseFiles = true; panel.allowsMultipleSelection = false
        if let initialDirectory { panel.directoryURL = initialDirectory }
        let response: NSApplication.ModalResponse = if let win = NSApp.keyWindow { await panel.beginSheetModal(for: win) } else { await panel.begin() }
        guard response == .OK, let url = panel.url else { return }
        let checkJSON = TaskmarketHelpers.checkSpecJSON(for: stageCheckKind); let mime = UTType(filenameExtension: url.pathExtension)?.preferredMIMEType ?? "application/octet-stream"; let dir = dataDir, tid = stageTaskID.trimmingCharacters(in: .whitespacesAndNewlines); let src = url.path, name = url.lastPathComponent, role = stageRole.rawValue, scrubMeta = stageScrubMetadata
        let probe = (try? Data(contentsOf: url, options: [.mappedIfSafe])).flatMap { String(data: $0.prefix(8_000), encoding: .utf8) } ?? ""
        let corpus = await buildLocalPrivateCorpus(probeText: probe)
        struct P: Encodable, Sendable { let dataDir, taskId, sourcePath, fileName, mimeType, role: String; let checks: CloakFFIRawValue; let scrubMetadata: Bool; let privateCorpus: [[String]] }
        await invokeWithSnapshot("taskmarket.stage_and_check_artifact", params: P(dataDir: dir, taskId: tid, sourcePath: src, fileName: name, mimeType: mime, role: role, checks: CloakFFIRawValue(checkJSON), scrubMetadata: scrubMeta, privateCorpus: corpus), as: TMArtifact.self) { _, _ in
            notice = "Staged, checked\(scrubMeta ? ", metadata-scrubbed" : ""), and leak-scanned \(name) (role: \(role))."
        }
    }
    private func buildLocalPrivateCorpus(probeText: String) async -> [[String]] {
        let d = UserDefaults.standard
        let mem = AppSettings.localUseMemory(in: d) ? LocalMemoryStore().load(syncHermes: AppSettings.localSyncHermesMemory(in: d)) : .init()
        let activeProj = AppSettings.activeProjectProfile(in: d)
        let folders = ProjectProfileResolver.effectiveApprovedFolders(active: activeProj, globalFolders: AppSettings.localApprovedFolders(in: d))
        return await Task.detached(priority: .utility) {
            LocalFolderRAGIndex.shared.buildPrivateCorpus(probeText: probeText, userMarkdown: mem.user, memoryMarkdown: mem.memory,
                                                          projectName: activeProj?.name, projectNotes: activeProj?.localNotes, folders: folders)
        }.value
    }
    func runAdvisoryDisclosureReview(for op: TMOp, linkedArtifact: TMArtifact?) async {
        let rule = (snap?.config.disclosureReviewRule ?? disclosureRuleText).trimmingCharacters(in: .whitespacesAndNewlines)
        guard !rule.isEmpty else { errorText = "Set a plain-English Disclosure Review Rule in Wallet & Settings first."; return }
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
    // MARK: - Operations (Prepare, Approve, Execute with real SpendPolicy, Cancel, Reconcile)
    func prepareOp(kind: String, taskID: String?, worker: String?, submissionID: String? = nil, artifactID: String?, bodyJSON: String, escrowMicro: UInt64, feeMicro: UInt64) async {
        struct P: Encodable, Sendable { let dataDir, kind: String; let taskId, workerAddress, submissionId, artifactId: String?; let body: CloakFFIRawValue; let escrowMicroUsd, feeCeilingMicroUsd: UInt64 }
        await invokeWithSnapshot("taskmarket.prepare_op", params: P(dataDir: dataDir, kind: kind, taskId: taskID, workerAddress: worker, submissionId: submissionID, artifactId: artifactID, body: CloakFFIRawValue(bodyJSON), escrowMicroUsd: escrowMicro, feeCeilingMicroUsd: feeMicro), as: TMOp.self) { op, _ in
            activeSheet = .approval(op)
        }
    }
    func approveOp(_ op: TMOp, executeAfter: Bool) async -> Bool {
        guard op.phase == "prepared" else { errorText = "Operation \(op.opId.prefix(8)) is already \(op.phase)."; return false }
        var biometricVerified = false
        if (snap?.config.requireBiometricOnFinancialOps ?? true) && TaskmarketHelpers.isFinancial(op.kind) {
            do {
                try await OwnerAuth.authenticateForSigning(reason: "Approve Taskmarket financial action: \(op.exactEffect)", bypassGrace: true)
                biometricVerified = true
            } catch {
                errorText = "Biometric / password authentication cancelled or failed (\(error.localizedDescription)) — action was NOT approved."; return false
            }
        }
        struct P: Encodable, Sendable { let dataDir, opId: String; let artifactId: String?; let biometricVerified: Bool }
        let opID = op.opId; var succeeded = false
        await invokeWithSnapshot("taskmarket.approve_op", params: P(dataDir: dataDir, opId: opID, artifactId: op.artifactId, biometricVerified: biometricVerified), as: TMOp.self) { _, _ in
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
        let spendPolicy = TMFFISpendPolicy(from: effectivePolicy), fallbackPin = pinAddressText
        await runWithSnapshot({ dir -> (TMOp, Data) in
            struct P: Encodable { let dataDir, opId: String; let spendPolicy: TMFFISpendPolicy }
            let opData = try CloakFFI.invokeRawJSONData("taskmarket.execute_op", params: P(dataDir: dir, opId: opID, spendPolicy: spendPolicy))
            return (try JSONDecoder().decode(TMOp.self, from: opData), opData)
        }) { res, _ in
            let (op, opData) = res
            notice = "Executed action \(opID.prefix(8)) (\(op.phase))."
            if op.kind == "setWithdrawalAddress", let rec = TaskmarketHelpers.extractRecoveryCode(fromExecuteOpData: opData) {
                recoverySavedAcknowledged = false; activeSheet = .recoveryCode(TMRecoveryCodeInfo(chainID: op.chainId, address: rec.address ?? fallbackPin, code: rec.code))
            } else { activeSheet = nil }
        }
    }
    func retryOp(_ opID: String) async {
        await invokeWithSnapshot("taskmarket.retry_op", params: TMOpIDReq(dataDir: dataDir, opId: opID), as: TMOp.self) { _, _ in
            notice = "Reconciled action \(opID.prefix(8)) via GET /api/intents & frozen idempotency key."
        }
    }
    func cancelOp(_ opID: String) async {
        await invokeWithSnapshot("taskmarket.cancel_op", params: TMOpIDReq(dataDir: dataDir, opId: opID), as: TMOp.self) { _, _ in
            notice = "Cancelled operation \(opID.prefix(8))."
        }
    }
    func pollEvents() async { let dir = dataDir, tids = Array(Set((snap?.operations ?? []).compactMap(\.taskId))); await runFFI { struct P: Encodable { let dataDir: String; let trackedTaskIds: [String] }; return try CloakFFI.invoke("taskmarket.poll_events", params: P(dataDir: dir, trackedTaskIds: tids)) as TMPollRes } onSuccess: { applySnapshot($0.snapshot); notice = "Polled HTTP event feed: \(TaskmarketHelpers.plural($0.added.count, "new event"))." } }
    func ackNotifications() async { let dir = dataDir; await runFFI { struct P: Encodable { let dataDir: String; let ids: [String] }; return try CloakFFI.invoke("taskmarket.ack_notifications", params: P(dataDir: dir, ids: [])) as TMAckNotifsRes } onSuccess: { applySnapshot($0.snapshot); notice = "Cleared \(TaskmarketHelpers.plural($0.cleared, "queued notification"))." } }
    func loadActionQueue() async {
        let dir = dataDir, cid = activeChainID, addr = walletAddr, token = beginRead("actionQueue")
        defer { endRead("actionQueue", token) }
        await runFFI { struct P: Encodable { let dataDir: String; let limit: UInt32 }; return try CloakFFI.invoke("taskmarket.action_queue", params: P(dataDir: dir, limit: 20)) as TMActionQueueRes } onSuccess: {
            guard isCurrentRead("actionQueue", token) && activeChainID == cid && walletAddr == addr else { return }
            actionQueue = $0.items ?? []; notice = "Loaded \(TaskmarketHelpers.plural(actionQueue.count, "action-queue item"))."
        }
    }
    func recordOutcome() async {
        struct P: Encodable, Sendable { let dataDir, taskId, category, modelId, winningNotes: String; let tags: [String]; let adapterId: String?; let accepted: Bool; let rating: Int; let netRewardMicroUsd, bonusMicroUsd, cloudSpendMicroUsd, feesMicroUsd, computeSecs: UInt64 }
        let rRaw = outcomeRating.trimmingCharacters(in: .whitespacesAndNewlines), sRaw = outcomeSecs.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let rating = Int(rRaw), (0...100).contains(rating) else { errorText = "Outcome rating must be an integer between 0 and 100."; return }
        guard let secs = sRaw.isEmpty ? 0 : UInt64(sRaw) else { errorText = "Compute seconds must be a non-negative integer."; return }
        let tags = outcomeTags.split(separator: ",").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
        let params = P(dataDir: dataDir, taskId: outcomeTaskID.trimmingCharacters(in: .whitespacesAndNewlines), category: outcomeCategory.trimmingCharacters(in: .whitespacesAndNewlines), modelId: outcomeModelID.trimmingCharacters(in: .whitespacesAndNewlines), winningNotes: outcomeNotes, tags: tags, adapterId: TaskmarketHelpers.nonEmpty(outcomeAdapterID), accepted: outcomeAccepted, rating: rating, netRewardMicroUsd: TaskmarketHelpers.parseMicro(outcomeNetUSD), bonusMicroUsd: TaskmarketHelpers.parseMicro(outcomeBonusUSD), cloudSpendMicroUsd: TaskmarketHelpers.parseMicro(outcomeCloudUSD), feesMicroUsd: TaskmarketHelpers.parseMicro(outcomeFeesUSD), computeSecs: secs)
        await invokeWithSnapshot("taskmarket.record_outcome", params: params, as: TMRecordOutcomeRes.self) { _, _ in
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
              let at = Double(promoteAdapterTps.trimmingCharacters(in: .whitespacesAndNewlines)), at.isFinite, at > 0 else {
            errorText = "Enter valid finite metrics: pass rates between 0 and 100%, and throughput > 0 tok/s."; return
        }
        struct P: Encodable, Sendable { let dataDir, category, baseModelId, adapterId: String; let datasetSha256: String?; let basePassPct, adapterPassPct, baseTps, adapterTps: Double }
        let dsSha = loraPrepReport?.category == cat ? loraPrepReport?.dataset.datasetSha256 : nil
        await invokeWithSnapshot("taskmarket.promote_specialist_adapter", params: P(dataDir: dataDir, category: cat, baseModelId: base, adapterId: adp, datasetSha256: dsSha, basePassPct: bp, adapterPassPct: ap, baseTps: bt, adapterTps: at), as: TMPromoteAdapterRes.self) { res, _ in
            lastPromotionSummary = res.decision.summary
            notice = res.decision.promoteRecommended ? "Promoted specialist LoRA \(adp) for \(cat) (\(TaskmarketHelpers.formatPct(res.decision.qualityDeltaPct, signed: true, decimals: 1)))." : "Promotion blocked (fail-closed): \(res.decision.summary)"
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
        let tags = deadEndTags.split(separator: ",").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
        if sc.count > 80 || ti.count > 140 || ap.count > 800 || sy.count > 800 || ru.count > 600 || tags.count > 12 || tags.contains(where: { $0.count > 40 }) {
            errorText = "Dead-end exceeds limits (scope ≤ 80, title ≤ 140, approach/symptom ≤ 800, rule ≤ 600, ≤ 12 tags of ≤ 40 chars)."; return
        }
        struct P: Encodable, Sendable { let dataDir, scope, title, attemptedApproach, failureSymptom, avoidanceRule, callerLabel: String; let tags: [String] }
        await invokeWithSnapshot("taskmarket.record_dead_end", params: P(dataDir: dataDir, scope: sc, title: ti, attemptedApproach: ap, failureSymptom: sy, avoidanceRule: ru, callerLabel: "desktop-owner", tags: tags), as: TMDeadEnd.self) { _, _ in
            deadEndTitle = ""; deadEndApproach = ""; deadEndSymptom = ""; deadEndRule = ""; deadEndTags = ""
            notice = "Recorded cross-harness dead-end (secrets scrubbed; auto-injected into future workspaces)."
        }
    }
    private func runWithSnapshot<R: Sendable>(_ work: @escaping @Sendable (String) throws -> R, onSuccess: @MainActor (R, TMSnapshot) async -> Void) async {
        let dir = dataDir
        await runFFI({ (try work(dir), try CloakFFI.invoke("taskmarket.snapshot", params: TMDirReq(dataDir: dir)) as TMSnapshot) }) { r, s in
            applySnapshot(s); await onSuccess(r, s)
        }
    }
    private func invokeWithSnapshot<P: Encodable & Sendable, R: Decodable & Sendable>(_ op: String, params: P, as _: R.Type = R.self, onSuccess: @MainActor (R, TMSnapshot) async -> Void) async {
        await runWithSnapshot({ _ in try CloakFFI.invoke(op, params: params) as R }, onSuccess: onSuccess)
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
            if !background || activeSheet == nil { errorText = error.localizedDescription }
        }
    }
    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    @ObservationIgnored private var savedBreakUILive: (
        bal: TMWalletBalance?, aq: [TMActionQueueItem], err: String?, desc: String, tags: String
    )?
    func applyBreakUIOverlay(
        _ ov: (balance: TMWalletBalance?, queue: [TMActionQueueItem], err: String?, desc: String, tags: String)?
    ) {
        guard let ov else {
            if let s = savedBreakUILive {
                walletBalance = s.bal; actionQueue = s.aq; errorText = s.err; postDescription = s.desc; postTags = s.tags
                savedBreakUILive = nil
                if snap == nil { Task { await syncProfileAndLoad() } }
            }
            return
        }
        if savedBreakUILive == nil {
            savedBreakUILive = (walletBalance, actionQueue, errorText, postDescription, postTags)
        }
        walletBalance = ov.balance
        actionQueue = ov.queue
        errorText = ov.err
        postDescription = ov.desc
        postTags = ov.tags
    }
    #endif
}
