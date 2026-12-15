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

    private var refreshTask: Task<Void, Never>?
    private var refreshGen: UInt64 = 0
    private var probeGeneration: UInt64 = 0
    @ObservationIgnored private let acquireWorkLease: @MainActor (UInt64) async -> Result<UInt64, WorkLeaseFailure>
    @ObservationIgnored private let releaseWorkLease: @MainActor (UInt64) -> Void
    private var activeWorkLeaseId: UInt64?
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
        self.status = status; self.statsByModel = statsByModel; self.modelsCatalog = modelsCatalog
        self.disclosures = disclosures; self.lastUpdated = lastUpdated; self.networkError = networkError
        if let retry = rateLimitRetryAfter {
            _ = MalibuPostureGate.applyRateLimitIfNeeded(statusCode: 429, retryAfterHeader: retry, gate: &rateLimitGate)
        }
        self.localProbe = localProbe; self.hasInviteKey = hasInviteKey; self.hasApiKey = hasApiKey
        self.lastCLIAction = lastCLIAction; self.lastCLIOutput = lastCLIOutput; self.lastCLIExitCode = lastCLIExitCode
        self.cliVersion = cliVersion; self.hostDaemonRunning = hostDaemonRunning
        self.stagedScript = stagedScript; self.installerMessage = installerMessage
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
        workLeaseDeniedDuringProbe = true
        installerMessage = "Malibu host cannot be auto-paused by Cloak yet; stop the Malibu host manually to free unified memory for local AI."
    }

    private func releaseWorkLeaseIfHeld(expectedLeaseId: UInt64? = nil) {
        guard let leaseId = activeWorkLeaseId else { return }
        if let expectedLeaseId, expectedLeaseId != leaseId { return }
        activeWorkLeaseId = nil
        releaseWorkLease(leaseId)
    }

    private func syncWorkLease(running: Bool, fromStatusProbe: Bool = false) async {
        if running {
            guard activeWorkLeaseId == nil else { return }
            if fromStatusProbe && workLeaseDeniedDuringProbe { return }
            switch await acquireWorkLease(4 * 1_073_741_824) {
            case .success(let leaseId):
                activeWorkLeaseId = leaseId
                workLeaseDeniedDuringProbe = false
            case .failure(let denial):
                workLeaseDeniedDuringProbe = true
                installerMessage = "Malibu host is running outside Cloak's memory budget (\(denial.message)); stop Malibu manually to free unified memory."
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

    func refreshKeychainPresence() async {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if isBreakUIFixture { return }
        #endif
        let invitePresent = (try? await ProviderKeychain.malibuInvite.has()) ?? false
        let apiPresent = (try? await ProviderKeychain.malibu.has()) ?? false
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
                hasInviteKey = true
                return .success(())
            } catch {
                return .failure(.keychainFailure(error.localizedDescription))
            }
        }
    }

    func removeInviteKey() async {
        try? await ProviderKeychain.malibuInvite.remove()
        hasInviteKey = false
    }

    /// Offloads local filesystem checks off `@MainActor` with monotonic generation guarding.
    func refreshLocalHostProbe() async {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if isBreakUIFixture { return }
        #endif
        probeGeneration &+= 1
        let gen = probeGeneration
        let probed = await Task.detached(priority: .utility) {
            Self.probeLocalHostFilesSync()
        }.value
        guard gen == probeGeneration else { return }
        localProbe = probed
    }

    private nonisolated static func probeLocalHostFilesSync() -> LocalHostProbe {
        let homeURL = FileManager.default.homeDirectoryForCurrentUser
        let home = homeURL.path
        let fm = FileManager.default
        let binaryProbe = MalibuHostResolver.resolve(homeDirectory: homeURL)
        let plist = "\(home)/Library/LaunchAgents/live.malibu.provider.plist"
        let cfg = "\(home)/.config/macprovider/config.yaml"
        let dir = "\(home)/macprovider"
        let manifest = "\(home)/Library/Application Support/macprovider/install_manifest.json"
        let sockURL = MalibuHostResolver.controlSocketURL()
        return LocalHostProbe(
            binaryProbe: binaryProbe,
            launchAgentInstalled: fm.fileExists(atPath: plist),
            configInstalled: fm.fileExists(atPath: cfg),
            installDirPresent: fm.fileExists(atPath: dir),
            installManifestPresent: fm.fileExists(atPath: manifest),
            controlSocketPresent: WorkControlSocketPath.isVerifiedOwnerSocket(at: sockURL),
            checkedAt: .now
        )
    }

    func refreshPublicTelemetry(settings: AppSettings) {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if isBreakUIFixture { return }
        #endif
        refreshTask?.cancel()
        refreshGen &+= 1
        let gen = refreshGen
        guard canUseNetwork(settings: settings) else {
            isRefreshing = false
            networkError = blockMessage(settings: settings)
            return
        }
        rateLimitGate.clearIfExpired()
        if rateLimitGate.isLimited() {
            isRefreshing = false
            let rem = rateLimitGate.remainingSeconds()
            networkError = "Malibu rate limit active — retry in \(rem)s."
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
                guard !Task.isCancelled, self.refreshGen == gen else { return }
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
                var anyOK = false, errors: [String] = []
                func decode<T: Decodable>(_ type: T.Type, _ res: FetchResult, _ name: String) -> T? {
                    guard (200..<300).contains(res.statusCode) else { errors.append("\(name) HTTP \(res.statusCode)"); return nil }
                    guard let value = try? decoder.decode(type, from: res.data) else { errors.append("\(name) decode failed"); return nil }
                    anyOK = true; return value
                }
                if let s = decode(MalibuStatusResponse.self, stRes, "status") { self.status = s }
                if let stats = decode(MalibuModelStatsResponse.self, statsRes, "stats") {
                    self.statsByModel = Dictionary(stats.models.map { ($0.model, $0) }, uniquingKeysWith: { _, latest in latest })
                }
                if let mods = decode(MalibuModelsResponse.self, modRes, "models") {
                    self.modelsCatalog = mods; self.disclosures = MalibuDisclosureSummary.evaluate(from: mods)
                }
                if anyOK { self.lastUpdated = .now }
                if !errors.isEmpty { self.networkError = "Malibu telemetry incomplete: \(errors.joined(separator: ", "))." }
            } catch is CancellationError {
                return
            } catch {
                guard !Task.isCancelled, self.refreshGen == gen else { return }
                self.networkError = error.localizedDescription
            }
        }
    }

    func runReadOnlyCLI(_ action: MalibuCLIAction, settings: AppSettings) async {
        guard !isRunningCLI else { return }
        isRunningCLI = true
        lastCLIAction = action
        defer { isRunningCLI = false }
        await refreshLocalHostProbe()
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
        lastCLIExitCode = result.exitCode
        lastCLIOutput = result.combinedOutput.isEmpty ? "(no output)" : result.combinedOutput

        if action == .version, result.exitCode == 0,
           let line = result.combinedOutput.split(whereSeparator: \.isNewline).map({ $0.trimmingCharacters(in: .whitespacesAndNewlines) }).first(where: { !$0.isEmpty }) {
            cliVersion = line
        }
        if action == .statusJSON, result.exitCode == 0 {
            let lower = result.combinedOutput.lowercased()
            let running = lower.contains("\"running\":true")
                || lower.contains("\"running\": true")
                || lower.contains("\"status\":\"ready\"")
                || lower.contains("\"status\": \"ready\"")
            hostDaemonRunning = running
            await syncWorkLease(running: running, fromStatusProbe: true)
        }
    }

    /// Stage 1 & 2 ONLY: Fetch from pinned origin, atomically write `0600` via `O_NOFOLLOW`, compute SHA-256,
    /// and run parse-only `bash -n -s` over verified in-memory bytes. NEVER executes the script during Fetch & Inspect.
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
        defer { if installerPhase == .staging { installerPhase = .idle } }

        do {
            let fetched = try await Self.fetchJSON(url: kind.pinnedURL, maxBytes: MalibuVerifiedInstaller.maxScriptBytes)
            guard canUseNetwork(settings: settings) else {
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
                    data: fetched.data,
                    toDirectory: stagingDir,
                    filename: kind.stagedFilename
                )
            }.value

            // Stage 2: Parse-only syntax check (`bash -n -s` over verified in-memory bytes — ZERO execution).
            let syntax = await Self.runProcess(
                executablePath: "/bin/bash",
                arguments: ["-n", "-s"],
                extraEnvironment: [:],
                useCleanInstallerEnv: true,
                stdinData: fetched.data,
                timeoutSeconds: 10
            )
            let syntaxOK = syntax.exitCode == 0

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

    /// Stage 3 (Explicit Human-Approved Dry-Run): Re-reads & verifies exact staged bytes into memory via `O_NOFOLLOW`,
    /// then pipes verified bytes to `/bin/bash -s -- --dry-run` (zero verify->close->exec path TOCTOU).
    func runVerifiedDryRun(settings: AppSettings) async {
        guard installerPhase == .idle else { return }
        guard let script = stagedScript, script.canExecuteVerified else {
            installerMessage = "Fetch and verify the script first."
            return
        }
        guard canUseNetwork(settings: settings) else {
            installerMessage = blockMessage(settings: settings)
            return
        }
        installerPhase = .dryRunning
        installerMessage = nil
        defer { if installerPhase == .dryRunning { installerPhase = .idle } }
        let path = script.stagedPath
        let expectedSHA = script.sha256Hex
        let verifiedBytes = await Task.detached(priority: .userInitiated) {
            MalibuVerifiedInstaller.readVerifiedStagedBytes(path: path, expectedSHA256Hex: expectedSHA)
        }.value
        guard let verifiedBytes else {
            installerMessage = "Staged script hash changed on disk — dry-run aborted. Re-fetch to inspect."
            discardStagedScript()
            return
        }
        guard canUseNetwork(settings: settings) else {
            installerMessage = blockMessage(settings: settings)
            return
        }

        let dry = await Self.runProcess(
            executablePath: "/bin/bash",
            arguments: ["-s", "--"] + script.kind.dryRunArguments,
            extraEnvironment: script.kind.dryRunEnvironment,
            useCleanInstallerEnv: true,
            stdinData: verifiedBytes,
            timeoutSeconds: 20
        )
        let output = dry.combinedOutput.isEmpty
            ? "Dry-run exited with status \(dry.exitCode)."
            : dry.combinedOutput
        stagedScript = MalibuStagedScript(
            kind: script.kind,
            sourceURL: script.sourceURL,
            stagedPath: script.stagedPath,
            byteCount: script.byteCount,
            sha256Hex: script.sha256Hex,
            syntaxCheckPassed: script.syntaxCheckPassed,
            syntaxCheckOutput: script.syntaxCheckOutput,
            dryRunOutput: output,
            previewLines: script.previewLines,
            fetchedAt: script.fetchedAt
        )
        installerMessage = "Verified dry-run completed (exit \(dry.exitCode))."
    }

    /// Stage 4 (Explicit Human-Approved Execution): Re-reads & verifies exact staged bytes via `O_NOFOLLOW`,
    /// pipes verified in-memory bytes directly to `/bin/bash -s` under a stripped non-inherited environment,
    /// and when installing with a Keychain invite key, hands it off via an ephemeral `0600` `MACPROVIDER_REFERRAL_CODE_FILE`
    /// that is zeroized and unlinked immediately on exit.
    func executeVerifiedStagedScript(settings: AppSettings) async {
        guard installerPhase == .idle else { return }
        guard let script = stagedScript, script.canExecuteVerified else {
            installerMessage = "Fetch and verify the script first."
            return
        }
        guard canUseNetwork(settings: settings) else {
            installerMessage = blockMessage(settings: settings)
            return
        }
        installerPhase = .executing
        installerMessage = nil
        lastInstallClassification = nil
        defer { if installerPhase == .executing { installerPhase = .idle } }
        let path = script.stagedPath
        let expectedSHA = script.sha256Hex
        let verifiedBytes = await Task.detached(priority: .userInitiated) {
            MalibuVerifiedInstaller.readVerifiedStagedBytes(path: path, expectedSHA256Hex: expectedSHA)
        }.value
        guard let verifiedBytes else {
            installerMessage = "Staged script hash changed on disk — execution aborted. Re-fetch to inspect."
            discardStagedScript()
            return
        }
        guard canUseNetwork(settings: settings) else {
            installerMessage = blockMessage(settings: settings)
            return
        }
        var acquiredLeaseForInstall: UInt64?
        if script.kind == .install, activeWorkLeaseId == nil {
            switch await acquireWorkLease(4 * 1_073_741_824) {
            case .success(let leaseId):
                activeWorkLeaseId = leaseId
                acquiredLeaseForInstall = leaseId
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
                    return try EphemeralSecretFile.create(
                        secret: key,
                        inDirectory: stagingDir,
                        prefix: "malibu-referral"
                    )
                }.value
            } catch {
                if let leaseId = acquiredLeaseForInstall {
                    releaseWorkLeaseIfHeld(expectedLeaseId: leaseId)
                }
                installerMessage = "Could not stage saved Keychain invite safely: \(error.localizedDescription)"
                return
            }
        }
        defer {
            referralFile?.zeroizeAndRemove()
        }

        var env: [String: String] = ["MACPROVIDER_NO_PROMPT": "1"]
        if let referralFile {
            env["MACPROVIDER_REFERRAL_CODE_FILE"] = referralFile.url.path
        }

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
                await syncWorkLease(running: false)
            }
            installerMessage = result.exitCode == 0
                ? "\(script.kind.title) finished (exit 0)."
                : "\(script.kind.title) exited with status \(result.exitCode)."
        }
        await refreshLocalHostProbe()
    }

    func discardStagedScript() {
        guard installerPhase == .idle else { return }
        if let path = stagedScript?.stagedPath {
            unlink(path)
        }
        stagedScript = nil
        installerMessage = nil
        lastInstallClassification = nil
    }

    func clearForPostureChange() {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if isBreakUIFixture { return }
        #endif
        refreshGen &+= 1
        refreshTask?.cancel()
        refreshTask = nil
        isRefreshing = false
        // Do NOT release an active Malibu work lease here: changing settings or clearing view
        // telemetry does not stop an external Malibu host daemon.
        discardStagedScript()
        status = nil
        statsByModel = [:]
        modelsCatalog = nil
        disclosures = .defaultOffline
        lastUpdated = nil
        networkError = nil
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
                let output = runProcessSync(
                    executablePath: executablePath,
                    arguments: arguments,
                    extraEnvironment: extraEnvironment,
                    useCleanInstallerEnv: useCleanInstallerEnv,
                    stdinData: stdinData,
                    timeoutSeconds: timeoutSeconds
                )
                continuation.resume(returning: output)
            }
        }
    }

    /// Synchronous blocking subprocess helper executed strictly on a GCD worker thread (never in a Swift async task):
    /// - Closes parent's write end of output pipe immediately after `run()`.
    /// - Feeds `stdinData` asynchronously and closes stdin pipe so scripts >64 KiB never deadlock.
    /// - Drains stdout/stderr to EOF under `NSLock`, discarding bytes past `512 KiB` so noisy children never deadlock.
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
        let home = homeURL.path
        if useCleanInstallerEnv {
            process.environment = VerifiedScriptEnvelope.cleanInstallerEnvironment(
                homeDirectory: homeURL,
                temporaryDirectory: tempURL,
                extra: extraEnvironment
            )
        } else {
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

        let inPipe: Pipe?
        if stdinData != nil {
            let p = Pipe()
            process.standardInput = p
            inPipe = p
        } else {
            process.standardInput = FileHandle.nullDevice
            inPipe = nil
        }

        do {
            try process.run()
        } catch {
            try? outPipe.fileHandleForReading.close()
            try? outPipe.fileHandleForWriting.close()
            if let inPipe {
                try? inPipe.fileHandleForReading.close()
                try? inPipe.fileHandleForWriting.close()
            }
            return ProcessOutput(exitCode: -1, combinedOutput: "Failed to launch \(executablePath): \(error.localizedDescription)")
        }

        // Close parent's unused pipe ends immediately so EOF propagates cleanly.
        try? outPipe.fileHandleForWriting.close()
        if let inPipe {
            try? inPipe.fileHandleForReading.close()
        }

        if let stdinData, let inPipe {
            let writeHandle = inPipe.fileHandleForWriting
            DispatchQueue.global(qos: .userInitiated).async {
                try? writeHandle.write(contentsOf: stdinData)
                try? writeHandle.close()
            }
        }

        final class LockedBuffer: @unchecked Sendable {
            private let lock = NSLock()
            private var data = Data()
            private var truncated = false
            private let cap: Int

            init(cap: Int) { self.cap = cap }

            func append(_ chunk: Data) {
                lock.lock()
                defer { lock.unlock() }
                if data.count < cap {
                    let take = min(chunk.count, cap - data.count)
                    data.append(chunk.prefix(take))
                    if take < chunk.count { truncated = true }
                } else {
                    truncated = true
                }
            }

            func snapshot() -> (data: Data, truncated: Bool) {
                lock.lock()
                defer { lock.unlock() }
                return (data, truncated)
            }
        }

        let maxOut = 512 * 1024
        let buffer = LockedBuffer(cap: maxOut)
        let readHandle = outPipe.fileHandleForReading
        let readGroup = DispatchGroup()
        readGroup.enter()
        DispatchQueue.global(qos: .userInitiated).async {
            defer {
                try? readHandle.close()
                readGroup.leave()
            }
            // Keep draining to true EOF even past `maxOut` so noisy children never deadlock on a full pipe.
            while let chunk = try? readHandle.read(upToCount: 16_384), !chunk.isEmpty {
                buffer.append(chunk)
            }
        }

        let deadline = Date().addingTimeInterval(timeoutSeconds)
        while process.isRunning && Date() < deadline {
            Thread.sleep(forTimeInterval: 0.05)
        }
        if process.isRunning {
            process.terminate()
            Thread.sleep(forTimeInterval: 0.15)
            if process.isRunning { kill(process.processIdentifier, SIGKILL) }
            try? readHandle.close()
            _ = readGroup.wait(timeout: .now() + 0.5)
            return ProcessOutput(exitCode: 124, combinedOutput: "Command timed out after \(Int(timeoutSeconds))s.")
        }

        _ = readGroup.wait(timeout: .now() + 1.0)
        let snap = buffer.snapshot()
        var text = String(decoding: snap.data, as: UTF8.self)
        if snap.truncated {
            text += "\n… (output truncated at 512 KiB)"
        }
        return ProcessOutput(exitCode: process.terminationStatus, combinedOutput: text)
    }
}
