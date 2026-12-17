import CloakChat
import CloakControl
import Foundation
import Observation

@MainActor
@Observable
final class MalibuStore {
    struct LocalHostProbe: Equatable, Sendable {
        let binaryProbe: WorkBinaryProbeResult
        let launchAgentInstalled: Bool
        let configInstalled: Bool
        let installDirPresent: Bool
        let installManifestPresent: Bool
        let controlSocketPresent: Bool
        let checkedAt: Date

        var cliPath: String? { binaryProbe.verifiedURL?.path }
        var codesignStatus: WorkBinaryCodesignStatus { binaryProbe.codesignStatus }

        static let empty = LocalHostProbe(
            binaryProbe: .notFound,
            launchAgentInstalled: false,
            configInstalled: false,
            installDirPresent: false,
            installManifestPresent: false,
            controlSocketPresent: false,
            checkedAt: .distantPast
        )
    }

    static let reservedLeaseBytes: UInt64 = 4 * 1_073_741_824

    private(set) var status: MalibuStatusResponse?
    private(set) var statsByModel: [String: MalibuModelStatRow] = [:]
    private(set) var modelsCatalog: MalibuModelsResponse?
    private(set) var disclosures: MalibuDisclosureSummary = .defaultOffline
    private(set) var lastUpdated: Date?
    private(set) var isRefreshing = false
    private(set) var networkError: String?

    private(set) var rateLimitGate = RateLimitGate()
    private(set) var localProbe: LocalHostProbe = .empty
    private(set) var hasInviteKey = false
    private(set) var hasApiKey = false

    private(set) var isRunningCLI = false
    private(set) var lastCLIAction: MalibuCLIAction?
    private(set) var lastCLIOutput: String = ""
    private(set) var lastCLIExitCode: Int32?
    private(set) var cliVersion: String?
    private(set) var hostDaemonRunning = false
    private(set) var hostSummary: MalibuHostCLISummary?
    private(set) var agentRouteFeedback: String?

    enum InstallerPhase: Equatable, Sendable {
        case idle, staging, dryRunning, executing
    }

    private(set) var installerPhase: InstallerPhase = .idle
    var isStagingScript: Bool { installerPhase == .staging }
    var isRunningDryRun: Bool { installerPhase == .dryRunning }
    var isExecutingScript: Bool { installerPhase == .executing }
    private(set) var stagedScript: MalibuStagedScript?
    private(set) var installerMessage: String?
    private(set) var lastInstallClassification: WorkInstallExitClassification?

    private(set) var activeWorkLeaseId: UInt64?
    private(set) var workLeasePreempted = false
    private(set) var workLeaseDenialReason: String?
    private(set) var stateRevision: UInt64 = 0

    var systemPhysicalMemoryBytes: UInt64 { ProcessInfo.processInfo.physicalMemory }

    private var refreshTask: Task<Void, Never>?
    private var refreshGen: UInt64 = 0
    private var probeGen: UInt64 = 0
    private var keychainGen: UInt64 = 0
    private var cliGen: UInt64 = 0
    @ObservationIgnored private let acquireWorkLease: @MainActor (UInt64) async -> Result<UInt64, WorkLeaseFailure>
    @ObservationIgnored private let releaseWorkLease: @MainActor (UInt64) -> Void
    private var workLeaseDeniedDuringProbe = false

    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    @ObservationIgnored private var isBreakUIFixture = false
    init(breakUIFixture: Bool) {
        self.isBreakUIFixture = breakUIFixture
        self.acquireWorkLease = { _ in .success(0) }
        self.releaseWorkLease = { _ in }
    }
    func applyBreakUIFixture(
        status: MalibuStatusResponse?, statsByModel: [String: MalibuModelStatRow],
        modelsCatalog: MalibuModelsResponse?, disclosures: MalibuDisclosureSummary,
        lastUpdated: Date?, networkError: String?, rateLimitRetryAfter: String?,
        localProbe: LocalHostProbe, hasInviteKey: Bool, hasApiKey: Bool,
        lastCLIAction: MalibuCLIAction?, lastCLIOutput: String, lastCLIExitCode: Int32?,
        cliVersion: String?, hostDaemonRunning: Bool,
        stagedScript: MalibuStagedScript?, installerMessage: String?
    ) {
        self.status = status
        self.statsByModel = statsByModel
        self.modelsCatalog = modelsCatalog
        self.disclosures = disclosures
        self.lastUpdated = lastUpdated
        self.networkError = networkError
        if let retry = rateLimitRetryAfter {
            _ = MalibuPostureGate.applyRateLimitIfNeeded(
                statusCode: 429, retryAfterHeader: retry, gate: &rateLimitGate
            )
        }
        self.localProbe = localProbe
        self.hasInviteKey = hasInviteKey
        self.hasApiKey = hasApiKey
        self.lastCLIAction = lastCLIAction
        self.lastCLIOutput = lastCLIOutput
        self.lastCLIExitCode = lastCLIExitCode
        self.cliVersion = cliVersion
        self.hostDaemonRunning = hostDaemonRunning
        self.activeWorkLeaseId = hostDaemonRunning ? 7 : nil
        self.hostSummary = lastCLIAction.flatMap { MalibuHostCLISummary.parse(action: $0, output: lastCLIOutput) }
        self.stagedScript = stagedScript
        self.installerMessage = installerMessage
    }
    #endif

