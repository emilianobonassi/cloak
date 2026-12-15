import CloakChat
import CloakControl
import CloakSupervisor
import Foundation
import Observation
import os

@MainActor
@Observable
final class ArcMode: EVMWalletMode {
    typealias WalletNS = ArcWalletKeychain
    enum MintGasWallet: String, CaseIterable, Identifiable {
        case veniceBase, surplusBase, arc
        var id: Self { self }
        var title: String { switch self { case .veniceBase: "Venice Base Wallet"; case .surplusBase: "Surplus Base Wallet"; case .arc: "Arc Wallet" } }
        nonisolated func loadKey() throws -> Data {
            switch self { case .veniceBase: try VeniceWalletKeychain.key(); case .surplusBase: try SurplusWalletKeychain.key(); case .arc: try ArcWalletKeychain.key() }
        }
    }

    enum ActionKind: Equatable {
        case transferring, depositingGateway, estimatingGateway, bridgingGateway, checkingGatewayStatus, bridgingCCTP, pollingAttestation, mintingCCTP
    }

    struct PendingCCTPBurn: Equatable {
        let burnTxHash: String; let sourceDomain, destinationDomain: UInt32; let recipient: String; let amount: ArcUSDC; var attestation: CircleCCTPAttestation?
        init(burnTxHash: String, sourceDomain: UInt32 = PaymentNetwork.arc.circleDomain ?? 26, destinationDomain: UInt32 = PaymentNetwork.base.circleDomain ?? 6, recipient: String, amount: ArcUSDC, attestation: CircleCCTPAttestation? = nil) {
            self.burnTxHash = burnTxHash; self.sourceDomain = sourceDomain; self.destinationDomain = destinationDomain; self.recipient = recipient; self.amount = amount; self.attestation = attestation
        }
    }

    let supervisor: Supervisor; let settings: AppSettings
    var presence = WalletPresence.looking
    private(set) var status: ArcStatus?
    private(set) var reading = false
    private(set) var activeAction: ActionKind?
    private(set) var lastNotice: String?
    private(set) var stop: RemoteStop?
    private(set) var pendingCCTPBurn: PendingCCTPBurn?
    private(set) var queuedCCTPBurns: [ArcBridgeJournal.PendingCCTPBurn] = []
    private(set) var attestationsByBurnHash: [String: CircleCCTPAttestation] = [:]
    private(set) var recentGatewayTransfers: [ArcBridgeJournal.GatewayTransferRecord] = []
    private(set) var recentTransfers: [ArcTransferReceipt] = []
    private(set) var journalCorruption: CorruptLedgerState?

    @ObservationIgnored private let journal: ArcBridgeJournal?
    @ObservationIgnored private let claimedBurnsJournal: ArcClaimedBurnsJournal?
    @ObservationIgnored private var claimedCCTPBurnHashes: Set<String> = []
    @ObservationIgnored private var deduplicator = ArcTransferDeduplicator()
    @ObservationIgnored private var refreshGeneration: UInt64 = 0
    @ObservationIgnored private let logger = Logger(subsystem: "sh.regents.cloak.app", category: "arc")

    init(supervisor: Supervisor, settings: AppSettings, walletFolder: URL? = nil) {
        self.supervisor = supervisor; self.settings = settings
        self.journal = walletFolder.map { ArcBridgeJournal(file: $0.appending(path: "arc-bridge-journal.json")) }
        self.claimedBurnsJournal = walletFolder.map { ArcClaimedBurnsJournal(file: $0.appending(path: "arc-claimed-burns.json")) }
        loadJournals(filterClaimed: true)
        Task { await findWallet() }
    }

    var isAllowedByProfile: Bool { settings.effectiveSecurityProfile == .privateCloud }
    var transportReady: Bool { !settings.tokenTor || supervisor.phase == .running }
    var canUseNetwork: Bool { isAllowedByProfile && settings.walletTermsAccepted && transportReady }
    var working: Bool { reading || activeAction != nil || presence == .creating }

    private var activeExchange: Exchange { supervisor.tokenExchange(useTor: settings.tokenTor) }

    func dismissStop() { stop = nil }
    func rejectPreflight(_ detail: String) { stop = RemoteStop(code: .failed, detail: detail) }
    func clearSensitiveState() { refreshGeneration &+= 1; reading = false; status = nil; stop = nil; lastNotice = nil }

