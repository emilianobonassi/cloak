import Foundation

/// Deterministic readiness and action-availability graph derived from live `DarkbloomMode` state.
public struct DarkbloomActionGraph: Equatable, Sendable {
    public enum Stage: String, Equatable, Sendable {
        case unsupportedOS = "unsupported_os"
        case notInstalled = "not_installed"
        case needsUpdate = "needs_update"
        case installing
        case notConnected = "not_connected"
        case connecting
        case blockedByPolicy = "blocked_by_policy"
        case noFittingModel = "no_fitting_model"
        case needsModel = "needs_model"
        case downloadingModel = "downloading_model"
        case needsAccountLink = "needs_account_link"
        case linkingInProgress = "linking_in_progress"
        case identityUnverified = "identity_unverified"
        case pausedByQoS = "paused_by_qos"
        case yieldedForLocalBurst = "yielded_for_local_burst"
        case readyToServe = "ready_to_serve"
        case servingLocal = "serving_local"
        case earning
        case error
    }

    public enum ActionID: String, CaseIterable, Equatable, Hashable, Sendable {
        case installRuntime = "install_runtime"
        case connectService = "connect_service"
        case serveLocal = "serve_local"
        case earnNetwork = "earn_network"
        case downloadModels = "download_models"
        case linkAccount = "link_account"
        case signInDashboard = "sign_in_dashboard"
        case enableAutopilot = "enable_autopilot"
        case viewEarnings = "view_earnings"
        case viewRequestHistory = "view_request_history"
        case chatWithModel = "chat_with_model"
        case withdrawPayouts = "withdraw_payouts"
    }

    public enum Remediation: Equatable, Sendable {
        case updateMacOS
        case openSecuritySettings
        case installVerifiedRuntime
        case connectRuntime
        case retryConnection
        case refreshModels
        case openHardwareLimits
        case openModelsTab
        case downloadRecommendedModel(modelID: String, displayName: String)
        case linkAccount
        case continueBrowserSignIn
        case cancelSignIn
        case signInDashboard
        case runVerificationChecks
        case openAutoPauseSettings
        case applyResourceLimits
        case startLocalServing
        case startEarning
        case openDashboardPayouts
        case dismissFailure
    }

    public enum Tone: String, Equatable, Sendable {
        case info, attention, blocked, ready
    }

    public struct Blocker: Equatable, Identifiable, Sendable {
        public let id: String
        public let title: String
        public let detail: String
        public let remediation: Remediation?
    }

    public enum Availability: Equatable, Sendable {
        case available
        case blocked(code: String, reason: String, remediation: Remediation?)

        public var isAvailable: Bool {
            if case .available = self { return true }
            return false
        }
    }

    public struct NextStep: Equatable, Sendable {
        public let tone: Tone
        public let title: String
        public let detail: String
        public let primaryTitle: String?
        public let secondaryTitle: String?
        public let primaryRemediation: Remediation?
        public let secondaryRemediation: Remediation?
    }

    public let stage: Stage
    public let blockers: [Blocker]
    public let actions: [ActionID: Availability]
    public let nextStep: NextStep?
    public let fundingRequired: Bool
    public let fundingNote: String?

    public func availability(for action: ActionID) -> Availability {
        actions[action] ?? .blocked(
            code: "unavailable",
            reason: "Action unavailable in the current state.",
            remediation: nil
        )
    }

    private static func sanitize(_ raw: String?, maxChars: Int) -> String? {
        guard let raw else { return nil }
        let clean = raw
            .components(separatedBy: .whitespacesAndNewlines)
            .filter { !$0.isEmpty }
            .joined(separator: " ")
        guard !clean.isEmpty else { return nil }
        return clean.count <= maxChars ? clean : "\(clean.prefix(max(1, maxChars - 1)))…"
    }

    private static func allBlocked(
        _ code: String,
        _ reason: String,
        _ fix: Remediation?
    ) -> [ActionID: Availability] {
        Dictionary(
            uniqueKeysWithValues: ActionID.allCases.map {
                ($0, .blocked(code: code, reason: reason, remediation: fix))
            }
        )
    }

