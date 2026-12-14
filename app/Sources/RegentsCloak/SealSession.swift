#if CLOAK_DEV_PRIVATE_FUNDS
import AppKit
import CloakChat
import CloakControl
import CloakFFI
import CloakSupervisor
import Foundation
import Observation
import UniformTypeIdentifiers

@MainActor
@Observable
final class SealSession {
    private static var _shared: SealSession?
    static var ifInitialized: SealSession? { _shared }

    static var shared: SealSession {
        if let existing = _shared { return existing }
        let created = SealSession()
        _shared = created
        return created
    }

    var registry: SealRegistryDTO?
    var balanceSnapshot: SealBalanceSnapshotDTO?
    var verifiedBinary: SealPinnedBinary?
    var backupState: SealBackupState = .requiredBeforeDeposits
    var sendKind: SealPaymentKind = .reclaimable7Day
    var sendRecipient = ""
    var sendAddressCheck: SealAddressSummaryDTO?
    var sendAddressError: String?
    var sendPositionSpec = "0x94a9D9AC8a22534E3FaCa9F4e7F2E2cf85d5E4C8:aave"
    var sendAmountAtomic = ""
    var depositPositionSpec = "0x94a9D9AC8a22534E3FaCa9F4e7F2E2cf85d5E4C8:aave"
    var depositAmountAtomic = ""
    var depositIntent: SealDepositBridgeIntent?
    var rfqPreview = SealRfqQuoteSummary(
        sellPosition: "0x94a9D9AC8a22534E3FaCa9F4e7F2E2cf85d5E4C8:aave",
        buyPosition: "0xFF34B3d4Aee8ddCd6F9AFFFB6Fe49bD371b8a357:aave",
        shares: "5000000",
        toPrecommitment: "0x" + String(repeating: "11", count: 32),
        tradeHash: "0x" + String(repeating: "22", count: 32),
        deadline: UInt64(Date.now.timeIntervalSince1970) + 3_600
    )
    var lastInvocation: SealCliInvocationDTO?
    var statusMessage: String?
    var errorMessage: String?
    var isBusy = false

    var workDirectory: URL {
        Launch.layout.support.appending(path: "seal-sepolia-dev", directoryHint: .isDirectory)
    }

    var selectedDepositPosition: SealPositionDTO? {
        registry?.positions.first { $0.cliSpec == depositPositionSpec }
    }

    var selectedSendPosition: SealPositionDTO? {
        registry?.positions.first { $0.cliSpec == sendPositionSpec }
    }

    var networkPosture: SealNetworkPosture {
        let settings = AppSettings.standard
        let torSocket = Launch.supervisor.phase == .running ? Launch.supervisor.torSocket : nil
        return SealNetworkPosture.evaluate(
            isLocalOnly: settings.effectiveSecurityProfile == .localOnly,
            offlineEnforced: settings.offlineSessionEnforced,
            torEnabled: settings.tokenTor,
            torProxy: torSocket
        )
    }

    private init() {
        PrivateFundsLifecycle.shared.registerAdapter(.init(
            id: "seal",
            deactivate: { [weak self] _ in
                self?.teardownVolatileState()
            },
            profileChanged: { [weak self] _ in
                guard let self, !self.networkPosture.isAllowed else { return }
                self.teardownVolatileState()
            },
            stopForQuit: { [weak self] in
                self?.teardownVolatileState()
            }
        ))
    }

    func teardownVolatileState() {
        isBusy = false
        balanceSnapshot = nil
        sendRecipient = ""
        sendAddressCheck = nil
        sendAddressError = nil
        sendAmountAtomic = ""
        depositAmountAtomic = ""
        depositIntent = nil
        lastInvocation = nil
        statusMessage = nil
        errorMessage = nil
    }

    func enableTorAndStart() {
        let settings = AppSettings.standard
        guard settings.effectiveSecurityProfile != .localOnly,
              !settings.offlineSessionEnforced
        else {
            errorMessage = "Turn off Local Only or Strict Offline Session in Settings before starting Tor."
            return
        }
        settings.tokenTor = true
        _ = Launch.supervisor.send(.start)
        errorMessage = nil
        statusMessage = "Starting Cloak's private Tor connection…"
    }

    func loadRegistry() async {
        struct Params: Encodable, Sendable {
            let hostRamBytes: UInt64
        }
        let ram = ProcessInfo.processInfo.physicalMemory
        if let loaded: SealRegistryDTO = try? await CloakFFI.invokeDetached(
            "seal.registry",
            params: Params(hostRamBytes: ram)
        ) {
            registry = loaded
        }
        await CloakFundedWalletsStore.shared.ensureLocalPersonaAddressesLoaded()
    }