    private static let directSession = URLSession.cloakEphemeralNoRedirect(
        requestTimeout: 15,
        resourceTimeout: 25
    ) { cfg in
        cfg.httpCookieAcceptPolicy = .never
        cfg.httpShouldSetCookies = false
    }

    init(
        acquireWorkLease: @escaping @MainActor (UInt64) async -> Result<UInt64, WorkLeaseFailure> = { _ in .success(0) },
        releaseWorkLease: @escaping @MainActor (UInt64) -> Void = { _ in }
    ) {
        self.acquireWorkLease = acquireWorkLease
        self.releaseWorkLease = releaseWorkLease
    }

    func handleWorkLeasePreempted() {
        workLeasePreempted = true
        workLeaseDeniedDuringProbe = true
        stateRevision &+= 1
        let msg = "Malibu host cannot be auto-paused by Cloak yet; stop the Malibu host manually to free unified memory for local AI."
        workLeaseDenialReason = msg
        installerMessage = msg
    }

    private func releaseWorkLeaseIfHeld(expectedLeaseId: UInt64? = nil) {
        guard let leaseId = activeWorkLeaseId else { return }
        if let expectedLeaseId, expectedLeaseId != leaseId { return }
        activeWorkLeaseId = nil
        workLeasePreempted = false
        workLeaseDenialReason = nil
        stateRevision &+= 1
        releaseWorkLease(leaseId)
    }

    private func syncWorkLease(running: Bool, fromStatusProbe: Bool = false) async {
        if running {
            guard activeWorkLeaseId == nil else { return }
            if fromStatusProbe && workLeaseDeniedDuringProbe { return }
            switch await acquireWorkLease(Self.reservedLeaseBytes) {
            case .success(let leaseId):
                activeWorkLeaseId = leaseId
                workLeasePreempted = false
                workLeaseDeniedDuringProbe = false
                workLeaseDenialReason = nil
                stateRevision &+= 1
            case .failure(let denial):
                workLeaseDeniedDuringProbe = true
                let msg = "Malibu host is running outside Cloak's memory budget (\(denial.message)); "
                    + "stop Malibu manually to free unified memory."
                workLeaseDenialReason = msg
                installerMessage = msg
                stateRevision &+= 1
            }
        } else {
            workLeaseDeniedDuringProbe = false
            releaseWorkLeaseIfHeld()
        }
    }

    func canUseNetwork(settings: AppSettings) -> Bool {
        MalibuPostureGate.canUseNetwork(
            profileRaw: settings.effectiveSecurityProfile.rawValue,
            offline: settings.offlineSessionEnforced
        )
    }

    func blockMessage(settings: AppSettings) -> String? {
        MalibuPostureGate.blockReason(
            profileRaw: settings.effectiveSecurityProfile.rawValue,
            offline: settings.offlineSessionEnforced
        )
    }

    func availableModelIDs() -> [String] {
        var ids: [String] = []
        if let catalog = modelsCatalog {
            for entry in catalog.data where !ids.contains(entry.id) {
                ids.append(entry.id)
            }
        }
        if let st = status {
            for model in st.models {
                let canonical = MalibuCatalogBridge.resolve(
                    statusModelID: model.id, catalog: modelsCatalog, statsByModel: statsByModel
                ).canonicalID
                if !ids.contains(canonical) { ids.append(canonical) }
            }
        }
        if !ids.contains(MalibuEndpoints.defaultChatModel) {
            ids.insert(MalibuEndpoints.defaultChatModel, at: 0)
        }
        return ids
    }