    private static func step(
        _ tone: Tone,
        _ title: String,
        _ detail: String,
        primaryTitle: String? = nil,
        primaryRemediation: Remediation? = nil,
        secondaryTitle: String? = nil,
        secondaryRemediation: Remediation? = nil
    ) -> NextStep {
        NextStep(
            tone: tone,
            title: title,
            detail: detail,
            primaryTitle: primaryTitle,
            secondaryTitle: secondaryTitle,
            primaryRemediation: primaryRemediation,
            secondaryRemediation: secondaryRemediation
        )
    }

    public static func evaluate(
        state: DarkbloomMode.State,
        connected: Bool,
        isOn: Bool,
        alsoServe: Bool,
        canAlsoServe: Bool,
        installProgress: DarkbloomInstallProgress?,
        snapshot: DarkbloomSnapshot?,
        cloudEarnings: DarkbloomCloudEarnings?,
        cloudEarningsError: String?,
        linking: DarkbloomSnapshot.Link?,
        recommended: DarkbloomSnapshot.Model?,
        eligibleCount: Int,
        activeDownloadModel: String?,
        activeChatModelID: String?,
        localEndpointAvailable: Bool,
        pausedByQoS: Bool,
        qosDecision: ServingQoSDecision,
        localBurstYielded: Bool,
        lastHandoffNote: String?,
        resourcePolicyNeedsApply: Bool,
        networkServingAllowed: Bool,
        offlineSessionEnforced: Bool,
        securityProfileTitle: String,
        idleMaxRAMGB: Int
    ) -> DarkbloomActionGraph {
        let policyDetail = offlineSessionEnforced
            ? "Offline Session is active. Turn it off in Settings -> General to download models, "
                + "link an account, or earn."
            : "\(securityProfileTitle) keeps network features off. Switch to All modes in "
                + "Settings -> General to download models, link an account, or earn."

        if state == .unsupported {
            let blocker = Blocker(
                id: "unsupported_os",
                title: "macOS 27 or later required",
                detail: "Darkbloom requires macOS 27 on Apple Silicon. "
                    + "Update in System Settings -> General -> Software Update.",
                remediation: .updateMacOS
            )
            return DarkbloomActionGraph(
                stage: .unsupportedOS,
                blockers: [blocker],
                actions: allBlocked(blocker.id, blocker.detail, .updateMacOS),
                nextStep: step(.blocked, blocker.title, blocker.detail),
                fundingRequired: false,
                fundingNote: nil
            )
        }

        if let progress = installProgress {
            return DarkbloomActionGraph(
                stage: .installing,
                blockers: [],
                actions: allBlocked("installing", progress.label, nil),
                nextStep: nil,
                fundingRequired: false,
                fundingNote: nil
            )
        }

        if !connected {
            return evaluateDisconnected(
                state: state,
                networkServingAllowed: networkServingAllowed,
                policyDetail: policyDetail
            )
        }

        let linked = snapshot?.linked == true
        let hasModel = recommended?.downloaded == true
        let hasCatErr = snapshot?.catalogError != nil
        let unverified = snapshot?.providerStatus == "untrusted"
        let hasPair = snapshot?.pair != nil
        let needsDashSignIn = linked && (snapshot?.account?.signedIn == false || cloudEarningsError != nil)
        let activeFailure: DarkbloomFailure? = if case .failed(let f) = state { f } else { nil }
        let safeReadiness = sanitize(snapshot?.readiness, maxChars: 280)
            ?? "Darkbloom hasn't verified this Mac yet, so paid jobs are held. "
            + "Run Checks to verify hardware and coordinator health."
        let safeCloudErr = sanitize(cloudEarningsError, maxChars: 240)
            ?? "Your dashboard session needs a browser sign-in to refresh settled earnings."
        let balance = cloudEarnings?.balanceMicroUsd ?? 0
        let zeroSettled = balance == 0 && (cloudEarnings?.settledRecords ?? 0) == 0
        let fundingNote: String? = (!linked || zeroSettled)
            ? "No wallet funding or deposit is required to earn on Darkbloom. "
                + "Payout balance starts at $0.00 and grows automatically as verified jobs settle."
            : nil
        let ramDetail = idleMaxRAMGB > 0
            ? "Raise Idle Max RAM above \(idleMaxRAMGB) GB under Hardware -> Limits "
                + "to unlock models that fit this Mac."
            : "No Darkbloom network model fits beside Cloak's reserved memory."
        let qosSummary: String? = switch qosDecision {
        case .pause(let reason):
            reason.summary
        case .allow:
            pausedByQoS
                ? "Serving resumes automatically when battery, thermal, or quiet-hours rules clear."
                : nil
        }

        var blockers: [Blocker] = []
        func addBlocker(_ id: String, _ title: String, _ detail: String, _ fix: Remediation?) {
            blockers.append(Blocker(id: id, title: title, detail: detail, remediation: fix))
        }
        if let f = activeFailure {
            addBlocker(
                "action_error",
                sanitize(f.words, maxChars: 80) ?? "Darkbloom error",
                sanitize(f.detail, maxChars: 280) ?? "An action failed.",
                .dismissFailure
            )
        }
        if !networkServingAllowed {
            addBlocker(
                "policy_blocked",
                offlineSessionEnforced
                    ? "Offline Session pauses network earning"
                    : "\(securityProfileTitle) pauses network earning",
                policyDetail,
                .openSecuritySettings
            )
        }
        if hasCatErr {
            addBlocker(
                "catalog_unavailable",
                "Model catalog unavailable",
                "Darkbloom couldn't load its model list. Refresh to retry.",
                .refreshModels
            )
        } else if eligibleCount == 0 {
            addBlocker("no_fitting_model", "No model fits your current RAM limit", ramDetail, .openHardwareLimits)
        } else if !hasModel, let rec = recommended {
            let safeName = sanitize(activeDownloadModel ?? rec.resolvedDisplayName, maxChars: 80)
                ?? rec.resolvedDisplayName
            if activeDownloadModel != nil {
                addBlocker(
                    "downloading_model",
                    "Downloading \(safeName)",
                    "Serving unlocks automatically once the model finishes downloading.",
                    .openModelsTab
                )
            } else {
                addBlocker(
                    "needs_model",
                    "Step 1: Download a model",
                    networkServingAllowed
                        ? "\(safeName) fits your Mac's memory budget. "
                            + "Download it once to serve local apps or earn."
                        : "No Darkbloom model is on disk yet. \(policyDetail)",
                    networkServingAllowed
                        ? .downloadRecommendedModel(modelID: rec.id, displayName: safeName)
                        : .openSecuritySettings
                )
            }
        }
        if let link = linking {
            let safeCode = sanitize(link.code, maxChars: 32) ?? link.code
            addBlocker(
                "linking_in_progress",
                "Finish Darkbloom sign-in (\(safeCode))",
                "Confirm the code in your browser to link this Mac. Cancel anytime to stay local-only.",
                .continueBrowserSignIn
            )
        } else if !linked {
            addBlocker(
                "account_not_linked",
                "Link a Darkbloom account to earn",
                "Create or sign into a free Darkbloom provider account in your browser "
                    + "(no wallet funding or deposit required). Local apps work immediately under My apps.",
                networkServingAllowed ? .linkAccount : .openSecuritySettings
            )
        } else if unverified {
            addBlocker("identity_unverified", "Waiting for Darkbloom to verify this Mac", safeReadiness, .runVerificationChecks)
        }
        if needsDashSignIn {
            addBlocker(
                "dashboard_sign_in_needed",
                "Sign in to refresh payout balance",
                safeCloudErr,
                networkServingAllowed ? .signInDashboard : .openSecuritySettings
            )
        }
        if let qosSummary {
            addBlocker("qos_paused", "Auto-paused by your Mac limits", qosSummary, .openAutoPauseSettings)
        }
        if localBurstYielded {
            addBlocker(
                "local_burst_yielded",
                "Yielded for a local task on this Mac",
                lastHandoffNote ?? "Darkbloom yielded GPU memory and resumes when idle.",
                nil
            )
        }
        if resourcePolicyNeedsApply {
            addBlocker(
                "limits_pending_apply",
                "Apply updated RAM and compute limits",
                "Your limits changed since Darkbloom started. "
                    + "Apply them now so the daemon enforces the new caps.",
                .applyResourceLimits
            )
        }
        if hasPair {
            addBlocker(
                "cluster_pair_active",
                "Model Autopilot unavailable in cluster mode",
                "Two-Mac cluster mode manages the active model directly while paired.",
                nil
            )
        }

        let actions = buildConnectedActions(
            isOn: isOn,
            canAlsoServe: canAlsoServe,
            linked: linked,
            hasModel: hasModel,
            hasCatErr: hasCatErr,
            eligibleCount: eligibleCount,
            linking: linking,
            unverified: unverified,
            hasPair: hasPair,
            needsDashSignIn: needsDashSignIn,
            activeChatModelID: activeChatModelID,
            localEndpointAvailable: localEndpointAvailable,
            qosDecision: qosDecision,
            networkServingAllowed: networkServingAllowed,
            policyDetail: policyDetail,
            safeReadiness: safeReadiness,
            safeCloudErr: safeCloudErr,
            ramDetail: ramDetail,
            balance: balance
        )

        let (stage, nextStep) = resolveConnectedStage(
            blockers: blockers,
            isOn: isOn,
            alsoServe: alsoServe,
            canAlsoServe: canAlsoServe,
            localBurstYielded: localBurstYielded,
            networkServingAllowed: networkServingAllowed,
            policyDetail: policyDetail
        )
        return DarkbloomActionGraph(
            stage: stage,
            blockers: blockers,
            actions: actions,
            nextStep: nextStep,
            fundingRequired: false,
            fundingNote: fundingNote
        )
    }