    private func loadJournals(filterClaimed: Bool) {
        if let loadedClaims = claimedBurnsJournal?.loadChecked() {
            claimedCCTPBurnHashes = loadedClaims.hashes
            if let c = loadedClaims.corruption { journalCorruption = c }
        }
        if let loaded = journal?.loadChecked() {
            if let c = loaded.corruption { journalCorruption = c }
            let burns = loaded.snapshot.pendingCCTPBurns
            queuedCCTPBurns = filterClaimed ? burns.filter { !claimedCCTPBurnHashes.contains($0.burnTxHash.lowercased()) } : burns
            recentGatewayTransfers = loaded.snapshot.recentGatewayTransfers
        }
        syncPendingHead()
    }

    func acknowledgeAndResetCorruptJournal() {
        _ = journal?.acknowledgeAndResetCorruptJournal()
        _ = claimedBurnsJournal?.acknowledgeAndResetCorruptJournal()
        journalCorruption = nil
        loadJournals(filterClaimed: false)
        stop = nil
        lastNotice = "Arc bridge journal reset. The quarantined backup remains on disk."
    }

    private func syncPendingHead() {
        pendingCCTPBurn = queuedCCTPBurns.first.map {
            PendingCCTPBurn(burnTxHash: $0.burnTxHash, sourceDomain: $0.sourceDomain, destinationDomain: $0.destinationDomain,
                recipient: $0.recipient, amount: $0.amount, attestation: attestationsByBurnHash[$0.burnTxHash.lowercased()])
        }
    }
    private func persist(_ logLabel: String, errorLabel: String, _ write: () throws -> Void) {
        guard journalCorruption == nil else { return }
        do { try write() }
        catch {
            logger.error("cannot persist \(logLabel, privacy: .public): \(error.localizedDescription, privacy: .public)")
            stop = RemoteStop(code: .failed, detail: "Couldn't save \(errorLabel): \(error.localizedDescription)")
        }
    }
    private func persistJournal() {
        guard let journal else { return }
        persist("Arc bridge journal", errorLabel: "Arc bridge journal") {
            try journal.saveChecked(ArcBridgeJournal.Snapshot(pendingCCTPBurns: queuedCCTPBurns, recentGatewayTransfers: recentGatewayTransfers))
        }
    }
    private func persistClaimedBurns() {
        guard let claimedBurnsJournal else { return }
        persist("Arc claimed burns journal", errorLabel: "claimed CCTP burn record") {
            try claimedBurnsJournal.save(claimedCCTPBurnHashes)
        }
    }
    private func recordPendingCCTPBurn(_ burn: PendingCCTPBurn) {
        pendingCCTPBurn = burn
        let r = ArcBridgeJournal.PendingCCTPBurn(burnTxHash: burn.burnTxHash, sourceDomain: burn.sourceDomain, destinationDomain: burn.destinationDomain, recipient: burn.recipient, amountMicroUnits: burn.amount.microUnits)
        queuedCCTPBurns.removeAll { $0.burnTxHash.lowercased() == r.burnTxHash.lowercased() }
        queuedCCTPBurns.insert(r, at: 0); persistJournal()
    }
    private func removePendingCCTPBurn(txHash: String) {
        let key = txHash.lowercased()
        queuedCCTPBurns.removeAll { $0.burnTxHash.lowercased() == key }; attestationsByBurnHash.removeValue(forKey: key)
        if pendingCCTPBurn?.burnTxHash.lowercased() == key { syncPendingHead() }
        persistJournal()
    }
    func attestation(for burnTxHash: String) -> CircleCCTPAttestation? { attestationsByBurnHash[burnTxHash.lowercased()] }

    private func checkSpendNetworks(_ required: [PaymentNetwork.ID]) -> Bool {
        guard settings.spendGuardEnabled else { return true }
        let allowed = settings.spendAllowedNetworks
        for n in required where !allowed.contains(n) {
            stop = RemoteStop(code: .walletRefused, detail: "Blocked by Spend Guardrails: \(PaymentNetwork.network(for: n).name) is disabled under Settings → Connected Apps → Allowed networks.")
            return false
        }
        return true
    }