    func routeAgentsViaMalibu(settings: AppSettings, modelID: String) {
        guard canUseNetwork(settings: settings) else {
            agentRouteFeedback = blockMessage(settings: settings)
            return
        }
        guard hasApiKey else {
            agentRouteFeedback = "Add your Malibu API key (mp_...) in Cloud AI → Malibu first."
            return
        }
        let chosen = modelID.trimmingCharacters(in: .whitespacesAndNewlines)
        let effective = chosen.isEmpty ? MalibuEndpoints.defaultChatModel : chosen
        settings.setCompatModel(effective, for: .malibu)
        settings.doorPayment = .malibu
        stateRevision &+= 1
        agentRouteFeedback = "Cloak Incognito (127.0.0.1:\(settings.doorPort)) now routes coding agents "
            + "via Malibu (\(effective)) with Privacy Shield active."
    }

    func refreshKeychainPresence() async {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if isBreakUIFixture { return }
        #endif
        keychainGen &+= 1
        let gen = keychainGen
        let rev = stateRevision
        let invitePresent = (try? await ProviderKeychain.malibuInvite.has()) ?? false
        let apiPresent = (try? await ProviderKeychain.malibu.has()) ?? false
        guard gen == keychainGen, rev == stateRevision else { return }
        hasInviteKey = invitePresent
        hasApiKey = apiPresent
    }

    func saveInviteKey(_ rawInput: String) async -> Result<Void, MalibuInviteError> {
        switch MalibuParsedInvite.parse(rawInput) {
        case .failure(let err):
            return .failure(err)
        case .success(let parsed):
            do {
                try await ProviderKeychain.malibuInvite.store(parsed.normalizedKey)
                keychainGen &+= 1
                hasInviteKey = true
                return .success(())
            } catch {
                return .failure(.keychainFailure(error.localizedDescription))
            }
        }
    }

    func removeInviteKey() async {
        try? await ProviderKeychain.malibuInvite.remove()
        keychainGen &+= 1
        hasInviteKey = false
    }

    func refreshLocalHostProbe() async {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if isBreakUIFixture { return }
        #endif
        probeGen &+= 1
        let gen = probeGen
        let probed = await Task.detached(priority: .utility) {
            Self.probeLocalHostFilesSync()
        }.value
        guard gen == probeGen else { return }
        localProbe = probed
    }

    private nonisolated static func probeLocalHostFilesSync() -> LocalHostProbe {
        let homeURL = FileManager.default.homeDirectoryForCurrentUser
        let home = homeURL.path
        let fm = FileManager.default
        let binaryProbe = MalibuHostResolver.resolve(homeDirectory: homeURL)
        return LocalHostProbe(
            binaryProbe: binaryProbe,
            launchAgentInstalled: fm.fileExists(atPath: "\(home)/Library/LaunchAgents/live.malibu.provider.plist"),
            configInstalled: fm.fileExists(atPath: "\(home)/.config/macprovider/config.yaml"),
            installDirPresent: fm.fileExists(atPath: "\(home)/macprovider"),
            installManifestPresent: fm.fileExists(atPath: "\(home)/Library/Application Support/macprovider/install_manifest.json"),
            controlSocketPresent: WorkControlSocketPath.isVerifiedOwnerSocket(at: MalibuHostResolver.controlSocketURL()),
            checkedAt: .now
        )
    }

    func cancelTelemetryRefresh() {
        refreshGen &+= 1
        refreshTask?.cancel()
        refreshTask = nil
        isRefreshing = false
    }

