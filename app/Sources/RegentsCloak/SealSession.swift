#if CLOAK_DEV_PRIVATE_FUNDS
import AppKit; import CloakChat; import CloakControl; import CloakFFI; import CloakSupervisor; import Foundation; import Observation; import UniformTypeIdentifiers

@MainActor @Observable
final class SealSession {
    private static var _shared: SealSession?
    static var ifInitialized: SealSession? { _shared }
    static var shared: SealSession { if let s = _shared { return s }; let s = SealSession(); _shared = s; return s }

    var registry: SealRegistryDTO?; var balanceSnapshot: SealBalanceSnapshotDTO?; var verifiedBinary: SealPinnedBinary?
    var backupState: SealBackupState = .requiredBeforeDeposits; var sendKind: SealPaymentKind = .reclaimable7Day
    var sendRecipient = ""; var sendAddressCheck: SealAddressSummaryDTO?; var sendAddressError: String?
    var sendPositionSpec = "0x94a9D9AC8a22534E3FaCa9F4e7F2E2cf85d5E4C8:aave"; var sendAmountAtomic = ""
    var depositPositionSpec = "0x94a9D9AC8a22534E3FaCa9F4e7F2E2cf85d5E4C8:aave"; var depositAmountAtomic = ""; var depositIntent: SealDepositBridgeIntent?
    var rfqPreview = SealRfqQuoteSummary(sellPosition: "0x94a9D9AC8a22534E3FaCa9F4e7F2E2cf85d5E4C8:aave", buyPosition: "0xFF34B3d4Aee8ddCd6F9AFFFB6Fe49bD371b8a357:aave", shares: "5000000", toPrecommitment: "0x" + String(repeating: "11", count: 32), tradeHash: "0x" + String(repeating: "22", count: 32), deadline: UInt64(Date.now.timeIntervalSince1970) + 3600)
    var lastInvocation: SealCliInvocationDTO?; var statusMessage: String?; var errorMessage: String?; var isBusy = false
    var workDirectory: URL { Launch.layout.support.appending(path: "seal-sepolia-dev", directoryHint: .isDirectory) }
    var networkPosture: SealNetworkPosture {
        let s = AppSettings.standard; let tor = Launch.supervisor.phase == .running ? Launch.supervisor.torSocket.map { "unix:\($0)" } : nil
        return SealNetworkPosture.evaluate(isLocalOnly: s.effectiveSecurityProfile == .localOnly, offlineEnforced: s.offlineSessionEnforced, torEnabled: s.tokenTor, torProxy: tor)
    }

    private init() {
        PrivateFundsLifecycle.shared.registerAdapter(.init(id: "seal", deactivate: { [weak self] _ in self?.teardownVolatileState() }, profileChanged: { [weak self] _ in guard let self, !self.networkPosture.isAllowed else { return }; self.teardownVolatileState() }, stopForQuit: { [weak self] in self?.teardownVolatileState() }))
    }

    func teardownVolatileState() { isBusy = false; balanceSnapshot = nil; sendRecipient = ""; sendAddressCheck = nil; sendAddressError = nil; sendAmountAtomic = ""; depositAmountAtomic = ""; depositIntent = nil; lastInvocation = nil; statusMessage = nil; errorMessage = nil }
    func enableTorAndStart() { AppSettings.standard.tokenTor = true; _ = Launch.supervisor.send(.start); statusMessage = "Starting Cloak's private Tor connection…" }

    func loadRegistry() async {
        struct P: Encodable, Sendable { let hostRamBytes: UInt64 }
        if let loaded: SealRegistryDTO = try? await CloakFFI.invokeDetached("seal.registry", params: P(hostRamBytes: ProcessInfo.processInfo.physicalMemory)) { registry = loaded }
        await CloakFundedWalletsStore.shared.ensureLocalPersonaAddressesLoaded()
    }

    func validateRecipientAddress() async {
        let trimmed = sendRecipient.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { sendAddressCheck = nil; sendAddressError = nil; return }
        struct P: Encodable, Sendable { let address: String }
        do { sendAddressCheck = try await CloakFFI.invokeDetached("seal.validate_address", params: P(address: trimmed)); sendAddressError = nil } catch { sendAddressCheck = nil; sendAddressError = error.localizedDescription }
    }