    func validateRecipientAddress() async {
        let trimmed = sendRecipient.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            sendAddressCheck = nil
            sendAddressError = nil
            return
        }
        struct Params: Encodable, Sendable {
            let address: String
        }
        do {
            sendAddressCheck = try await CloakFFI.invokeDetached(
                "seal.validate_address",
                params: Params(address: trimmed)
            )
            sendAddressError = nil
        } catch {
            sendAddressCheck = nil
            sendAddressError = error.localizedDescription
        }
    }

    func prepareDepositBridge() {
        guard let pos = selectedDepositPosition else {
            errorMessage = "Choose a Sepolia asset first."
            return
        }
        guard let funding = CloakFundedWalletsStore.shared.knownPersonaAddresses().first?.address else {
            errorMessage = "Open Wallet Signer first so Cloak can pick your funding wallet."
            return
        }
        let pool = registry?.pool ?? "0x0B81B27C1F6Be9e38e3c26a1704733a8605525d3"
        guard let intent = SealDepositBridgeIntent.build(
            position: pos,
            amountAtomic: depositAmountAtomic,
            fundingAddress: funding,
            poolAddress: pool
        ) else {
            errorMessage = "Enter a positive atomic base-unit amount to shield on Sepolia."
            return
        }
        depositIntent = intent
        errorMessage = nil
        statusMessage = "Prepared Sepolia deposit preview from \(ShieldedWalletAddress.short(funding))."
    }

    func stagePinnedBinary(expectedSha256: String) {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.prompt = "Verify Binary"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do {
            let verified = try SealPinnedBinary.verify(at: url, expectedSha256Hex: expectedSha256)
            verifiedBinary = verified
            errorMessage = nil
            statusMessage = "Verified SEAL binary (\(verified.sha256Hex.prefix(12))…)."
        } catch {
            verifiedBinary = nil
            errorMessage = error.localizedDescription
        }
    }

    func planPrivateSend(execute: Bool) async {
        guard case .ready(let torSocketPath) = networkPosture else {
            errorMessage = networkPosture.label
            return
        }
        guard !isBusy else { return }
        if execute && verifiedBinary == nil {
            errorMessage =
                "Verify a pinned seal runtime binary under Advanced & Worker Details before sending."
            return
        }
        isBusy = true
        defer { isBusy = false }

        do {
            if execute {
                try await OwnerAuth.authenticateForSigning(
                    reason: "send private SEAL payment on Sepolia",
                    bypassGrace: true
                )
                if Launch.supervisor.loadedLocalModel != nil {
                    Launch.supervisor.unloadLocalModels()
                }
            }

            let torBridge: SealTorLoopbackBridge? = execute
                ? try await SealTorLoopbackBridge.start(unixSocketPath: torSocketPath)
                : nil
            defer { torBridge?.stop() }

            let proxyURL = torBridge?.socks5hURL ?? "unix:\(torSocketPath)"
            let workDir = workDirectory
            try SealSandboxedRunner.prepareOwnerOnlyWorkDirectory(workDir)

            struct SendAction: Encodable, Sendable {
                let kind = "payment_send"
                let position: String
                let shares: String
                let recipient_seal: String
                let output_path: String
                let direct_final: Bool
                let execute: Bool
            }
            struct PlanParams: Encodable, Sendable {
                let action: SendAction
                let securityProfile: String
                let offlineSessionEnforced: Bool
                let torSocksProxy: String
                let rpcUrl: String
                let configPath: String
                let dbPath: String
                let keyFile: String
                let workDir: String
                let touchIdConfirmed: Bool
                let hostRamBytes: UInt64
            }

            let settings = AppSettings.standard
            let invocation: SealCliInvocationDTO = try await CloakFFI.invokeDetached(
                "seal.plan_command",
                params: PlanParams(
                    action: SendAction(
                        position: sendPositionSpec,
                        shares: sendAmountAtomic.trimmingCharacters(in: .whitespacesAndNewlines),
                        recipient_seal: sendRecipient.trimmingCharacters(in: .whitespacesAndNewlines),
                        output_path: workDir.appending(path: "payment-out.json").path,
                        direct_final: sendKind.isDirectFinal,
                        execute: execute
                    ),
                    securityProfile: settings.effectiveSecurityProfile.rawValue,
                    offlineSessionEnforced: settings.offlineSessionEnforced,
                    torSocksProxy: proxyURL,
                    rpcUrl: registry?.defaultRpcUrl ?? "https://ethereum-sepolia-rpc.publicnode.com",
                    configPath: workDir.appending(path: "testnet-config.json").path,
                    dbPath: workDir.appending(path: "seal-wallet.json").path,
                    keyFile: workDir.appending(path: "sepolia-signer.key").path,
                    workDir: workDir.path,
                    touchIdConfirmed: execute,
                    hostRamBytes: ProcessInfo.processInfo.physicalMemory
                )
            )
            lastInvocation = invocation

            guard execute, let binary = verifiedBinary else {
                errorMessage = nil
                statusMessage = "Dry-run plan checked locally (no transaction sent, no binary executed)."
                return
            }

            let (exitCode, stdout) = try await Task.detached(priority: .userInitiated) {
                try SealSandboxedRunner.run(
                    binary: binary,
                    invocation: invocation,
                    workDirectory: workDir,
                    timeoutSeconds: 120
                )
            }.value

            struct ParseParams: Encodable, Sendable {
                let rawStdout: String
            }
            let rawStdout = String(decoding: stdout, as: UTF8.self)
            if !rawStdout.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                let _: SealOpaqueEnvelopeDTO = try await CloakFFI.invokeDetached(
                    "seal.parse_envelope",
                    params: ParseParams(rawStdout: rawStdout)
                )
            } else if exitCode == 0 {
                throw SealSandboxedRunner.RunnerError.launchFailed(
                    "SEAL worker exited without emitting a JSON envelope."
                )
            }
            guard exitCode == 0 else {
                throw SealSandboxedRunner.RunnerError.launchFailed(
                    "SEAL worker exited with status \(exitCode)."
                )
            }
            backupState = .staleAfterActivity(reason: "private payment sent")
            errorMessage = nil
            statusMessage = "Private payment completed inside sandbox. Export an updated backup."
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    func exportEncryptedBackup() async {
        guard !isBusy else { return }
        guard let binary = verifiedBinary else {
            errorMessage =
                "Verify a pinned seal runtime binary under Advanced & Worker Details before exporting a real encrypted backup."
            return
        }
        isBusy = true
        defer { isBusy = false }

        do {
            try await OwnerAuth.authenticateForSigning(
                reason: "export encrypted SEAL account backup (0600)",
                bypassGrace: true
            )
            let panel = NSSavePanel()
            panel.nameFieldStringValue = "seal-sepolia-backup.json"
            panel.allowedContentTypes = [.json]
            guard panel.runModal() == .OK, let dest = panel.url else { return }

            let workDir = workDirectory
            try SealSandboxedRunner.prepareOwnerOnlyWorkDirectory(workDir)
            let stagingURL = workDir.appending(path: "seal-export-\(UUID().uuidString).json")
            defer { try? FileManager.default.removeItem(at: stagingURL) }

            struct ExportAction: Encodable, Sendable {
                let kind = "account_export"
                let output_path: String
            }
            struct PlanParams: Encodable, Sendable {
                let action: ExportAction
                let securityProfile: String
                let offlineSessionEnforced: Bool
                let torSocksProxy: String?
                let rpcUrl: String
                let configPath: String
                let dbPath: String
                let keyFile: String
                let workDir: String
                let touchIdConfirmed: Bool
                let hostRamBytes: UInt64
            }

            let settings = AppSettings.standard
            let invocation: SealCliInvocationDTO = try await CloakFFI.invokeDetached(
                "seal.plan_command",
                params: PlanParams(
                    action: ExportAction(output_path: stagingURL.path),
                    securityProfile: settings.effectiveSecurityProfile.rawValue,
                    offlineSessionEnforced: settings.offlineSessionEnforced,
                    torSocksProxy: nil,
                    rpcUrl: registry?.defaultRpcUrl ?? "https://ethereum-sepolia-rpc.publicnode.com",
                    configPath: workDir.appending(path: "testnet-config.json").path,
                    dbPath: workDir.appending(path: "seal-wallet.json").path,
                    keyFile: workDir.appending(path: "sepolia-signer.key").path,
                    workDir: workDir.path,
                    touchIdConfirmed: true,
                    hostRamBytes: ProcessInfo.processInfo.physicalMemory
                )
            )

            let (exitCode, stdout) = try await Task.detached(priority: .userInitiated) {
                try SealSandboxedRunner.run(
                    binary: binary,
                    invocation: invocation,
                    workDirectory: workDir,
                    timeoutSeconds: 30
                )
            }.value

            struct ParseParams: Encodable, Sendable {
                let rawStdout: String
            }
            let rawStdout = String(decoding: stdout, as: UTF8.self)
            if !rawStdout.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                let _: SealOpaqueEnvelopeDTO = try await CloakFFI.invokeDetached(
                    "seal.parse_envelope",
                    params: ParseParams(rawStdout: rawStdout)
                )
            }
            guard exitCode == 0 else {
                throw SealSandboxedRunner.RunnerError.launchFailed(
                    "SEAL backup export failed with exit status \(exitCode)."
                )
            }

            let exportedBytes = try SealSandboxedRunner.readOwnerFileNoFollow(
                at: stagingURL,
                maxBytes: 4_194_304
            )
            struct WriteBackupParams: Encodable, Sendable {
                let destPath: String
                let payloadBase64: String
            }
            let receipt: SealBackupReceiptDTO = try await CloakFFI.invokeDetached(
                "seal.write_backup",
                params: WriteBackupParams(
                    destPath: dest.path,
                    payloadBase64: exportedBytes.base64EncodedString()
                )
            )
            backupState = .verified(
                path: receipt.path,
                sha256Prefix: String(receipt.sha256Hex.prefix(12)),
                exportedAt: .now
            )
            errorMessage = nil
            statusMessage = "Encrypted backup saved privately (\(receipt.bytes) B, mode 0600)."
        } catch {
            errorMessage = error.localizedDescription
        }
    }
}
#endif