    func refreshPublicTelemetry(settings: AppSettings) {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if isBreakUIFixture { return }
        #endif
        refreshTask?.cancel()
        refreshGen &+= 1
        let gen = refreshGen
        let rev = stateRevision
        guard canUseNetwork(settings: settings) else {
            isRefreshing = false
            networkError = blockMessage(settings: settings)
            return
        }
        rateLimitGate.clearIfExpired()
        if rateLimitGate.isLimited() {
            isRefreshing = false
            networkError = "Malibu rate limit active — retry in \(rateLimitGate.remainingSeconds())s."
            return
        }

        refreshTask = Task { [weak self] in
            guard let self else { return }
            self.isRefreshing = true
            self.networkError = nil
            defer { if self.refreshGen == gen { self.isRefreshing = false } }

            do {
                async let statusData = Self.fetchJSON(url: MalibuEndpoints.statusURL)
                async let statsData = Self.fetchJSON(url: MalibuEndpoints.modelStatsURL)
                async let modelsData = Self.fetchJSON(url: MalibuEndpoints.modelsURL)

                let (stRes, statsRes, modRes) = try await (statusData, statsData, modelsData)
                guard !Task.isCancelled, self.refreshGen == gen, self.stateRevision == rev else { return }
                guard self.canUseNetwork(settings: settings) else {
                    self.networkError = self.blockMessage(settings: settings)
                    return
                }

                for res in [stRes, statsRes, modRes] {
                    if MalibuPostureGate.applyRateLimitIfNeeded(
                        statusCode: res.statusCode,
                        retryAfterHeader: res.retryAfter,
                        gate: &self.rateLimitGate
                    ) {
                        self.networkError = "Malibu returned HTTP 429 — backoff active for \(self.rateLimitGate.remainingSeconds())s."
                        return
                    }
                }

                let decoder = JSONDecoder()
                var anyOK = false
                var errors: [String] = []
                func decode<T: Decodable>(_ type: T.Type, _ res: FetchResult, _ name: String) -> T? {
                    guard (200..<300).contains(res.statusCode) else {
                        errors.append("\(name) HTTP \(res.statusCode)")
                        return nil
                    }
                    guard let value = try? decoder.decode(type, from: res.data) else {
                        errors.append("\(name) decode failed")
                        return nil
                    }
                    anyOK = true
                    return value
                }
                if let s = decode(MalibuStatusResponse.self, stRes, "status") { self.status = s }
                if let stats = decode(MalibuModelStatsResponse.self, statsRes, "stats") {
                    self.statsByModel = Dictionary(stats.models.map { ($0.model, $0) }, uniquingKeysWith: { _, latest in latest })
                }
                if let mods = decode(MalibuModelsResponse.self, modRes, "models") {
                    self.modelsCatalog = mods
                    self.disclosures = MalibuDisclosureSummary.evaluate(from: mods)
                }
                if anyOK {
                    self.lastUpdated = .now
                    self.persistPoolCacheForMCP()
                }
                if !errors.isEmpty {
                    self.networkError = "Malibu telemetry incomplete: \(errors.joined(separator: ", "))."
                }
            } catch is CancellationError {
                return
            } catch {
                guard !Task.isCancelled, self.refreshGen == gen else { return }
                self.networkError = error.localizedDescription
            }
        }
    }

    private func persistPoolCacheForMCP() {
        guard let st = status else { return }
        let modelsPayload: [[String: Any]] = st.models.map { m in
            let joined = MalibuCatalogBridge.resolve(
                statusModelID: m.id, catalog: modelsCatalog, statsByModel: statsByModel
            )
            var item: [String: Any] = [
                "id": joined.canonicalID,
                "statusId": m.id,
                "aliases": joined.entry?.aliases ?? [],
                "available": m.available,
                "providerCount": max(0, m.providerCount),
                "readyProviderCount": max(0, m.readyProviderCount),
                "totalSlots": max(0, m.totalSlots),
                "slotsFree": min(max(0, m.slotsFree), max(0, m.totalSlots)),
                "tools": joined.entry?.capabilities?.tools ?? false,
                "reasoning": joined.entry?.capabilities?.reasoning ?? false,
                "responseFormat": joined.entry?.capabilities?.responseFormat ?? false,
                "vision": joined.entry?.capabilities?.vision ?? false,
            ]
            if let ctx = m.maxContextTokens { item["maxContextTokens"] = ctx }
            if let v = joined.stats?.ttftP50Ms, v.isFinite, v >= 0 { item["ttftP50Ms"] = v }
            if let v = joined.stats?.decodeTokPerSP50, v.isFinite, v >= 0 { item["decodeTokPerSP50"] = v }
            if let v = joined.stats?.uptime24hPct, v.isFinite { item["uptime24hPct"] = min(max(v, 0), 100) }
            if let v = joined.stats?.cacheHitRatePct, v.isFinite { item["cacheHitRatePct"] = min(max(v, 0), 100) }
            return item
        }
        let payload: [String: Any] = [
            "status": st.status,
            "degraded": st.degraded,
            "pool": [
                "totalProviders": max(0, st.pool.totalProviders),
                "ready": max(0, st.pool.ready),
                "busy": max(0, st.pool.busy),
                "degraded": max(0, st.pool.degraded),
                "draining": max(0, st.pool.draining),
                "unavailable": max(0, st.pool.unavailable),
            ],
            "models": modelsPayload,
            "disclosures": [
                "isHardwareTeeVerified": false,
                "weightHashStatus": disclosures.weightHashStatus,
                "computeIntegrityStatus": disclosures.computeIntegrityStatus,
                "plaintextBoundaryStatus": disclosures.relayBlindStatus,
                "appAttestBoundary": disclosures.attestationBoundaryNote,
                "usdcEarningsNotice": disclosures.usdcEarningsNotice,
                "malibuPointsNotice": disclosures.malibuPointsNotice,
            ],
            "warnings": [],
            "fetchedAt": ISO8601DateFormatter().string(from: .now),
        ]
        guard let data = try? JSONSerialization.data(withJSONObject: payload) else { return }
        let dir = Launch.layout.support.appendingPathComponent("malibu", isDirectory: true)
        Task.detached(priority: .utility) {
            _ = try? MalibuVerifiedInstaller.writeOwnerOnlyAtomic(
                data: data, toDirectory: dir, filename: "pool_cache.json"
            )
        }
    }

