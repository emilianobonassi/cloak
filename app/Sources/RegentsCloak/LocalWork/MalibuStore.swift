import CloakChat
import CloakControl
import Foundation
import Observation

@MainActor
@Observable
final class MalibuStore {
    struct LocalHostProbe: Equatable, Sendable {
        let cliPath: String?
        let launchAgentInstalled: Bool
        let configInstalled: Bool
        let installDirPresent: Bool
        let checkedAt: Date

        static let empty = LocalHostProbe(
            cliPath: nil,
            launchAgentInstalled: false,
            configInstalled: false,
            installDirPresent: false,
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

    private(set) var isStagingScript = false
    private(set) var isExecutingScript = false
    private(set) var stagedScript: MalibuStagedScript?
    private(set) var installerMessage: String?

    private var refreshTask: Task<Void, Never>?

    private static let directSession = URLSession.cloakEphemeralNoRedirect(
        requestTimeout: 15,
        resourceTimeout: 25
    ) { cfg in
        cfg.httpCookieAcceptPolicy = .never
        cfg.httpShouldSetCookies = false
    }

    init() {
        probeLocalHostFiles()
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

    func probeLocalHostFiles() {
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        let fm = FileManager.default
        let candidates = [
            "\(home)/.local/bin/malibu-cli",
            "\(home)/.local/bin/macprovider-cli",
            "/opt/homebrew/bin/malibu-cli",
            "/usr/local/bin/malibu-cli",
        ]
        let cliPath = candidates.first { fm.isExecutableFile(atPath: $0) }
        let plist = "\(home)/Library/LaunchAgents/live.malibu.provider.plist"
        let cfg = "\(home)/.config/macprovider/config.yaml"
        let dir = "\(home)/macprovider"
        localProbe = LocalHostProbe(
            cliPath: cliPath,
            launchAgentInstalled: fm.fileExists(atPath: plist),
            configInstalled: fm.fileExists(atPath: cfg),
            installDirPresent: fm.fileExists(atPath: dir),
            checkedAt: .now
        )
    }

    func refreshPublicTelemetry(settings: AppSettings) {
        refreshTask?.cancel()
        guard canUseNetwork(settings: settings) else {
            networkError = blockMessage(settings: settings)
            return
        }
        rateLimitGate.clearIfExpired()
        if rateLimitGate.isLimited() {
            let rem = rateLimitGate.remainingSeconds()
            networkError = "Malibu rate limit active — retry in \(rem)s."
            return
        }

        refreshTask = Task { [weak self] in
            guard let self else { return }
            self.isRefreshing = true
            self.networkError = nil
            defer { self.isRefreshing = false }

            do {
                async let statusData = Self.fetchJSON(url: MalibuEndpoints.statusURL)
                async let statsData = Self.fetchJSON(url: MalibuEndpoints.modelStatsURL)
                async let modelsData = Self.fetchJSON(url: MalibuEndpoints.modelsURL)

                let (stRes, statsRes, modRes) = try await (statusData, statsData, modelsData)
                if Task.isCancelled { return }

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
                if (200..<300).contains(stRes.statusCode) {
                    self.status = try? decoder.decode(MalibuStatusResponse.self, from: stRes.data)
                }
                if (200..<300).contains(statsRes.statusCode),
                   let decodedStats = try? decoder.decode(MalibuModelStatsResponse.self, from: statsRes.data)
                {
                    var map: [String: MalibuModelStatRow] = [:]
                    for row in decodedStats.models {
                        map[row.model] = row
                    }
                    self.statsByModel = map
                }
                if (200..<300).contains(modRes.statusCode),
                   let decodedModels = try? decoder.decode(MalibuModelsResponse.self, from: modRes.data)
                {
                    self.modelsCatalog = decodedModels
                    self.disclosures = MalibuDisclosureSummary.evaluate(from: decodedModels)
                }
                self.lastUpdated = .now
            } catch is CancellationError {
                return
            } catch {
                self.networkError = error.localizedDescription
            }
        }
    }

    func runReadOnlyCLI(_ action: MalibuCLIAction, settings: AppSettings) async {
        probeLocalHostFiles()
        guard let executable = localProbe.cliPath else {
            lastCLIAction = action
            lastCLIExitCode = nil
            lastCLIOutput = "malibu-cli / macprovider-cli not found in ~/.local/bin or Homebrew paths."
            return
        }
        if !action.isOfflineSafe && !canUseNetwork(settings: settings) {
            lastCLIAction = action
            lastCLIExitCode = nil
            lastCLIOutput = blockMessage(settings: settings) ?? "Blocked by current security posture."
            return
        }
        isRunningCLI = true
        lastCLIAction = action
        defer { isRunningCLI = false }

        let result = await Self.runProcess(
            executablePath: executable,
            arguments: action.arguments,
            extraEnvironment: [:],
            timeoutSeconds: 15
        )
        lastCLIExitCode = result.exitCode
        lastCLIOutput = result.combinedOutput.isEmpty ? "(no output)" : result.combinedOutput

        if action == .version, result.exitCode == 0 {
            let trimmed = result.combinedOutput.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty { cliVersion = trimmed }
        }
        if action == .statusJSON, result.exitCode == 0 {
            let lower = result.combinedOutput.lowercased()
            hostDaemonRunning = lower.contains("\"running\":true")
                || lower.contains("\"running\": true")
                || lower.contains("\"status\":\"ready\"")
                || lower.contains("\"status\": \"ready\"")
        }
    }

    func stageAndInspectScript(_ kind: MalibuScriptKind, settings: AppSettings) async {
        installerMessage = nil
        stagedScript = nil
        guard canUseNetwork(settings: settings) else {
            installerMessage = blockMessage(settings: settings)
            return
        }
        guard MalibuVerifiedInstaller.validateSourceURL(kind.pinnedURL) else {
            installerMessage = "Refused unapproved script URL."
            return
        }
        isStagingScript = true
        defer { isStagingScript = false }

        do {
            let fetched = try await Self.fetchJSON(url: kind.pinnedURL, maxBytes: MalibuVerifiedInstaller.maxScriptBytes)
            guard (200..<300).contains(fetched.statusCode) else {
                installerMessage = "Failed to fetch \(kind.stagedFilename) (HTTP \(fetched.statusCode))."
                return
            }
            let sha = MalibuVerifiedInstaller.sha256Hex(of: fetched.data)
            let stagingDir = Launch.layout.support.appendingPathComponent("malibu-staging", isDirectory: true)
            if let vals = try? stagingDir.resourceValues(forKeys: [.isSymbolicLinkKey]), vals.isSymbolicLink == true {
                installerMessage = "Refused symlink staging directory."
                return
            }
            try FileManager.default.createDirectory(
                at: stagingDir,
                withIntermediateDirectories: true,
                attributes: [.posixPermissions: 0o700]
            )
            let targetURL = stagingDir.appendingPathComponent(kind.stagedFilename)
            try? FileManager.default.removeItem(at: targetURL)
            try fetched.data.write(to: targetURL, options: .atomic)
            try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: targetURL.path)

            // Stage 2: Syntax check only (`bash -n`), zero execution.
            let syntax = await Self.runProcess(
                executablePath: "/bin/bash",
                arguments: ["-n", targetURL.path],
                extraEnvironment: [:],
                timeoutSeconds: 10
            )
            let syntaxOK = syntax.exitCode == 0

            // Stage 3: Non-destructive `--dry-run` preview when syntax passes.
            let dryRunOutput: String
            if syntaxOK {
                let dry = await Self.runProcess(
                    executablePath: "/bin/bash",
                    arguments: [targetURL.path] + kind.dryRunArguments,
                    extraEnvironment: kind.dryRunEnvironment,
                    timeoutSeconds: 20
                )
                dryRunOutput = dry.combinedOutput.isEmpty
                    ? "Dry-run exited with status \(dry.exitCode)."
                    : dry.combinedOutput
            } else {
                dryRunOutput = "Skipped dry-run because bash -n syntax check failed."
            }

            stagedScript = MalibuStagedScript(
                kind: kind,
                sourceURL: kind.pinnedURL,
                stagedPath: targetURL.path,
                byteCount: fetched.data.count,
                sha256Hex: sha,
                syntaxCheckPassed: syntaxOK,
                syntaxCheckOutput: syntax.combinedOutput,
                dryRunOutput: dryRunOutput,
                previewLines: MalibuVerifiedInstaller.boundedPreview(of: fetched.data)
            )
        } catch {
            installerMessage = "Staging failed: \(error.localizedDescription)"
        }
    }

    /// Stage 4: Re-verifies exact SHA-256 right before human-approved execution (blocks TOCTOU).
    func executeVerifiedStagedScript(settings: AppSettings) async {
        guard let script = stagedScript, script.canExecuteVerified else {
            installerMessage = "Fetch and verify the script first."
            return
        }
        guard canUseNetwork(settings: settings) else {
            installerMessage = blockMessage(settings: settings)
            return
        }
        guard MalibuVerifiedInstaller.verifyStagedFileMatches(
            path: script.stagedPath,
            expectedSHA256Hex: script.sha256Hex
        ) else {
            installerMessage = "Staged script hash changed on disk — execution aborted. Re-fetch to inspect."
            stagedScript = nil
            return
        }

        isExecutingScript = true
        installerMessage = nil
        defer { isExecutingScript = false }

        let env = script.kind == .uninstall ? ["MACPROVIDER_NO_PROMPT": "1"] : [:]
        let result = await Self.runProcess(
            executablePath: "/bin/bash",
            arguments: [script.stagedPath],
            extraEnvironment: env,
            timeoutSeconds: 120
        )
        lastCLIAction = nil
        lastCLIExitCode = result.exitCode
        lastCLIOutput = result.combinedOutput
        installerMessage = result.exitCode == 0
            ? "\(script.kind.title) finished (exit 0)."
            : "\(script.kind.title) exited with status \(result.exitCode)."
        probeLocalHostFiles()
    }

    func discardStagedScript() {
        if let path = stagedScript?.stagedPath {
            try? FileManager.default.removeItem(atPath: path)
        }
        stagedScript = nil
        installerMessage = nil
    }

    func clearForPostureChange() {
        refreshTask?.cancel()
        refreshTask = nil
        isRefreshing = false
        stagedScript = nil
    }

    // MARK: - Private Network & Process Helpers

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
        timeoutSeconds: TimeInterval
    ) async -> ProcessOutput {
        await Task.detached(priority: .userInitiated) {
            let process = Process()
            process.executableURL = URL(fileURLWithPath: executablePath)
            process.arguments = arguments

            let home = FileManager.default.homeDirectoryForCurrentUser.path
            var env: [String: String] = [
                "HOME": home,
                "PATH": "\(home)/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin",
                "LANG": "en_US.UTF-8",
            ]
            for (k, v) in extraEnvironment { env[k] = v }
            process.environment = env

            let pipe = Pipe()
            process.standardOutput = pipe
            process.standardError = pipe
            process.standardInput = FileHandle.nullDevice

            do {
                try process.run()
            } catch {
                return ProcessOutput(exitCode: -1, combinedOutput: "Failed to launch \(executablePath): \(error.localizedDescription)")
            }

            // Drain pipe concurrently so outputs >64 KiB never deadlock while waiting for process exit.
            let maxOut = 512 * 1024
            let readHandle = pipe.fileHandleForReading
            final class Box: @unchecked Sendable { var data = Data() }
            let box = Box()
            let readGroup = DispatchGroup()
            readGroup.enter()
            DispatchQueue.global(qos: .userInitiated).async {
                defer { readGroup.leave() }
                while box.data.count < maxOut {
                    let remaining = maxOut - box.data.count
                    guard let chunk = try? readHandle.read(upToCount: min(remaining, 16_384)), !chunk.isEmpty else {
                        break
                    }
                    box.data.append(chunk)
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
            let text = String(decoding: box.data, as: UTF8.self)
            return ProcessOutput(exitCode: process.terminationStatus, combinedOutput: text)
        }.value
    }
}