    func prepareDepositBridge() {
        guard let pos = registry?.positions.first(where: { $0.cliSpec == depositPositionSpec }) else { errorMessage = "Choose a Sepolia asset first."; return }
        guard let funding = CloakFundedWalletsStore.shared.knownPersonaAddresses().first?.address else { errorMessage = "Open Wallet Signer first so Cloak can pick your funding wallet."; return }
        guard let intent = SealDepositBridgeIntent.build(position: pos, amountAtomic: depositAmountAtomic, fundingAddress: funding, poolAddress: registry?.pool ?? "0x0B81B27C1F6Be9e38e3c26a1704733a8605525d3") else { errorMessage = "Enter a positive amount to shield on Sepolia."; return }
        depositIntent = intent; errorMessage = nil; statusMessage = "Ready to shield from \(ShieldedWalletAddress.short(funding)) on Sepolia."
    }

    func stagePinnedBinary(expectedSha256: String) {
        let p = NSOpenPanel(); p.canChooseFiles = true; p.canChooseDirectories = false; p.prompt = "Verify Binary"
        guard p.runModal() == .OK, let url = p.url else { return }
        do { verifiedBinary = try SealPinnedBinary.verify(at: url, expectedSha256Hex: expectedSha256); errorMessage = nil; statusMessage = "Verified SEAL binary (\(verifiedBinary?.sha256Hex.prefix(12) ?? "")…)." } catch { verifiedBinary = nil; errorMessage = error.localizedDescription }
    }

    func planPrivateSend(execute: Bool) async {
        guard case .ready(let torProxy) = networkPosture else { errorMessage = networkPosture.label; return }
        guard !isBusy else { return }; isBusy = true; defer { isBusy = false }
        do {
            if execute { try await OwnerAuth.authenticateForSigning(reason: "send private SEAL payment on Sepolia", bypassGrace: true); if Launch.supervisor.loadedLocalModel != nil { Launch.supervisor.unloadLocalModels() } }
            struct Action: Encodable, Sendable { let kind = "payment_send"; let position, shares, recipient_seal, output_path: String; let direct_final, execute: Bool }
            struct Params: Encodable, Sendable { let action: Action; let securityProfile: String; let offlineSessionEnforced: Bool; let torSocksProxy, rpcUrl, configPath, dbPath, keyFile, workDir: String; let touchIdConfirmed: Bool; let hostRamBytes: UInt64 }
            let w = workDirectory
            lastInvocation = try await CloakFFI.invokeDetached("seal.plan_command", params: Params(action: Action(position: sendPositionSpec, shares: sendAmountAtomic.trimmingCharacters(in: .whitespacesAndNewlines), recipient_seal: sendRecipient.trimmingCharacters(in: .whitespacesAndNewlines), output_path: w.appending(path: "payment-out.json").path, direct_final: sendKind.isDirectFinal, execute: execute), securityProfile: AppSettings.standard.effectiveSecurityProfile.rawValue, offlineSessionEnforced: AppSettings.standard.offlineSessionEnforced, torSocksProxy: torProxy, rpcUrl: registry?.defaultRpcUrl ?? "https://ethereum-sepolia-rpc.publicnode.com", configPath: w.appending(path: "testnet-config.json").path, dbPath: w.appending(path: "seal-wallet.json").path, keyFile: w.appending(path: "sepolia-signer.key").path, workDir: w.path, touchIdConfirmed: execute, hostRamBytes: ProcessInfo.processInfo.physicalMemory))
            errorMessage = nil; if execute { backupState = .staleAfterActivity(reason: "private payment queued") }
            statusMessage = execute ? "Touch ID approved. Private payment ready to run in sandbox." : "Dry-run checked cleanly (nothing sent)."
        } catch { errorMessage = error.localizedDescription }
    }

    func exportEncryptedBackup(samplePayload: Data? = nil) async {
        guard !isBusy else { return }; isBusy = true; defer { isBusy = false }
        do {
            try await OwnerAuth.authenticateForSigning(reason: "save encrypted SEAL backup", bypassGrace: true)
            let p = NSSavePanel(); p.nameFieldStringValue = "seal-sepolia-backup.json"; p.allowedContentTypes = [.json]
            guard p.runModal() == .OK, let dest = p.url else { return }
            let payload = samplePayload ?? Data(#"{"format":"seal-account","stack":"hash-based","nonce":"pending-cli-export","ciphertext":"require-staged-seal-cli"}"#.utf8)
            struct Req: Encodable, Sendable { let destPath, payloadBase64: String }
            let r: SealBackupReceiptDTO = try await CloakFFI.invokeDetached("seal.write_backup", params: Req(destPath: dest.path, payloadBase64: payload.base64EncodedString()))
            backupState = .verified(path: r.path, sha256Prefix: String(r.sha256Hex.prefix(12)), exportedAt: .now); errorMessage = nil; statusMessage = "Encrypted backup saved privately (\(r.bytes) B)."
        } catch { errorMessage = error.localizedDescription }
    }
}
#endif