    private static func evaluateDisconnected(
        state: DarkbloomMode.State,
        networkServingAllowed: Bool,
        policyDetail: String
    ) -> DarkbloomActionGraph {
        switch state {
        case .notSetUp, .needsUpdate:
            let isUp: Bool = if case .needsUpdate = state { true } else { false }
            let ver: String = if case .needsUpdate(let v) = state {
                sanitize(v, maxChars: 40) ?? ""
            } else {
                ""
            }
            let id = isUp ? "needs_update" : "not_installed"
            let title = isUp ? "Darkbloom update required" : "Darkbloom isn't installed yet"
            let detail: String
            if isUp {
                let prefix = ver.isEmpty ? "An older Darkbloom release" : "Darkbloom \(ver)"
                detail = "\(prefix) is installed. Cloak requires 0.10.16 or later."
            } else if networkServingAllowed {
                detail = "Install the Apple-signed Darkbloom runtime "
                    + "(SHA-256 + SLDQ2GJ6TL verified) to serve local apps or earn."
            } else {
                detail = "Install Apple-signed Darkbloom manually or switch to All modes "
                    + "in Settings -> General."
            }
            let fix: Remediation = networkServingAllowed
                ? .installVerifiedRuntime
                : .openSecuritySettings
            var actions = allBlocked(id, detail, fix)
            actions[.installRuntime] = networkServingAllowed
                ? .available
                : .blocked(code: "policy_blocked", reason: policyDetail, remediation: .openSecuritySettings)
            let primaryTitle = networkServingAllowed
                ? (isUp ? "Install Update" : "Install Verified Darkbloom")
                : "Open Settings"
            return DarkbloomActionGraph(
                stage: isUp ? .needsUpdate : .notInstalled,
                blockers: [Blocker(id: id, title: title, detail: detail, remediation: fix)],
                actions: actions,
                nextStep: step(
                    isUp ? .attention : .info,
                    title,
                    detail,
                    primaryTitle: primaryTitle,
                    primaryRemediation: fix,
                    secondaryTitle: "Check Again",
                    secondaryRemediation: .retryConnection
                ),
                fundingRequired: false,
                fundingNote: nil
            )
        case .notConnected:
            let blocker = Blocker(
                id: "not_connected",
                title: "Darkbloom service isn't running",
                detail: "Connect starts Darkbloom's local control service. "
                    + "Nothing is served until you choose My apps or Earn.",
                remediation: .connectRuntime
            )
            var actions = allBlocked(blocker.id, blocker.detail, .connectRuntime)
            actions[.connectService] = .available
            return DarkbloomActionGraph(
                stage: .notConnected,
                blockers: [blocker],
                actions: actions,
                nextStep: step(
                    .info,
                    blocker.title,
                    blocker.detail,
                    primaryTitle: "Connect",
                    primaryRemediation: .connectRuntime
                ),
                fundingRequired: false,
                fundingNote: nil
            )
        case .failed(let failure):
            let title = sanitize(failure.words, maxChars: 80) ?? "Darkbloom error"
            let msg = sanitize(failure.detail, maxChars: 280)
                ?? "Cloak couldn't connect to Darkbloom."
            var actions = allBlocked("runtime_error", msg, .retryConnection)
            actions[.connectService] = .available
            return DarkbloomActionGraph(
                stage: .error,
                blockers: [
                    Blocker(id: "runtime_error", title: title, detail: msg, remediation: .retryConnection),
                ],
                actions: actions,
                nextStep: step(
                    .blocked,
                    title,
                    msg,
                    primaryTitle: "Try Again",
                    primaryRemediation: .retryConnection
                ),
                fundingRequired: false,
                fundingNote: nil
            )
        default:
            return DarkbloomActionGraph(
                stage: .connecting,
                blockers: [],
                actions: allBlocked(
                    "connecting",
                    "Connecting to Darkbloom's local control service.",
                    nil
                ),
                nextStep: nil,
                fundingRequired: false,
                fundingNote: nil
            )
        }
    }