    @discardableResult
    private func runAction<T>(_ kind: ActionKind, networks: [PaymentNetwork.ID] = [], requireAddress: Bool = false, requireCleanJournal: Bool = false, clearNotice: Bool = true, authReason: String? = nil, _ work: () async throws -> T) async -> T? {
        guard isAllowedByProfile, settings.walletTermsAccepted else { return nil }
        if !transportReady {
            stop = RemoteStop(code: .failed, detail: "Start Tor or turn off Tor routing to use Arc and Circle Bridge.")
            return nil
        }
        guard activeAction == nil, (!requireAddress || presence.address != nil) else { return nil }
        if requireCleanJournal, journalCorruption != nil {
            stop = RemoteStop(code: .failed, detail: "Arc bridge journal is quarantined. Reset the corrupt journal before starting a new bridge."); return nil
        }
        guard networks.isEmpty || checkSpendNetworks(networks) else { return nil }
        if let authReason {
            do { try await OwnerAuth.authenticateForSigning(reason: authReason, bypassGrace: true) }
            catch { if error != .cancelled { stop = RemoteStop(code: .failed, detail: error.localizedDescription) }; return nil }
            guard canUseNetwork, activeAction == nil, (!requireAddress || presence.address != nil) else { return nil }
            if requireCleanJournal, journalCorruption != nil {
                stop = RemoteStop(code: .failed, detail: "Arc bridge journal is quarantined. Reset the corrupt journal before starting a new bridge."); return nil
            }
            guard networks.isEmpty || checkSpendNetworks(networks) else { return nil }
        }
        stop = nil; if clearNotice { lastNotice = nil }; activeAction = kind; defer { activeAction = nil }
        do { return try await work() }
        catch let e as RemoteStop { stop = e; return nil }
        catch { stop = RemoteStop(code: .failed, detail: error.localizedDescription); return nil }
    }

    func willProvisionWallet() { stop = nil; lastNotice = nil }
    func didFindWallet() async { if canUseNetwork, presence.address != nil { await refresh() } }
    func didFailFindWallet(_ error: Keychain.Failure) { logger.error("cannot read Arc wallet from keychain: \(error.description, privacy: .public)") }
    func didProvisionWallet() async { if canUseNetwork { await refresh() } }
    func didFailProvisionWallet(_ error: RemoteStop) { stop = error; logger.error("Arc wallet provision stopped: \(error.code.rawValue, privacy: .public) \(error.detail, privacy: .public)") }

    func refresh() async {
        guard canUseNetwork, let address = presence.address else { return }
        refreshGeneration &+= 1; let gen = refreshGeneration; reading = true
        defer { if refreshGeneration == gen { reading = false } }
        do throws(RemoteStop) {
            let live = try await ArcClient.status(address: address, exchange: activeExchange)
            guard refreshGeneration == gen, canUseNetwork else { return }
            status = live; stop = nil
        } catch {
            guard refreshGeneration == gen, canUseNetwork else { return }
            stop = error; logger.error("Arc status read stopped: \(error.detail, privacy: .public)")
        }
    }

    func transferUSDC(to recipient: String, amount: ArcUSDC) async {
        await runAction(.transferring, networks: [.arc], requireAddress: true, authReason: "Authenticate to transfer \(amount.formattedUSD) USDC on Arc.") {
            let receipt = try await ArcClient.transfer(to: recipient, amount: amount, key: { try ArcWalletKeychain.key() }, exchange: activeExchange)
            if deduplicator.recordIfNew(receipt.deduplicationKey) {
                recentTransfers.insert(receipt, at: 0); if recentTransfers.count > 10 { recentTransfers.removeLast() }
            }
            lastNotice = "Sent \(amount.formattedUSD) USDC on Arc · tx \(Self.shortHash(receipt.txHash))"
            await refresh()
        }
    }

    func depositToGateway(amount: ArcUSDC) async {
        await runAction(.depositingGateway, networks: [.arc], requireAddress: true, authReason: "Authenticate to deposit \(amount.formattedUSD) USDC into Circle Gateway.") {
            let receipt = try await ArcClient.gatewayDeposit(source: .arc, amount: amount, key: { try ArcWalletKeychain.key() }, exchange: activeExchange)
            lastNotice = "Deposited \(amount.formattedUSD) USDC into Circle Gateway (~0.5s Arc finality) · tx \(Self.shortHash(receipt.depositTxHash))"
            await refresh()
        }
    }

    func estimateGatewayBridge(recipient: String, amount: ArcUSDC) async -> CircleGatewayEstimate? {
        guard let depositor = presence.address else { return nil }
        return await runAction(.estimatingGateway, networks: [.arc, .base], clearNotice: false) {
            try await ArcClient.gatewayEstimate(source: .arc, destination: .base, depositor: depositor, recipient: recipient, amount: amount, enableForwarder: true, exchange: activeExchange)
        }
    }

