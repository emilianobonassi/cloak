#if CLOAK_DEV_PRIVATE_FUNDS
import AppKit
import CloakChat
import CloakControl
import CloakFFI
import CloakSupervisor
import Foundation
import Observation
import UniformTypeIdentifiers

private struct SealExecParams<A: Encodable & Sendable>: Encodable, Sendable {
    let action: A
    let binaryPath: String
    let expectedBinarySha256: String
    let workDir: String
    let securityProfile: String
    let offlineSessionEnforced: Bool
    let torSocksProxy: String?
    let rpcUrl: String
    let signerKeyHex: String
    let recoveryWords: String?
    let backupDestPath: String?
    let touchIdConfirmed: Bool
    let hostRamBytes: UInt64
    let timeoutSecs: UInt64
}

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

    private enum DefaultsKey {
        static let binaryPath = "cloak.seal.verifiedBinaryPath"
        static let binarySha = "cloak.seal.verifiedBinarySha256"
    }

    var registry: SealRegistryDTO?
    var balanceSnapshot: SealBalanceSnapshotDTO?
    var verifiedBinary: SealPinnedBinary?
    var signerAddress: String?
    var ownPaymentAddress: String?
    var oneTimeRecoveryWords: String?
    var importWordsInput = ""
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
    var pendingDepositQuote: SealReviewDetailDTO?

    var convertSourceSpec = "0x94a9D9AC8a22534E3FaCa9F4e7F2E2cf85d5E4C8:idle"
    var convertSharesAtomic = ""
    var pendingConvertQuote: SealReviewDetailDTO?

    var withdrawPositionSpec = "0x94a9D9AC8a22534E3FaCa9F4e7F2E2cf85d5E4C8:aave"
    var withdrawSharesAtomic = ""
    var withdrawRecipient = ""
    var pendingWithdrawQuote: SealReviewDetailDTO?

    var rfqPreview = SealRfqQuoteSummary(
        sellPosition: "0x94a9D9AC8a22534E3FaCa9F4e7F2E2cf85d5E4C8:aave",
        buyPosition: "0xFF34B3d4Aee8ddCd6F9AFFFB6Fe49bD371b8a357:aave",
        shares: "5000000",
        toPrecommitment: "0x" + String(repeating: "11", count: 32),
        tradeHash: "0x" + String(repeating: "22", count: 32),
        deadline: UInt64(Date.now.timeIntervalSince1970) + 3_600
    )
    var lastRfqPrecommitment: String?
    var lastInvocation: SealCliInvocationDTO?
    var statusMessage: String?
    var errorMessage: String?
    var isBusy = false
    @ObservationIgnored private var teardownEpoch: UInt64 = 0

    var workDirectory: URL {
        Launch.layout.support.appending(path: "seal-sepolia-dev", directoryHint: .isDirectory)
    }

    var selectedDepositPosition: SealPositionDTO? {
        registry?.positions.first { $0.cliSpec == depositPositionSpec }
    }

    var selectedSendPosition: SealPositionDTO? {
        registry?.positions.first { $0.cliSpec == sendPositionSpec }
    }

    var selectedConvertPosition: SealPositionDTO? {
        registry?.positions.first { $0.cliSpec == convertSourceSpec }
    }

    var selectedWithdrawPosition: SealPositionDTO? {
        registry?.positions.first { $0.cliSpec == withdrawPositionSpec }
    }

    var convertiblePositions: [SealPositionDTO] {
        (registry?.positions ?? []).filter { $0.symbol != "ETH" }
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
            deactivate: { [weak self] _ in self?.teardownVolatileState() },
            profileChanged: { [weak self] _ in
                guard let self, !self.networkPosture.isAllowed else { return }
                self.teardownVolatileState()
            },
            stopForQuit: { [weak self] in self?.teardownVolatileState() }
        ))
    }

    func teardownVolatileState() {
        teardownEpoch &+= 1
        isBusy = false
        balanceSnapshot = nil
        oneTimeRecoveryWords = nil
        importWordsInput = ""
        sendRecipient = ""
        sendAddressCheck = nil
        sendAddressError = nil
        sendAmountAtomic = ""
        depositAmountAtomic = ""
        depositIntent = nil
        pendingDepositQuote = nil
        convertSharesAtomic = ""
        pendingConvertQuote = nil
        withdrawSharesAtomic = ""
        withdrawRecipient = ""
        pendingWithdrawQuote = nil
        lastRfqPrecommitment = nil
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
        let epoch = teardownEpoch
        struct Params: Encodable, Sendable { let hostRamBytes: UInt64 }
        if let loaded: SealRegistryDTO = try? await CloakFFI.invokeDetached(
            "seal.registry",
            params: Params(hostRamBytes: ProcessInfo.processInfo.physicalMemory)
        ), teardownEpoch == epoch {
            registry = loaded
        }
        if let addr = try? await SealWalletKeychain.address(), teardownEpoch == epoch {
            signerAddress = addr
        }
        await CloakFundedWalletsStore.shared.ensureLocalPersonaAddressesLoaded()
        if teardownEpoch == epoch,
           verifiedBinary == nil,
           let savedPath = UserDefaults.standard.string(forKey: DefaultsKey.binaryPath),
           let savedSha = UserDefaults.standard.string(forKey: DefaultsKey.binarySha),
           !savedPath.isEmpty,
           !savedSha.isEmpty
        {
            let verified = try? await SealPinnedBinary.verifyDetached(
                at: URL(filePath: savedPath),
                expectedSha256Hex: savedSha
            )
            if teardownEpoch == epoch {
                verifiedBinary = verified
            }
        }
    }

    func createSignerWallet() async {
        await performBusy {
            let epoch = teardownEpoch
            try await OwnerAuth.authenticateForSigning(
                reason: "create Cloak Sepolia signer wallet for SEAL",
                bypassGrace: true
            )
            guard teardownEpoch == epoch else { throw CancellationError() }
            let addr = try await SealWalletKeychain.provision(.create)
            guard teardownEpoch == epoch else { throw CancellationError() }
            signerAddress = addr
            statusMessage = "Created Sepolia signer wallet (\(ShieldedWalletAddress.short(addr)))."
        }
    }

    func validateRecipientAddress() async {
        let epoch = teardownEpoch
        let trimmed = sendRecipient.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            sendAddressCheck = nil
            sendAddressError = nil
            return
        }
        struct Params: Encodable, Sendable { let address: String }
        do {
            let checked: SealAddressSummaryDTO = try await CloakFFI.invokeDetached(
                "seal.validate_address",
                params: Params(address: trimmed)
            )
            guard teardownEpoch == epoch else { return }
            sendAddressCheck = checked
            sendAddressError = nil
        } catch {
            guard teardownEpoch == epoch else { return }
            sendAddressCheck = nil
            sendAddressError = error.localizedDescription
        }
    }

    private func sealError(_ message: String) -> NSError {
        NSError(domain: "SealSession", code: 1, userInfo: [NSLocalizedDescriptionKey: message])
    }

    private func chooseFile(prompt: String, jsonOnly: Bool = false) async -> URL? {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.prompt = prompt
        if jsonOnly { panel.allowedContentTypes = [.json] }
        return await panel.presentAsync() == .OK ? panel.url : nil
    }

    func stagePinnedBinary(expectedSha256: String) async {
        await performBusy {
            let epoch = teardownEpoch
            guard let url = await chooseFile(prompt: "Verify Binary") else { return }
            do {
                let verified = try await SealPinnedBinary.verifyDetached(
                    at: url,
                    expectedSha256Hex: expectedSha256
                )
                guard teardownEpoch == epoch else { throw CancellationError() }
                verifiedBinary = verified
                UserDefaults.standard.set(verified.executablePath, forKey: DefaultsKey.binaryPath)
                UserDefaults.standard.set(verified.sha256Hex, forKey: DefaultsKey.binarySha)
                statusMessage = "Verified SEAL binary (\(verified.sha256Hex.prefix(12))…)."
            } catch {
                if teardownEpoch == epoch {
                    verifiedBinary = nil
                }
                throw error
            }
        }
    }

    func prepareDepositBridge() {
        guard let pos = selectedDepositPosition else {
            errorMessage = "Choose a Sepolia asset first."
            return
        }
        guard let funding = signerAddress ?? CloakFundedWalletsStore.shared.knownPersonaAddresses().first?.address else {
            errorMessage = "Create a Cloak Sepolia signer wallet under Account, Signer & Worker Details first."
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
        pendingDepositQuote = nil
        errorMessage = nil
        statusMessage = "Prepared Sepolia deposit preview from \(ShieldedWalletAddress.short(funding))."
    }

    private func loadSignerKeyHex() throws -> String {
        var data = try SealWalletKeychain.key()
        defer { Places.zeroize(&data) }
        return "0x" + data.cloakHexString
    }

    private func runConfined<Action: Encodable & Sendable>(
        action: Action,
        offlineAllowed: Bool = false,
        touchIdReason: String? = nil,
        alreadyAuthenticated: Bool = false,
        unloadModels: Bool = false,
        recoveryWords: String? = nil,
        backupDestPath: String? = nil,
        timeoutSecs: UInt64 = 120
    ) async throws -> SealExecuteResultDTO {
        let epoch = teardownEpoch
        var torProxy: String?
        if !offlineAllowed {
            guard case .ready(let sock) = networkPosture else {
                throw sealError(networkPosture.label)
            }
            torProxy = sock
        }
        guard let binary = verifiedBinary else {
            throw sealError("Verify a pinned seal binary under Account, Signer & Worker Details first.")
        }
        if let reason = touchIdReason {
            try await OwnerAuth.authenticateForSigning(reason: reason, bypassGrace: true)
            guard teardownEpoch == epoch else { throw CancellationError() }
        }
        if unloadModels && Launch.supervisor.loadedLocalModel != nil {
            Launch.supervisor.unloadLocalModels()
        }
        let signerHex = try loadSignerKeyHex()
        let settings = AppSettings.standard
        let result: SealExecuteResultDTO = try await CloakFFI.invokeDetached(
            "seal.execute",
            params: SealExecParams(
                action: action,
                binaryPath: binary.executablePath,
                expectedBinarySha256: binary.sha256Hex,
                workDir: workDirectory.path,
                securityProfile: settings.effectiveSecurityProfile.rawValue,
                offlineSessionEnforced: settings.offlineSessionEnforced,
                torSocksProxy: torProxy,
                rpcUrl: registry?.defaultRpcUrl ?? "https://ethereum-sepolia-rpc.publicnode.com",
                signerKeyHex: signerHex,
                recoveryWords: recoveryWords,
                backupDestPath: backupDestPath,
                touchIdConfirmed: touchIdReason != nil || alreadyAuthenticated,
                hostRamBytes: ProcessInfo.processInfo.physicalMemory,
                timeoutSecs: timeoutSecs
            )
        )
        guard teardownEpoch == epoch else { throw CancellationError() }
        return result
    }

    private func performBusy(_ work: () async throws -> Void) async {
        guard !isBusy else { return }
        let epoch = teardownEpoch
        isBusy = true
        defer {
            if teardownEpoch == epoch { isBusy = false }
        }
        do {
            try await work()
            if teardownEpoch == epoch { errorMessage = nil }
        } catch is CancellationError where teardownEpoch != epoch {
            return
        } catch {
            if teardownEpoch == epoch {
                errorMessage = error.localizedDescription
            }
        }
    }

    func createSealAccount() async {
        struct Act: Encodable, Sendable { let kind = "account_new"; let words_out = "" }
        await performBusy {
            let res = try await runConfined(
                action: Act(),
                touchIdReason: "create a new SEAL Sepolia account"
            )
            ownPaymentAddress = res.data.paymentAddress
            oneTimeRecoveryWords = res.recoveryWords
            backupState = .requiredBeforeDeposits
            statusMessage = "SEAL account created. Save your 24 recovery words now and export an encrypted backup."
        }
    }

    func importFromRecoveryWords() async {
        let words = importWordsInput.trimmingCharacters(in: .whitespacesAndNewlines)
        struct Act: Encodable, Sendable { let kind = "account_import_words"; let words_file = "" }
        await performBusy {
            let res = try await runConfined(
                action: Act(),
                touchIdReason: "restore SEAL Sepolia account from 24 recovery words",
                recoveryWords: words
            )
            importWordsInput = ""
            balanceSnapshot = res.balances
            statusMessage = "Restored SEAL account from 24 words. Import your encrypted backup to restore memos and RFQ legs."
        }
    }

    func refreshBalances() async {
        struct SyncAct: Encodable, Sendable { let kind = "sync" }
        struct AddrAct: Encodable, Sendable { let kind = "account_address" }
        await performBusy {
            let res = try await runConfined(action: SyncAct(), timeoutSecs: 90)
            balanceSnapshot = res.balances
            if ownPaymentAddress == nil,
               let addrRes = try? await runConfined(action: AddrAct(), timeoutSecs: 30)
            {
                ownPaymentAddress = addrRes.data.paymentAddress
            }
            statusMessage = "Synced Sepolia balances through block \(res.balances?.block ?? "latest")."
        }
    }

    func runDeposit(execute: Bool) async {
        struct Act: Encodable, Sendable {
            let kind = "deposit"
            let position: String
            let amount_atomic: String
            let min_shares: String?
            let execute: Bool
        }
        let amount = depositAmountAtomic.trimmingCharacters(in: .whitespacesAndNewlines)
        let minShares = execute ? pendingDepositQuote?.minShares : nil
        await performBusy {
            let res = try await runConfined(
                action: Act(
                    position: depositPositionSpec,
                    amount_atomic: amount,
                    min_shares: minShares,
                    execute: execute
                ),
                touchIdReason: execute ? "execute public Sepolia deposit into SEAL pool" : nil,
                unloadModels: execute
            )
            if execute {
                pendingDepositQuote = nil
                backupState = .staleAfterActivity(reason: "Sepolia deposit executed")
                statusMessage = "Sepolia deposit confirmed (\(res.data.txHash ?? "mined"))."
            } else {
                pendingDepositQuote = res.data.review
                statusMessage = "Deposit quote ready (min shares: \(res.data.review?.minShares ?? "—"))."
            }
        }
    }

    func runConvert(execute: Bool) async {
        guard let pos = selectedConvertPosition,
              let dest = pos.counterpartSpec(in: registry?.positions ?? [])
        else {
            errorMessage = "Choose a USDC, USDT, DAI, or WBTC position to convert."
            return
        }
        struct Act: Encodable, Sendable {
            let kind = "convert"
            let source: String
            let destination: String
            let shares: String
            let min_shares: String?
            let execute: Bool
        }
        let shares = convertSharesAtomic.trimmingCharacters(in: .whitespacesAndNewlines)
        let minShares = execute ? pendingConvertQuote?.minShares : nil
        await performBusy {
            let res = try await runConfined(
                action: Act(
                    source: pos.cliSpec,
                    destination: dest,
                    shares: shares,
                    min_shares: minShares,
                    execute: execute
                ),
                touchIdReason: execute ? "convert SEAL shares between Private Cash and Aave V3 Earn" : nil,
                unloadModels: execute
            )
            if execute {
                pendingConvertQuote = nil
                backupState = .staleAfterActivity(reason: "Aave V3 conversion executed")
                statusMessage = "Converted \(pos.symbol) position (\(res.data.txHash ?? "mined"))."
            } else {
                pendingConvertQuote = res.data.review
                statusMessage = "Conversion quote ready (min shares: \(res.data.review?.minShares ?? "—"))."
            }
        }
    }

    func runWithdraw(execute: Bool) async {
        struct Act: Encodable, Sendable {
            let kind = "withdraw"
            let position: String
            let shares: String
            let recipient_evm: String?
            let min_assets: String?
            let execute: Bool
        }
        let shares = withdrawSharesAtomic.trimmingCharacters(in: .whitespacesAndNewlines)
        let rec = withdrawRecipient.trimmingCharacters(in: .whitespacesAndNewlines)
        let minAssets = execute ? pendingWithdrawQuote?.minAssets : nil
        await performBusy {
            let res = try await runConfined(
                action: Act(
                    position: withdrawPositionSpec,
                    shares: shares,
                    recipient_evm: rec.isEmpty ? nil : rec,
                    min_assets: minAssets,
                    execute: execute
                ),
                touchIdReason: execute ? "withdraw private SEAL shares publicly on Sepolia" : nil,
                unloadModels: execute
            )
            if execute {
                pendingWithdrawQuote = nil
                backupState = .staleAfterActivity(reason: "public Sepolia withdrawal")
                statusMessage = "Withdrawal confirmed (\(res.data.txHash ?? "mined"))."
            } else {
                pendingWithdrawQuote = res.data.review
                statusMessage = "Withdrawal quote ready (min assets: \(res.data.review?.minAssets ?? "—"))."
            }
        }
    }

    func planPrivateSend(execute: Bool) async {
        struct SendAct: Encodable, Sendable {
            let kind = "payment_send"
            let position: String
            let shares: String
            let recipient_seal: String
            let output_path: String
            let direct_final: Bool
            let execute: Bool
        }
        let act = SendAct(
            position: sendPositionSpec,
            shares: sendAmountAtomic.trimmingCharacters(in: .whitespacesAndNewlines),
            recipient_seal: sendRecipient.trimmingCharacters(in: .whitespacesAndNewlines),
            output_path: workDirectory.appending(path: "state/payment-dryrun.json").path,
            direct_final: sendKind.isDirectFinal,
            execute: execute
        )
        await performBusy {
            if !execute {
                guard case .ready(let torSock) = networkPosture else {
                    throw sealError(networkPosture.label)
                }
                struct PlanParams: Encodable, Sendable {
                    let action: SendAct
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
                let epoch = teardownEpoch
                let s = AppSettings.standard
                let dir = workDirectory
                let planned: SealCliInvocationDTO = try await CloakFFI.invokeDetached(
                    "seal.plan_command",
                    params: PlanParams(
                        action: act,
                        securityProfile: s.effectiveSecurityProfile.rawValue,
                        offlineSessionEnforced: s.offlineSessionEnforced,
                        torSocksProxy: torSock,
                        rpcUrl: registry?.defaultRpcUrl ?? "https://ethereum-sepolia-rpc.publicnode.com",
                        configPath: dir.appending(path: "testnet-config.json").path,
                        dbPath: dir.appending(path: "state/seal-wallet.json").path,
                        keyFile: dir.appending(path: "signer.key").path,
                        workDir: dir.path,
                        touchIdConfirmed: false,
                        hostRamBytes: ProcessInfo.processInfo.physicalMemory
                    )
                )
                guard teardownEpoch == epoch else { throw CancellationError() }
                lastInvocation = planned
                statusMessage = "Dry-run plan checked locally (no transaction sent, no binary executed)."
                return
            }
            let res = try await runConfined(
                action: act,
                touchIdReason: "send private SEAL payment on Sepolia",
                unloadModels: true
            )
            backupState = .staleAfterActivity(reason: "private payment sent")
            statusMessage = "Private payment sent (\(res.data.txHash ?? "mined")). Export an updated backup."
        }
    }

    func settlePendingPayment(_ payment: SealPendingPaymentDTO, reclaim: Bool) async {
        struct Act: Encodable, Sendable {
            let kind: String
            let commitment: String
            let execute = true
        }
        await performBusy {
            let res = try await runConfined(
                action: Act(kind: reclaim ? "payment_reclaim" : "payment_claim", commitment: payment.commitment),
                touchIdReason: reclaim ? "reclaim unclaimed 7-day SEAL payment" : "claim incoming SEAL payment",
                unloadModels: true
            )
            backupState = .staleAfterActivity(reason: reclaim ? "payment reclaimed" : "payment claimed")
            statusMessage = "\(reclaim ? "Reclaimed" : "Claimed") payment (\(res.data.txHash ?? "mined"))."
        }
    }

    func createRfqPrecommitment() async {
        struct Act: Encodable, Sendable { let kind = "rfq_precommitment"; let position: String }
        await performBusy {
            let res = try await runConfined(
                action: Act(position: rfqPreview.buyPosition),
                touchIdReason: "create SEAL RFQ receiving precommitment"
            )
            lastRfqPrecommitment = res.data.precommitmentHex
            backupState = .staleAfterActivity(reason: "RFQ precommitment issued")
            statusMessage = "Created RFQ precommitment. Export an encrypted backup after swaps."
        }
    }

    func proveRfqLeg() async {
        struct Act: Encodable, Sendable {
            let kind = "rfq_leg_preview"
            let sell_position: String
            let buy_position: String
            let shares: String
            let to_precommitment: String
            let trade_hash: String
            let adapter: String
            let deadline: UInt64
            let execute = true
        }
        await performBusy {
            _ = try await runConfined(
                action: Act(
                    sell_position: rfqPreview.sellPosition,
                    buy_position: rfqPreview.buyPosition,
                    shares: rfqPreview.shares,
                    to_precommitment: rfqPreview.toPrecommitment,
                    trade_hash: rfqPreview.tradeHash,
                    adapter: rfqPreview.adapter,
                    deadline: rfqPreview.deadline
                ),
                touchIdReason: "prove private SEAL RFQ swap leg on Sepolia",
                unloadModels: true
            )
            backupState = .staleAfterActivity(reason: "RFQ leg proved")
            statusMessage = "Proved private RFQ leg inside sandbox. Export an updated backup."
        }
    }

    func exportEncryptedBackup() async {
        struct Act: Encodable, Sendable { let kind = "account_export"; let output_path = "" }
        await performBusy {
            guard verifiedBinary != nil else {
                throw sealError("Verify a pinned seal binary under Account, Signer & Worker Details before exporting.")
            }
            try await OwnerAuth.authenticateForSigning(
                reason: "export encrypted SEAL account backup (0600)",
                bypassGrace: true
            )
            let panel = NSSavePanel()
            panel.nameFieldStringValue = "seal-sepolia-backup.json"
            panel.allowedContentTypes = [.json]
            guard await panel.presentAsync() == .OK, let dest = panel.url else { return }
            let res = try await runConfined(
                action: Act(),
                offlineAllowed: true,
                alreadyAuthenticated: true,
                backupDestPath: dest.path,
                timeoutSecs: 30
            )
            guard let receipt = res.backupReceipt else {
                throw sealError("Export returned no backup receipt.")
            }
            backupState = .verified(
                path: receipt.path,
                sha256Prefix: String(receipt.sha256Hex.prefix(12)),
                exportedAt: .now
            )
            statusMessage = "Encrypted backup saved offline (\(receipt.bytes) B, mode 0600)."
        }
    }

    func verifyBackupFile() async {
        await performBusy {
            let epoch = teardownEpoch
            guard let src = await chooseFile(prompt: "Verify Backup", jsonOnly: true) else { return }
            struct Params: Encodable, Sendable { let backupPath: String }
            let receipt: SealBackupReceiptDTO = try await CloakFFI.invokeDetached(
                "seal.verify_backup",
                params: Params(backupPath: src.path)
            )
            guard teardownEpoch == epoch else { throw CancellationError() }
            backupState = .verified(
                path: receipt.path,
                sha256Prefix: String(receipt.sha256Hex.prefix(12)),
                exportedAt: .now
            )
            statusMessage = "Verified encrypted seal-account backup (\(receipt.bytes) B, mode \(receipt.modeOctal))."
        }
    }

    func importEncryptedBackup() async {
        struct Act: Encodable, Sendable { let kind = "account_import_backup"; let input_path: String }
        await performBusy {
            guard let src = await chooseFile(prompt: "Import Backup", jsonOnly: true) else { return }
            let res = try await runConfined(
                action: Act(input_path: src.path),
                touchIdReason: "import encrypted SEAL account backup"
            )
            balanceSnapshot = res.balances
            statusMessage = "Imported encrypted SEAL backup and synced balances."
        }
    }
}
#endif