    private static func buildConnectedActions(
        isOn: Bool,
        canAlsoServe: Bool,
        linked: Bool,
        hasModel: Bool,
        hasCatErr: Bool,
        eligibleCount: Int,
        linking: DarkbloomSnapshot.Link?,
        unverified: Bool,
        hasPair: Bool,
        needsDashSignIn: Bool,
        activeChatModelID: String?,
        localEndpointAvailable: Bool,
        qosDecision: ServingQoSDecision,
        networkServingAllowed: Bool,
        policyDetail: String,
        safeReadiness: String,
        safeCloudErr: String,
        ramDetail: String,
        balance: UInt64
    ) -> [ActionID: Availability] {
        func blocked(_ code: String, _ reason: String, _ fix: Remediation? = nil) -> Availability {
            .blocked(code: code, reason: reason, remediation: fix)
        }
        let policyBlock = blocked("policy_blocked", policyDetail, .openSecuritySettings)
        let qosAvail: Availability = switch qosDecision {
        case .pause(let reason): blocked("qos_paused", reason.summary, .openAutoPauseSettings)
        case .allow: .available
        }

        var actions: [ActionID: Availability] = [
            .installRuntime: .available,
            .connectService: .available,
            .viewRequestHistory: .available,
        ]

        if hasModel {
            actions[.serveLocal] = .available
        } else if hasCatErr {
            actions[.serveLocal] = blocked("catalog_unavailable", "Model list is unavailable.", .refreshModels)
        } else if eligibleCount == 0 {
            actions[.serveLocal] = blocked("no_fitting_model", "No model fits your current RAM cap.", .openHardwareLimits)
        } else {
            actions[.serveLocal] = blocked(
                "needs_model",
                "Download a model first.",
                networkServingAllowed ? .openModelsTab : .openSecuritySettings
            )
        }

        if !networkServingAllowed {
            actions[.earnNetwork] = policyBlock
        } else if !canAlsoServe {
            actions[.earnNetwork] = blocked("needs_update", "Update Darkbloom to enable earning with --me-first.", .installVerifiedRuntime)
        } else if !hasModel {
            actions[.earnNetwork] = blocked("needs_model", "Download a fitting model before earning.", .openModelsTab)
        } else if linking != nil {
            actions[.earnNetwork] = blocked("linking_in_progress", "Finish browser sign-in to start earning.", .continueBrowserSignIn)
        } else if !linked {
            actions[.earnNetwork] = blocked(
                "account_not_linked",
                "Link a free Darkbloom account to earn (no funding required).",
                .linkAccount
            )
        } else if unverified {
            actions[.earnNetwork] = blocked("identity_unverified", safeReadiness, .runVerificationChecks)
        } else {
            actions[.earnNetwork] = qosAvail
        }

        if !networkServingAllowed {
            actions[.downloadModels] = policyBlock
        } else if hasCatErr {
            actions[.downloadModels] = blocked("catalog_unavailable", "Model catalog unavailable.", .refreshModels)
        } else if eligibleCount == 0 {
            actions[.downloadModels] = blocked("no_fitting_model", ramDetail, .openHardwareLimits)
        } else {
            actions[.downloadModels] = .available
        }

        if !networkServingAllowed {
            actions[.linkAccount] = policyBlock
        } else if linking != nil {
            actions[.linkAccount] = blocked("linking_in_progress", "Browser sign-in already in progress.", .continueBrowserSignIn)
        } else {
            actions[.linkAccount] = .available
        }

        if !networkServingAllowed {
            actions[.signInDashboard] = policyBlock
        } else if !linked {
            actions[.signInDashboard] = blocked("account_not_linked", "Link your Darkbloom account first.", .linkAccount)
        } else {
            actions[.signInDashboard] = .available
        }

        if !networkServingAllowed {
            actions[.enableAutopilot] = policyBlock
        } else if hasPair {
            actions[.enableAutopilot] = blocked("cluster_pair_active", "Autopilot is unavailable in cluster mode.")
        } else if !linked {
            actions[.enableAutopilot] = blocked("account_not_linked", "Link your Darkbloom account first.", .linkAccount)
        } else if eligibleCount == 0 {
            actions[.enableAutopilot] = blocked("no_fitting_model", ramDetail, .openHardwareLimits)
        } else {
            actions[.enableAutopilot] = .available
        }

        if !networkServingAllowed {
            actions[.viewEarnings] = policyBlock
        } else if !linked {
            actions[.viewEarnings] = blocked("account_not_linked", "Link your Darkbloom account to view settled earnings.", .linkAccount)
        } else if needsDashSignIn {
            actions[.viewEarnings] = blocked("dashboard_sign_in_needed", safeCloudErr, .signInDashboard)
        } else {
            actions[.viewEarnings] = .available
        }

        if isOn && localEndpointAvailable && activeChatModelID != nil {
            actions[.chatWithModel] = .available
        } else if !hasModel {
            actions[.chatWithModel] = blocked("needs_model", "Download a model and start serving to chat locally.", .openModelsTab)
        } else {
            actions[.chatWithModel] = blocked("not_serving", "Choose My apps or Earn to start the local endpoint.", .startLocalServing)
        }

        if !networkServingAllowed {
            actions[.withdrawPayouts] = policyBlock
        } else if !linked {
            actions[.withdrawPayouts] = blocked(
                "account_not_linked",
                "Link your Darkbloom account first (no deposit required).",
                .linkAccount
            )
        } else if balance == 0 {
            actions[.withdrawPayouts] = blocked(
                "zero_balance",
                "Payout balance is $0.00. No funding is needed — serve verified jobs to accrue USD."
            )
        } else {
            actions[.withdrawPayouts] = .available
        }

        return actions
    }