    func runReadOnlyCLI(_ action: MalibuCLIAction, settings: AppSettings) async {
        guard !isRunningCLI else { return }
        cliGen &+= 1
        let gen = cliGen
        isRunningCLI = true
        lastCLIAction = action
        defer { if cliGen == gen { isRunningCLI = false } }
        await refreshLocalHostProbe()
        guard cliGen == gen else { return }
        guard let executable = localProbe.cliPath else {
            lastCLIExitCode = nil
            if case .rejected(let path, let reason) = localProbe.codesignStatus {
                lastCLIOutput = "Refused unverified Malibu binary at \(path): \(reason)."
            } else {
                lastCLIOutput = "Verified macprovider-cli / malibu-cli not found in ~/macprovider, ~/.local/bin, Malibu.app, or Homebrew paths."
            }
            return
        }
        if !action.isOfflineSafe && !canUseNetwork(settings: settings) {
            lastCLIExitCode = nil
            lastCLIOutput = blockMessage(settings: settings) ?? "Blocked by current security posture."
            return
        }

        let result = await Self.runProcess(
            executablePath: executable,
            arguments: action.arguments,
            extraEnvironment: [:],
            stdinData: nil,
            timeoutSeconds: 15
        )
        guard cliGen == gen else { return }
        if !action.isOfflineSafe && !canUseNetwork(settings: settings) { return }
        lastCLIExitCode = result.exitCode
        lastCLIOutput = result.combinedOutput.isEmpty ? "(no output)" : result.combinedOutput

        if action == .version, result.exitCode == 0,
           let line = result.combinedOutput
               .split(whereSeparator: \.isNewline)
               .map({ $0.trimmingCharacters(in: .whitespacesAndNewlines) })
               .first(where: { !$0.isEmpty }) {
            cliVersion = line
        }
        if result.exitCode == 0,
           let parsed = MalibuHostCLISummary.parse(action: action, output: result.combinedOutput) {
            hostSummary = parsed
            if action == .statusJSON {
                hostDaemonRunning = parsed.running
                await syncWorkLease(running: parsed.running, fromStatusProbe: true)
            }
        }
    }