    func bridgeArcToBaseViaGateway(recipient: String, amount: ArcUSDC, maxFee: ArcUSDC = ArcUSDC(microUnits: 250_000)) async {
        await runAction(.bridgingGateway, networks: [.arc, .base], requireAddress: true, requireCleanJournal: true, authReason: "Authenticate to bridge \(amount.formattedUSD) USDC from Arc to Base via Circle Gateway.") {
            let r = try await ArcClient.gatewayTransfer(source: .arc, destination: .base, recipient: recipient, amount: amount, maxFee: maxFee, enableForwarder: true, executeMint: false, key: { try ArcWalletKeychain.key() }, exchange: activeExchange)
            if let tid = r.transferId, !tid.isEmpty {
                let rec = ArcBridgeJournal.GatewayTransferRecord(transferId: tid, recipient: recipient, amountMicroUnits: amount.microUnits, feeUSDC: r.totalFeeUSDC, status: r.mintTxHash != nil ? "completed" : "forwarding", mintTxHash: r.mintTxHash)
                recentGatewayTransfers.removeAll { $0.transferId == tid }; recentGatewayTransfers.insert(rec, at: 0)
                if recentGatewayTransfers.count > 10 { recentGatewayTransfers.removeLast() }
                persistJournal()
            }
            let ref = r.mintTxHash.map(Self.shortHash) ?? r.transferId ?? "attested"
            lastNotice = "Circle Gateway forwarding \(amount.formattedUSD) USDC Arc → Base (\(ref)\(r.totalFeeUSDC.map { " · fee \($0) USDC" } ?? ""))."
            await refresh()
        }
    }

    func checkGatewayTransferStatus(transferId: String) async {
        await runAction(.checkingGatewayStatus, clearNotice: false) {
            let live = try await ArcClient.gatewayStatus(transferId: transferId, exchange: activeExchange)
            if let i = recentGatewayTransfers.firstIndex(where: { $0.transferId == transferId }) {
                recentGatewayTransfers[i].status = live.status
                if let mint = live.mintTxHash { recentGatewayTransfers[i].mintTxHash = mint }
                persistJournal()
            }
            lastNotice = "Circle Gateway transfer \(Self.shortHash(transferId)): \(live.status)\(live.mintTxHash.map { " · Base mint \(Self.shortHash($0))" } ?? "")."
            await refresh()
        }
    }

    func bridgeArcToBaseViaCCTP(recipient: String, amount: ArcUSDC) async {
        await runAction(.bridgingCCTP, networks: [.arc, .base], requireAddress: true, requireCleanJournal: true, authReason: "Authenticate to bridge \(amount.formattedUSD) USDC from Arc to Base via CCTP V2.") {
            let maxFee = ArcClient.recommendedCCTPMaxFee(amount: amount, fastFeeBps: status?.cctpArcToBaseFastFeeBps, fastTransfer: true)
            let burn = try await ArcClient.cctpBurn(source: .arc, destination: .base, recipient: recipient, amount: amount, maxFee: maxFee, fastFeeBps: status?.cctpArcToBaseFastFeeBps, fastTransfer: true, key: { try ArcWalletKeychain.key() }, exchange: activeExchange)
            recordPendingCCTPBurn(PendingCCTPBurn(burnTxHash: burn.burnTxHash, sourceDomain: burn.sourceDomain, destinationDomain: burn.destinationDomain, recipient: burn.recipient, amount: amount))
            let tail = burn.confirmed == false ? " (confirmation timed out; saved to journal). Poll IRIS v2 attestation to mint on Base." : ". Poll IRIS v2 attestation to mint on Base."
            lastNotice = "CCTP V2 burn \(burn.confirmed == false ? "broadcast" : "confirmed") on Arc · tx \(Self.shortHash(burn.burnTxHash))\(tail)"
            await refresh()
        }
    }