    private static func resolveConnectedStage(
        blockers: [Blocker],
        isOn: Bool,
        alsoServe: Bool,
        canAlsoServe: Bool,
        localBurstYielded: Bool,
        networkServingAllowed: Bool,
        policyDetail: String
    ) -> (Stage, NextStep?) {
        func byID(_ id: String) -> Blocker? {
            blockers.first { $0.id == id }
        }
        func singleStep(_ id: String, _ stage: Stage, _ tone: Tone, _ label: String, _ fix: Remediation) -> (Stage, NextStep?)? {
            guard let b = byID(id) else { return nil }
            return (stage, step(tone, b.title, b.detail, primaryTitle: label, primaryRemediation: fix))
        }

        if let res = singleStep("action_error", .error, .blocked, "Dismiss", .dismissFailure) { return res }
        if let b = byID("linking_in_progress") {
            return (
                .linkingInProgress,
                step(
                    .info, b.title, b.detail,
                    primaryTitle: "Continue in Browser", primaryRemediation: .continueBrowserSignIn,
                    secondaryTitle: "Cancel", secondaryRemediation: .cancelSignIn
                )
            )
        }
        for (id, stage, tone, label, fix): (String, Stage, Tone, String, Remediation) in [
            ("catalog_unavailable", .noFittingModel, .attention, "Refresh Models", .refreshModels),
            ("no_fitting_model", .noFittingModel, .attention, "Open Hardware Limits", .openHardwareLimits),
            ("downloading_model", .downloadingModel, .info, "View Models", .openModelsTab),
        ] {
            if let res = singleStep(id, stage, tone, label, fix) { return res }
        }
        if let b = byID("needs_model") {
            if networkServingAllowed {
                return (
                    .needsModel,
                    step(
                        .info, b.title, b.detail,
                        primaryTitle: "Download Model", primaryRemediation: b.remediation,
                        secondaryTitle: "Browse Models", secondaryRemediation: .openModelsTab
                    )
                )
            }
            return (
                .blockedByPolicy,
                step(
                    .attention, "No model on disk while offline", policyDetail,
                    primaryTitle: "Open Settings", primaryRemediation: .openSecuritySettings
                )
            )
        }
        if let b = byID("policy_blocked") {
            let detail = isOn
                ? "Serving apps on this Mac only. Switch to All modes in Settings -> General to earn."
                : b.detail
            return (
                isOn ? .servingLocal : .blockedByPolicy,
                step(
                    .attention, b.title, detail,
                    primaryTitle: "Open Settings", primaryRemediation: .openSecuritySettings,
                    secondaryTitle: isOn ? nil : "Serve My Apps",
                    secondaryRemediation: isOn ? nil : .startLocalServing
                )
            )
        }
        if let b = byID("account_not_linked") {
            return (
                .needsAccountLink,
                step(
                    .info, b.title, b.detail,
                    primaryTitle: "Link Account", primaryRemediation: .linkAccount,
                    secondaryTitle: isOn ? nil : "Serve My Apps",
                    secondaryRemediation: isOn ? nil : .startLocalServing
                )
            )
        }
        if let res = singleStep("identity_unverified", .identityUnverified, .attention, "Run Checks", .runVerificationChecks) {
            return res
        }
        if let res = singleStep("qos_paused", .pausedByQoS, .attention, "Adjust Auto-Pause", .openAutoPauseSettings) {
            return res
        }
        if localBurstYielded {
            return (.yieldedForLocalBurst, nil)
        }
        let activeStage: Stage = isOn ? (alsoServe ? .earning : .servingLocal) : .readyToServe
        if let res = singleStep("dashboard_sign_in_needed", activeStage, .attention, "Sign In", .signInDashboard) {
            return res
        }
        if let res = singleStep("limits_pending_apply", activeStage, .info, "Apply Limits", .applyResourceLimits) {
            return res
        }
        if !isOn {
            return (
                .readyToServe,
                step(
                    .ready,
                    "Ready to earn",
                    "Account linked and model ready — no wallet funding required. "
                        + "Choose Earn to start accruing USD payouts while your Mac is idle.",
                    primaryTitle: canAlsoServe ? "Start Earning" : "Serve My Apps",
                    primaryRemediation: canAlsoServe ? .startEarning : .startLocalServing,
                    secondaryTitle: canAlsoServe ? "Serve My Apps" : nil,
                    secondaryRemediation: canAlsoServe ? .startLocalServing : nil
                )
            )
        }
        return (alsoServe ? .earning : .servingLocal, nil)
    }
}