    func stageAndInspectScript(_ kind: MalibuScriptKind, settings: AppSettings) async {
        guard installerPhase == .idle else { return }
        installerMessage = nil
        discardStagedScript()
        guard canUseNetwork(settings: settings) else {
            installerMessage = blockMessage(settings: settings)
            return
        }
        guard MalibuVerifiedInstaller.validateSourceURL(kind.pinnedURL) else {
            installerMessage = "Refused unapproved script URL."
            return
        }
        installerPhase = .staging
        let rev = stateRevision
        defer { if installerPhase == .staging { installerPhase = .idle } }

        do {
            let fetched = try await Self.fetchJSON(url: kind.pinnedURL, maxBytes: MalibuVerifiedInstaller.maxScriptBytes)
            guard stateRevision == rev, canUseNetwork(settings: settings) else {
                installerMessage = blockMessage(settings: settings)
                return
            }
            guard (200..<300).contains(fetched.statusCode) else {
                installerMessage = "Failed to fetch \(kind.stagedFilename) (HTTP \(fetched.statusCode))."
                return
            }
            let sha = MalibuVerifiedInstaller.sha256Hex(of: fetched.data)
            let stagingDir = Launch.layout.support.appendingPathComponent("malibu-staging", isDirectory: true)
            let targetURL = try await Task.detached(priority: .userInitiated) {
                try MalibuVerifiedInstaller.writeOwnerOnlyAtomic(
                    data: fetched.data, toDirectory: stagingDir, filename: kind.stagedFilename
                )
            }.value

            let syntax = await Self.runProcess(
                executablePath: "/bin/bash",
                arguments: ["-n", "-s"],
                extraEnvironment: [:],
                useCleanInstallerEnv: true,
                stdinData: fetched.data,
                timeoutSeconds: 10
            )
            let syntaxOK = syntax.exitCode == 0
            guard stateRevision == rev else { return }
            stagedScript = MalibuStagedScript(
                kind: kind,
                sourceURL: kind.pinnedURL,
                stagedPath: targetURL.path,
                byteCount: fetched.data.count,
                sha256Hex: sha,
                syntaxCheckPassed: syntaxOK,
                syntaxCheckOutput: syntax.combinedOutput,
                dryRunOutput: nil,
                previewLines: MalibuVerifiedInstaller.boundedPreview(of: fetched.data)
            )
            installerMessage = syntaxOK
                ? "Fetched & syntax-checked (bash -n passed; script has NOT been executed). Inspect preview & SHA-256 before running."
                : "Fetched script failed bash -n syntax check — execution disabled."
        } catch {
            installerMessage = "Staging failed: \(error.localizedDescription)"
        }
    }

    private func runWithVerifiedStagedBytes(
        phase: InstallerPhase,
        abortNoun: String,
        clearClassification: Bool = false,
        settings: AppSettings,
        work: (MalibuStagedScript, Data) async -> Void
    ) async {
        guard installerPhase == .idle else { return }
        guard let script = stagedScript, script.canExecuteVerified else {
            installerMessage = "Fetch and verify the script first."
            return
        }
        guard canUseNetwork(settings: settings) else {
            installerMessage = blockMessage(settings: settings)
            return
        }
        installerPhase = phase
        installerMessage = nil
        if clearClassification { lastInstallClassification = nil }
        defer { if installerPhase == phase { installerPhase = .idle } }
        let path = script.stagedPath
        let expectedSHA = script.sha256Hex
        let verifiedBytes = await Task.detached(priority: .userInitiated) {
            MalibuVerifiedInstaller.readVerifiedStagedBytes(path: path, expectedSHA256Hex: expectedSHA)
        }.value
        guard let verifiedBytes else {
            installerMessage = "Staged script hash changed on disk — \(abortNoun) aborted. Re-fetch to inspect."
            discardStagedScript()
            return
        }
        guard canUseNetwork(settings: settings) else {
            installerMessage = blockMessage(settings: settings)
            return
        }
        await work(script, verifiedBytes)
    }

    func runVerifiedDryRun(settings: AppSettings) async {
        await runWithVerifiedStagedBytes(phase: .dryRunning, abortNoun: "dry-run", settings: settings) { script, verifiedBytes in
            let dry = await Self.runProcess(
                executablePath: "/bin/bash",
                arguments: ["-s", "--"] + script.kind.dryRunArguments,
                extraEnvironment: script.kind.dryRunEnvironment,
                useCleanInstallerEnv: true,
                stdinData: verifiedBytes,
                timeoutSeconds: 20
            )
            let output = dry.combinedOutput.isEmpty ? "Dry-run exited with status \(dry.exitCode)." : dry.combinedOutput
            stagedScript = MalibuStagedScript(
                kind: script.kind, sourceURL: script.sourceURL, stagedPath: script.stagedPath,
                byteCount: script.byteCount, sha256Hex: script.sha256Hex,
                syntaxCheckPassed: script.syntaxCheckPassed, syntaxCheckOutput: script.syntaxCheckOutput,
                dryRunOutput: output, previewLines: script.previewLines, fetchedAt: script.fetchedAt
            )
            installerMessage = "Verified dry-run completed (exit \(dry.exitCode))."
        }
    }