    func recoverCCTPBurn(txHash: String) async {
        guard canUseNetwork, activeAction == nil else { return }
        guard journalCorruption == nil else { stop = RemoteStop(code: .failed, detail: "Arc bridge journal is quarantined. Reset the corrupt journal before recovering a burn."); return }
        let cleaned = txHash.trimmingCharacters(in: .whitespacesAndNewlines)
        guard ArcClient.isValidTxHash(cleaned) else { stop = RemoteStop(code: .failed, detail: "Enter a valid 32-byte 0x Arc burn transaction hash (66 characters)."); return }
        guard !claimedCCTPBurnHashes.contains(cleaned.lowercased()) else { stop = RemoteStop(code: .failed, detail: "This CCTP burn has already been minted."); return }
        recordPendingCCTPBurn(PendingCCTPBurn(burnTxHash: cleaned, recipient: presence.address ?? "", amount: .zero, attestation: nil))
        await pollCCTPAttestation(for: cleaned)
    }

    func dismissCCTPBurn(txHash: String) { removePendingCCTPBurn(txHash: txHash) }

    func pollCCTPAttestation(for burnTxHash: String) async {
        guard let record = queuedCCTPBurns.first(where: { $0.burnTxHash.lowercased() == burnTxHash.lowercased() }) else { return }
        await runAction(.pollingAttestation, clearNotice: false) {
            let att = try await ArcClient.cctpAttestation(source: PaymentNetwork.network(circleDomain: record.sourceDomain) ?? .arc, burnTxHash: record.burnTxHash, exchange: activeExchange)
            let key = record.burnTxHash.lowercased()
            if att.isAlreadyMinted {
                claimedCCTPBurnHashes.insert(key); persistClaimedBurns(); removePendingCCTPBurn(txHash: record.burnTxHash)
                lastNotice = "CCTP V2 burn \(Self.shortHash(record.burnTxHash)) was already minted on Base — cleared from pending queue."
                await refresh(); return
            }
            attestationsByBurnHash[key] = att
            pendingCCTPBurn = PendingCCTPBurn(burnTxHash: record.burnTxHash, sourceDomain: record.sourceDomain, destinationDomain: record.destinationDomain, recipient: record.recipient, amount: record.amount, attestation: att)
            lastNotice = att.isReady ? "Circle IRIS v2 attestation ready — choose a Base ETH wallet and press Complete Base Mint." : "IRIS v2 status: \(att.status). Try again in a few seconds."
        }
    }

    func completeCCTPMint(for burnTxHash: String, gasWallet: MintGasWallet = .veniceBase) async {
        let key = burnTxHash.lowercased()
        guard let record = queuedCCTPBurns.first(where: { $0.burnTxHash.lowercased() == key }),
              let att = attestationsByBurnHash[key], att.isReady, let message = att.message, let sig = att.attestation else { return }
        if claimedCCTPBurnHashes.contains(key) { removePendingCCTPBurn(txHash: record.burnTxHash); stop = RemoteStop(code: .failed, detail: "This CCTP burn has already been minted."); return }
        let dest = PaymentNetwork.network(circleDomain: record.destinationDomain) ?? .base
        await runAction(.mintingCCTP, networks: [dest.id], clearNotice: false, authReason: "Authenticate to sign CCTP V2 mint on \(dest.name).") {
            let receipt = try await ArcClient.cctpMint(destination: dest, message: message, attestation: sig, key: { try gasWallet.loadKey() }, exchange: activeExchange)
            claimedCCTPBurnHashes.insert(key); persistClaimedBurns(); removePendingCCTPBurn(txHash: record.burnTxHash)
            let amt = record.amount.microUnits > 0 ? "\(record.amount.formattedUSD) " : ""
            lastNotice = (receipt.alreadyMinted == true || receipt.mintTxHash.isEmpty)
                ? "CCTP V2 burn (\(amt)USDC) was already minted on \(dest.name) — queue updated."
                : "Minted \(amt)USDC on \(dest.name) · tx \(Self.shortHash(receipt.mintTxHash))"
            await refresh()
        }
    }

    private static func shortHash(_ h: String) -> String { h.count > 14 ? "\(h.prefix(10))…\(h.suffix(4))" : h }
    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    func applyBreakUIFixture(presence: WalletPresence, status: ArcStatus?, queuedCCTPBurns: [ArcBridgeJournal.PendingCCTPBurn], recentGatewayTransfers: [ArcBridgeJournal.GatewayTransferRecord], lastNotice: String?, stop: RemoteStop?) {
        self.presence = presence; self.status = status; self.queuedCCTPBurns = queuedCCTPBurns; self.recentGatewayTransfers = recentGatewayTransfers; self.lastNotice = lastNotice; self.stop = stop
    }
    #endif
}