extension DarkbloomMode {
    public func actionGraph(
        networkServingAllowed: Bool,
        offlineSessionEnforced: Bool = false,
        securityProfileTitle: String = "Local-only",
        idleMaxRAMGB: Int = 0
    ) -> DarkbloomActionGraph {
        DarkbloomActionGraph.evaluate(
            state: state,
            connected: connected,
            isOn: isOn,
            alsoServe: alsoServe,
            canAlsoServe: canAlsoServe,
            installProgress: installProgress,
            snapshot: snapshot,
            cloudEarnings: cloudEarnings,
            cloudEarningsError: cloudEarningsError,
            linking: linking,
            recommended: recommended,
            eligibleCount: eligibleModels.count,
            activeDownloadModel: activeDownloadDisplayName,
            activeChatModelID: activeServingModelIDs.first ?? recommended?.id,
            localEndpointAvailable: localEndpointURL != nil,
            pausedByQoS: pausedByQoS,
            qosDecision: qosDecision,
            localBurstYielded: localBurstYielded,
            lastHandoffNote: lastHandoffNote,
            resourcePolicyNeedsApply: resourcePolicyNeedsApply,
            networkServingAllowed: networkServingAllowed,
            offlineSessionEnforced: offlineSessionEnforced,
            securityProfileTitle: securityProfileTitle,
            idleMaxRAMGB: idleMaxRAMGB
        )
    }
}