    func executeVerifiedStagedScript(settings: AppSettings) async {
        await runWithVerifiedStagedBytes(
            phase: .executing, abortNoun: "execution", clearClassification: true, settings: settings
        ) { script, verifiedBytes in
            var acquiredLeaseForInstall: UInt64?
            if script.kind == .install, activeWorkLeaseId == nil {
                switch await acquireWorkLease(Self.reservedLeaseBytes) {
                case .success(let leaseId):
                    activeWorkLeaseId = leaseId
                    acquiredLeaseForInstall = leaseId
                    workLeasePreempted = false
                    workLeaseDenialReason = nil
                case .failure(let denial):
                    installerMessage = "Cannot start Malibu host right now: \(denial.message)"
                    return
                }
            }

            let stagingDir = Launch.layout.support.appendingPathComponent("malibu-staging", isDirectory: true)
            var referralFile: EphemeralSecretFile?
            if script.kind == .install && hasInviteKey {
                do {
                    referralFile = try await Task.detached(priority: .userInitiated) {
                        let key = try ProviderKeychain.malibuInvite.key()
                        return try EphemeralSecretFile.create(secret: key, inDirectory: stagingDir, prefix: "malibu-referral")
                    }.value
                } catch {
                    if let leaseId = acquiredLeaseForInstall { releaseWorkLeaseIfHeld(expectedLeaseId: leaseId) }
                    installerMessage = "Could not stage saved Keychain invite safely: \(error.localizedDescription)"
                    return
                }
            }
            defer { referralFile?.zeroizeAndRemove() }

            var env: [String: String] = ["MACPROVIDER_NO_PROMPT": "1"]
            if let referralFile { env["MACPROVIDER_REFERRAL_CODE_FILE"] = referralFile.url.path }

            let result = await Self.runProcess(
                executablePath: "/bin/bash",
                arguments: ["-s"],
                extraEnvironment: env,
                useCleanInstallerEnv: true,
                stdinData: verifiedBytes,
                timeoutSeconds: 120
            )
            lastCLIAction = nil
            lastCLIExitCode = result.exitCode
            lastCLIOutput = result.combinedOutput
            if script.kind == .install {
                if result.exitCode != 0, let leaseId = acquiredLeaseForInstall {
                    releaseWorkLeaseIfHeld(expectedLeaseId: leaseId)
                }
                let classified = MalibuInstallExitClassifier.classify(
                    exitCode: result.exitCode,
                    repairExistingInstall: localProbe.installDirPresent || localProbe.installManifestPresent
                )
                lastInstallClassification = classified
                installerMessage = classified?.userMessage ?? "\(script.kind.title) finished (exit 0)."
            } else {
                if result.exitCode == 0 {
                    hostDaemonRunning = false
                    hostSummary = nil
                    await syncWorkLease(running: false)
                }
                installerMessage = result.exitCode == 0
                    ? "\(script.kind.title) finished (exit 0)."
                    : "\(script.kind.title) exited with status \(result.exitCode)."
            }
            await refreshLocalHostProbe()
        }
    }

    func discardStagedScript() {
        guard installerPhase == .idle else { return }
        if let path = stagedScript?.stagedPath { unlink(path) }
        stagedScript = nil
        installerMessage = nil
        lastInstallClassification = nil
    }

    func clearForPostureChange() {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if isBreakUIFixture { return }
        #endif
        refreshGen &+= 1
        keychainGen &+= 1
        cliGen &+= 1
        stateRevision &+= 1
        refreshTask?.cancel()
        refreshTask = nil
        isRefreshing = false
        discardStagedScript()
        status = nil
        statsByModel = [:]
        modelsCatalog = nil
        disclosures = .defaultOffline
        lastUpdated = nil
        networkError = nil
        agentRouteFeedback = nil
    }

    // MARK: - Private Network & Swift-6-Safe Subprocess Helpers

    private struct FetchResult: Sendable {
        let statusCode: Int
        let retryAfter: String?
        let data: Data
    }

    private static func fetchJSON(url: URL, maxBytes: Int = 2_000_000) async throws -> FetchResult {
        var req = URLRequest(url: url)
        req.httpMethod = "GET"
        req.setValue("application/json, text/plain;q=0.9", forHTTPHeaderField: "Accept")
        let (data, http) = try await directSession.cloakBoundedData(for: req, maxBytes: maxBytes)
        return FetchResult(
            statusCode: http.statusCode,
            retryAfter: http.value(forHTTPHeaderField: "Retry-After"),
            data: data
        )
    }

    private struct ProcessOutput: Sendable {
        let exitCode: Int32
        let combinedOutput: String
    }

    private static func runProcess(
        executablePath: String,
        arguments: [String],
        extraEnvironment: [String: String],
        useCleanInstallerEnv: Bool = false,
        stdinData: Data?,
        timeoutSeconds: TimeInterval
    ) async -> ProcessOutput {
        await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async {
                continuation.resume(returning: runProcessSync(
                    executablePath: executablePath, arguments: arguments,
                    extraEnvironment: extraEnvironment, useCleanInstallerEnv: useCleanInstallerEnv,
                    stdinData: stdinData, timeoutSeconds: timeoutSeconds
                ))
            }
        }
    }

    private nonisolated static func runProcessSync(
        executablePath: String,
        arguments: [String],
        extraEnvironment: [String: String],
        useCleanInstallerEnv: Bool,
        stdinData: Data?,
        timeoutSeconds: TimeInterval
    ) -> ProcessOutput {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: executablePath)
        process.arguments = arguments

        let homeURL = FileManager.default.homeDirectoryForCurrentUser
        let tempURL = FileManager.default.temporaryDirectory
        if useCleanInstallerEnv {
            process.environment = VerifiedScriptEnvelope.cleanInstallerEnvironment(
                homeDirectory: homeURL, temporaryDirectory: tempURL, extra: extraEnvironment
            )
        } else {
            let home = homeURL.path
            var env: [String: String] = [
                "HOME": home,
                "TMPDIR": tempURL.path,
                "PATH": "\(home)/macprovider:\(home)/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin",
                "LANG": "en_US.UTF-8",
            ]
            for (k, v) in extraEnvironment { env[k] = v }
            process.environment = env
        }

        let outPipe = Pipe()
        process.standardOutput = outPipe
        process.standardError = outPipe
        let inPipe: Pipe? = stdinData != nil ? Pipe() : nil
        process.standardInput = inPipe ?? FileHandle.nullDevice

        do {
            try process.run()
        } catch {
            try? outPipe.fileHandleForReading.close()
            try? outPipe.fileHandleForWriting.close()
            try? inPipe?.fileHandleForReading.close()
            try? inPipe?.fileHandleForWriting.close()
            return ProcessOutput(exitCode: -1, combinedOutput: "Failed to launch \(executablePath): \(error.localizedDescription)")
        }

        try? outPipe.fileHandleForWriting.close()
        try? inPipe?.fileHandleForReading.close()
        if let stdinData, let writeHandle = inPipe?.fileHandleForWriting {
            DispatchQueue.global(qos: .userInitiated).async {
                try? writeHandle.write(contentsOf: stdinData)
                try? writeHandle.close()
            }
        }

        final class Collector: @unchecked Sendable {
            let lock = NSLock()
            var data = Data()
            var truncated = false
        }
        let maxOut = 512 * 1024
        let collector = Collector()
        let readHandle = outPipe.fileHandleForReading
        let readGroup = DispatchGroup()
        readGroup.enter()
        DispatchQueue.global(qos: .userInitiated).async {
            defer {
                try? readHandle.close()
                readGroup.leave()
            }
            while let chunk = try? readHandle.read(upToCount: 16_384), !chunk.isEmpty {
                collector.lock.withLock {
                    if collector.data.count < maxOut {
                        let take = min(chunk.count, maxOut - collector.data.count)
                        collector.data.append(chunk.prefix(take))
                        if take < chunk.count { collector.truncated = true }
                    } else {
                        collector.truncated = true
                    }
                }
            }
        }

        let deadline = Date().addingTimeInterval(timeoutSeconds)
        while process.isRunning && Date() < deadline { Thread.sleep(forTimeInterval: 0.05) }
        if process.isRunning {
            process.terminate()
            Thread.sleep(forTimeInterval: 0.15)
            if process.isRunning { kill(process.processIdentifier, SIGKILL) }
            try? readHandle.close()
            _ = readGroup.wait(timeout: .now() + 0.5)
            return ProcessOutput(exitCode: 124, combinedOutput: "Command timed out after \(Int(timeoutSeconds))s.")
        }

        _ = readGroup.wait(timeout: .now() + 1.0)
        let (data, truncated) = collector.lock.withLock { (collector.data, collector.truncated) }
        var text = String(decoding: data, as: UTF8.self)
        if truncated { text += "\n… (output truncated at 512 KiB)" }
        return ProcessOutput(exitCode: process.terminationStatus, combinedOutput: text)
    }
}
