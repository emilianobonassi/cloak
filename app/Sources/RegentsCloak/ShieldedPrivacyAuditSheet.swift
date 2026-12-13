import CloakChat
import SwiftUI

struct ShieldedPrivacyAuditSheet: View {
    let wallet: ShieldedWallet; @Environment(\.dismiss) private var dismiss
    @State private var report: PrivacyAuditReport?
    @State private var isRunning = false
    @State private var auditSeq = 0
    @State private var errorMessage: String?
    @State private var whirNumVariables: UInt8 = 15
    @State private var whirResult: LeanPcsWhirResponse?
    @State private var whirRunning = false
    @State private var whirError: String?
    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    private let previewOnly: Bool
    init(wallet: ShieldedWallet, previewReport: PrivacyAuditReport? = nil) {
        self.wallet = wallet
        _report = State(initialValue: previewReport)
        self.previewOnly = (previewReport != nil)
    }
    #endif

    private var torStatusLabel: String {
        switch wallet.torPosture { case .connected: "Tor Isolated (IsolateSOCKSAuth · Remote DNS)"; case .bootstrapping: "Tor Connecting"; case .directClearnet: "Direct HTTPS (Degraded · No Tor)"; case .offline: "Offline (Local only)"; case .failed(let m): "Tor Failed (\(m))" }
    }
    private var torIsHealthy: Bool { wallet.torPosture == .connected || wallet.torPosture == .offline }
    var body: some View {
        ActionSheetChrome(title: "Privacy Audit", width: 600, minWidth: 340, height: 620, onDismissRequest: { if !whirRunning { dismiss() } }) {
            if isRunning && report != nil { ProgressView().controlSize(.small) }
        } content: {
            Form {
                if let errorMessage { Section { ShieldedWalletProblemText(message: errorMessage) } }
                if let r = report {
                    Section("Network & Sandbox") {
                        AuditCheckRow(title: "Tor & Sandbox Isolation", detail: "\(torStatusLabel) · sandbox-exec deny-all · TLS resumption \(r.tlsResumptionDisabled ? "off" : "on")", passed: torIsHealthy && r.tlsResumptionDisabled)
                        AuditCheckRow(title: "RPC Quorum", detail: rpcDetail(r), passed: r.rpcQuorumCount > 0 && r.rpcQuorumAgreed)
                    }
                    Section("Cryptography & Storage") {
                        AuditCheckRow(title: "Encrypted Local State (CSW2 AEAD)", detail: r.stateFileEncryptedV2 ? "Verified CSW2 magic · POSIX \(r.statePermissionsOctal) · opaque HMAC filename" : "State \(r.statePermissionsOctal) · opaque filename \(r.opaqueStateFilename ? "ready" : "invalid")", passed: r.opaqueStateFilename && (r.stateFileEncryptedV2 || r.statePermissionsOctal == "unsaved"))
                        AuditCheckRow(title: "Groth16 Circuit Artifacts (SHA-256)", detail: artifactsDetail(r), status: !r.tamperedArtifactPaths.isEmpty ? .attention : (r.artifactsVerifiedCount == 0 && r.artifactsTotalPinned > 0 ? .pending : .passed))
                        let isFeedlessTestChain = wallet.network == .testChain
                        let oracleStatus: AuditCheckRow.Status = r.chainlinkLive ? .passed : ((!wallet.online || isFeedlessTestChain) ? .pending : .attention)
                        let oracleText = !wallet.online ? "Offline — check when online" : (isFeedlessTestChain && !r.chainlinkLive ? "Local test chain (no external Chainlink oracle feeds)" : oracleDetail(r))
                        AuditCheckRow(title: "Chainlink On-Chain Oracles", detail: oracleText, status: oracleStatus)
                        let poiStatus: AuditCheckRow.Status = {
                            let p = r.poiPosture.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                            if p.isEmpty || p == "disabled" || p == "none" || p == "unverified" { return .attention }
                            if r.poiSynced == true { return .passed }
                            if r.poiSynced == false { return .pending }
                            return (p == "local-testchain" || p == "disabled-testchain" || p == "test-chain-no-poi") ? .pending : .attention
                        }()
                        let poiDetail: String = switch r.poiPosture {
                        case "local-merkle-poi": r.poiSynced == true ? "Range-synced local Merkle POI (zero per-note blinded queries)" : "Local Merkle POI not synced yet — sync wallet to verify"
                        case "privacy-pools-asp-only": r.poiSynced == true ? "Privacy Pools v2 bulk ASP (root & verifier codehash verified on-chain)" : "Privacy Pools v2 ASP not synced yet — run Sync ASP"
                        case "local-testchain", "disabled-testchain", "test-chain-no-poi": "Local test chain (no external POI)"
                        default: "POI unavailable or unverified (\(r.poiPosture.isEmpty ? "unknown" : r.poiPosture))"
                        }
                        AuditCheckRow(title: "Proof of Innocence", detail: poiDetail, status: poiStatus)
                    }
                    Section("Private Swaps & Ephemeral AI Vaults") {
                        AuditCheckRow(title: "Ephemeral Address Uniqueness & EOA Disjointness", detail: "\(r.ephemeralVaultCount.formatted()) \(r.ephemeralVaultCount == 1 ? "vault" : "vaults") derived · \(r.ephemeralReuseCount.formatted()) reuse · \(r.mainEoaCollisionCount.formatted()) \(r.mainEoaCollisionCount == 1 ? "main-EOA collision" : "main-EOA collisions") · \(r.consumedQuoteCount.formatted()) \(r.consumedQuoteCount == 1 ? "burned quote" : "burned quotes")", passed: r.ephemeralReuseCount == 0 && r.mainEoaCollisionCount == 0)
                    }
                    if let p = r.cryptoPosture {
                        let adv = r.bn254Advisory ?? wallet.bn254Advisory
                        Section("Cryptographic Posture") {
                            AuditCheckRow(title: "Account Authorization & Proof System", detail: "Auth: \(p.accountAuthorization) · Proof: \(p.applicationProofAndWrapper)", passed: true)
                            AuditCheckRow(title: "Privacy Rail & Recovery Authority", detail: "Spend: \(p.privacyRailSpendAuth) · Notes: \(p.noteEncryption) · Recovery: \(p.recoveryAndUpgradeAuthority)", passed: true)
                            AuditCheckRow(title: adv.title, detail: "\(adv.summary) \(adv.migrationStatus)", passed: false)
                            AuditCheckRow(title: "Execution & Sync Hardening", detail: "Sync-cache v2 (Ed25519 + ML-DSA-65 + quorum): \((r.syncCacheInstalled ?? false) ? "installed at block \((r.syncCacheFinalizedBlock ?? 0).formatted())" : "not installed") · EIP-7702 collision guard: \((r.eip7702CollisionGuardEnabled ?? true) ? "ON" : "OFF") · Raw tail-calls: \((r.rawTailCallsBlocked ?? true) ? "BLOCKED" : "ALLOWED")", passed: (r.eip7702CollisionGuardEnabled ?? true) && (r.rawTailCallsBlocked ?? true))
                            AuditCheckRow(title: "Wallet Rails", detail: "1) RAILGUN v2 Kohaku (Groth16 BN254 classical ZK) · 2) Privacy Pools v2 (Groth16 BN254 + bulk ASP + sandbox) · 3) LeanSPHINCS + EIP-8141/8250 Frames (Daisugi devnet-0 software PQ auth only) · 4) leanPCS WHIR (non-ZK lab prototype)", passed: true)
                        }
                    }
                    if let inv = r.networkPrivacyInventory {
                        let classesText = inv.isolatedTorRequestClasses.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }.joined(separator: ", ")
                        let invDetail = [classesText.isEmpty ? nil : classesText, "Zero witness egress guard \(inv.zeroWitnessEgressGuard ? "ON" : "OFF")"].compactMap { $0 }.joined(separator: " · ")
                        Section("Network Request Inventory") { AuditCheckRow(title: "Isolated Tor Request Classes (\(inv.isolatedTorRequestClasses.count.formatted()))", detail: invDetail, passed: inv.tlsResumptionDisabled && inv.zeroWitnessEgressGuard && inv.isolatedTorRequestClasses.count >= 11) }
                    }
                    Section("WHIR Lab (Non-ZK Prototype)") {
                        VStack(alignment: .leading, spacing: 8) {
                            HStack(spacing: 6) { ShieldedWalletPill(words: "Non-ZK prototype · synthetic data only", color: .orange, flexible: true); Spacer(minLength: 0) }
                            ViewThatFits(in: .horizontal) {
                                HStack(spacing: 10) {
                                    Text("Variables").font(.callout).foregroundStyle(.secondary).fixedSize()
                                    whirVariablesPicker
                                    Spacer(minLength: 6)
                                    whirRunButton
                                }
                                VStack(alignment: .leading, spacing: 6) {
                                    HStack(spacing: 10) {
                                        Text("Variables").font(.callout).foregroundStyle(.secondary).fixedSize()
                                        whirVariablesPicker
                                    }
                                    whirRunButton
                                }
                            }
                            Text("Runs a local WHIR commit, open, and verify check on synthetic data. Real wallet notes are blocked.").font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            if let whirError { ShieldedWalletProblemText(message: whirError) }
                            if let w = whirResult {
                                let levelLabel = w.evidenceLevel ?? "pcs_opening_verified"
                                let trimmedRev = w.backendRevision?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                                let revTag = trimmedRev.isEmpty ? "" : " · rev \(trimmedRev.prefix(8))"
                                let commitMs = (Double(w.commitTimeUs) / 1000).formatted(.number.precision(.fractionLength(2)))
                                let openMs = (Double(w.openTimeUs) / 1000).formatted(.number.precision(.fractionLength(2)))
                                let verifyMs = (Double(w.verifyTimeUs) / 1000).formatted(.number.precision(.fractionLength(2)))
                                let rssMb = (Double(w.peakRssBytes) / 1_048_576).formatted(.number.precision(.fractionLength(1)))
                                AuditCheckRow(
                                    title: "Upstream WHIR pcs_claim (n=\(w.numVariables), \(w.committedWords.formatted()) \(w.committedWords == 1 ? "word" : "words") · \(levelLabel))",
                                    detail: "evidence \(levelLabel)\(revTag) · commit \(commitMs)ms · open \(openMs)ms · verify \(verifyMs)ms · wire \(w.claimWireBytes.formatted()) B · RSS \(rssMb) MB",
                                    passed: w.verifiedByUpstreamWhir && !w.isZeroKnowledge && levelLabel == "pcs_opening_verified"
                                )
                            }
                        }.padding(.vertical, 2)
                    }
                } else if isRunning {
                    Section {
                        HStack(alignment: .top, spacing: 10) {
                            ProgressView().controlSize(.small).padding(.top, 1)
                            Text("Re-hashing artifacts, inspecting .state2 permissions, and querying live Chainlink feeds…").font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        }.padding(.vertical, 8)
                    }
                } else if errorMessage == nil {
                    Section {
                        HStack(alignment: .top, spacing: 10) {
                            ProgressView().controlSize(.small).padding(.top, 1)
                            Text("Preparing privacy audit…").font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        }.padding(.vertical, 8)
                    }
                }
            }.formStyle(.grouped).scrollContentBackground(.hidden)
        } footer: {
            let copyBtn = Group { if let r = report { ShieldedCopyButton(text: r.redactedProofSummary(torStatus: torStatusLabel, securityProfileTitle: wallet.securityProfile.title), sensitive: false, label: "Copy redacted proof").fixedSize() } }
            let rerunBtn = Button("Re-run") { Task { await runAudit() } }.disabled(isRunning || whirRunning).fixedSize()
            let doneBtn = Button("Done") { dismiss() }.keyboardShortcut(.defaultAction).disabled(whirRunning).fixedSize()
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    copyBtn
                    Spacer(minLength: 4)
                    rerunBtn
                    doneBtn
                }
                VStack(alignment: .trailing, spacing: 6) {
                    if report != nil {
                        HStack {
                            copyBtn
                            Spacer(minLength: 0)
                        }
                    }
                    HStack(spacing: 8) {
                        Spacer(minLength: 0)
                        rerunBtn
                        doneBtn
                    }
                }
                .frame(maxWidth: .infinity, alignment: .trailing)
            }
        }.modalEditingGuard(whirRunning).task { await runAudit() }
    }
    private var whirVariablesPicker: some View {
        Picker("Variables (n)", selection: $whirNumVariables) {
            ForEach([UInt8(15), 16, 17, 18], id: \.self) { Text("n=\($0) (2^\($0))").tag($0) }
        }.pickerStyle(.menu).labelsHidden().fixedSize().disabled(whirRunning)
    }
    private var whirRunButton: some View {
        Button(whirRunning ? "Proving…" : "Run WHIR Proof") { Task { await runWhir() } }
            .controlSize(.small).buttonStyle(.cloakProminent).disabled(whirRunning).fixedSize()
    }
    private func rpcDetail(_ r: PrivacyAuditReport) -> String {
        if r.rpcQuorumCount == 0 { return "No RPCs configured" }
        if r.rpcQuorumCount == 1 { return "Single RPC · \(r.rpcQuorumAgreed ? "reachable" : "offline")" }
        return "\(r.rpcQuorumCount.formatted()) independent RPCs · \(r.rpcQuorumAgreed ? "quorum agreed" : "unreachable")"
    }
    private func artifactsDetail(_ r: PrivacyAuditReport) -> String {
        if !r.tamperedArtifactPaths.isEmpty {
            let shown = r.tamperedArtifactPaths.prefix(3).joined(separator: ", ")
            let extra = r.tamperedArtifactPaths.count > 3 ? " (+\((r.tamperedArtifactPaths.count - 3).formatted()) more)" : ""
            return "TAMPERED: \(shown)\(extra)"
        }
        if r.artifactsVerifiedCount == 0 && r.artifactsTotalPinned > 0 {
            return "0/\(r.artifactsTotalPinned.formatted()) cached — pre-warm in Overview before proving"
        }
        return "\(r.artifactsVerifiedCount.formatted())/\(r.artifactsTotalPinned.formatted()) pinned .br files actively re-hashed with 0 mismatches"
    }
    private func oracleDetail(_ r: PrivacyAuditReport) -> String {
        guard r.chainlinkLive, let eth = r.ethUsdPrice else {
            return "Live Chainlink feed check unavailable (offline or unsupported chain)"
        }
        let ageSuffix = r.oracleAgeSeconds.map { " · age \(NoteLockReason.formatCountdown(Int64(max(0, $0))))" } ?? ""
        let usdcText = r.usdcUsdPrice.map { "USDC/USD $\(ShieldedDecimalParser.formattedDisplay($0, maxFractionDigits: 4))" } ?? "USDC/USD unavailable (no feed)"
        return "ETH/USD $\(ShieldedDecimalParser.formattedDisplay(eth, maxFractionDigits: 2)) · \(usdcText)\(ageSuffix)"
    }
    private func runAudit() async {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if previewOnly { return }
        #endif
        auditSeq += 1
        let seq = auditSeq
        isRunning = true
        errorMessage = nil
        defer { if auditSeq == seq { isRunning = false } }
        do {
            let next = try await wallet.runPrivacyAudit()
            guard auditSeq == seq else { return }
            report = next
        } catch {
            guard auditSeq == seq else { return }
            errorMessage = ShieldedWallet.message(for: error) ?? error.localizedDescription
        }
    }
    private func runWhir() async { whirRunning = true; whirError = nil; defer { whirRunning = false }; do { whirResult = try await wallet.runLeanPcsWhirClaim(numVariables: whirNumVariables) } catch { whirError = ShieldedWallet.message(for: error) ?? error.localizedDescription } }
}

private struct AuditCheckRow: View {
    enum Status { case passed, attention, pending }
    let title, detail: String; let status: Status
    init(title: String, detail: String, passed: Bool) { self.title = title; self.detail = detail; self.status = passed ? .passed : .attention }
    init(title: String, detail: String, status: Status) { self.title = title; self.detail = detail; self.status = status }
    private var symbol: String { switch status { case .passed: "checkmark.circle.fill"; case .attention: "exclamationmark.triangle.fill"; case .pending: "clock.fill" } }
    private var tint: Color { switch status { case .passed: .green; case .attention: .orange; case .pending: .secondary } }
    private var statusWord: String { switch status { case .passed: "Passed"; case .attention: "Attention"; case .pending: "Pending" } }
    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Image(systemName: symbol).font(.body).foregroundStyle(tint).padding(.top, 1).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: title).font(.body.weight(.medium)).monospacedDigit().fixedSize(horizontal: false, vertical: true)
                Text(verbatim: detail).font(.caption).monospacedDigit().foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
        }.padding(.vertical, 2).accessibilityElement(children: .combine).accessibilityLabel("\(title): \(statusWord). \(detail)")
    }
}

struct ShieldedEphemeralVaultsRecoveryView: View {
    let wallet: ShieldedWallet
    @Binding var isSweeping: Bool
    @State private var isLoading = false; @State private var sweepingIndex: UInt32?
    @State private var errorMessage: String?; @State private var sweptNotice: String?; @State private var visibleVaultCount = 50
    private static let pageSize = 50

    init(wallet: ShieldedWallet, isSweeping: Binding<Bool> = .constant(false)) {
        self.wallet = wallet
        self._isSweeping = isSweeping
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Label("One-time ephemeral vaults", systemImage: "arrow.uturn.backward.circle").font(.headline).fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 6)
                if isLoading { ProgressView().controlSize(.small) }
                Button("Refresh") { Task { await reload() } }.controlSize(.small).disabled(isLoading || sweepingIndex != nil).fixedSize()
            }
            if let errorMessage { ShieldedWalletProblemText(message: errorMessage) }
            if let sweptNotice { Label(sweptNotice, systemImage: "checkmark.circle.fill").font(.caption).foregroundStyle(sweptNotice.contains("reverted") ? .red : (sweptNotice.contains("awaiting") || sweptNotice.contains("screening") ? .orange : .green)).fixedSize(horizontal: false, vertical: true) }
            if wallet.ephemeralVaults.isEmpty {
                Text("One-time addresses derived for Private AI funding appear here so any leftover funds can always be re-shielded back to your private 0zk pool.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            } else {
                LazyVStack(spacing: 0) {
                    ForEach(Array(wallet.ephemeralVaults.prefix(visibleVaultCount).enumerated()), id: \.element.id) { idx, v in
                        if idx > 0 { Divider() }
                        EphemeralVaultRow(vault: v, isBasePPv2: wallet.network == .base, isSweeping: sweepingIndex == v.addressIndex, canSweep: wallet.online && sweepingIndex == nil && v.hasRecoverableBalance && !v.isSwept) { sweep(v.addressIndex) }
                    }
                    PagedListFooter(total: wallet.ephemeralVaults.count, visible: $visibleVaultCount, step: Self.pageSize, verb: "Load").padding(.top, 8)
                }
            }
            Text("Sweeps always re-shield directly into your Private Funds pool (Privacy Pools v2 on Base, RAILGUN 0zk elsewhere) and never touch your main public EOA.").font(.caption2).foregroundStyle(.tertiary).fixedSize(horizontal: false, vertical: true)
        }
        .modalEditingGuard(sweepingIndex != nil)
        .onChange(of: sweepingIndex) { _, next in isSweeping = (next != nil) }
        .onDisappear { isSweeping = false }
        .task { await reload() }
    }

    private func reload() async { isLoading = true; errorMessage = nil; defer { isLoading = false }; do { _ = try await wallet.loadEphemeralVaults() } catch { errorMessage = ShieldedWallet.message(for: error) ?? error.localizedDescription } }
    private func sweep(_ index: UInt32) {
        errorMessage = nil; sweptNotice = nil; sweepingIndex = index
        Task {
            defer { sweepingIndex = nil }
            do {
                let r = try await wallet.sweepEphemeralVault(addressIndex: index)
                let proto = r.isPrivacyPoolsV2 ? "Privacy Pools v2" : "your shielded 0zk pool"
                let amt = ShieldedDecimalParser.formattedDisplay(r.sweptAmountDecimal)
                if r.isReverted { errorMessage = "Sweep tx \(ShieldedWalletAddress.short(r.txHash)) reverted on-chain — funds remain recoverable in Vault #\(index.formatted())." }
                else if r.isPendingInFlight { sweptNotice = r.settlementStatus == "asp_screening_pending" ? "Submitted \(amt) \(r.sweptTokenSymbol) into \(proto) — awaiting ASP screening approval." : "Submitted \(amt) \(r.sweptTokenSymbol) sweep tx (\(ShieldedWalletAddress.short(r.txHash))) — awaiting on-chain confirmation." }
                else { sweptNotice = "Shielded \(amt) \(r.sweptTokenSymbol) from Vault #\(index.formatted()) directly into \(proto)." }
            } catch { if let msg = ShieldedWallet.message(for: error) { errorMessage = msg } }
        }
    }
}

private struct EphemeralVaultRow: View {
    let vault: EphemeralVaultStatus; let isBasePPv2, isSweeping, canSweep: Bool; let onSweep: () -> Void
    private var title: String {
        if let t = PrivateAIFundingTarget(rawValue: vault.target) { return t.title }
        switch vault.target.lowercased() { case "swap:cow": return "CoW Swap"; case "swap:across": return "Across Bridge"; case "swap:cctp": return "CCTP Bridge"; case "darkbloom_payout", "darkbloom payout": return "Darkbloom Payout"; default: return vault.target }
    }
    @ViewBuilder private var statusView: some View {
        if vault.status == "order_submitted" || vault.activationStatus == "order_submitted" { ShieldedWalletPill(words: "Order submitted", color: .orange) }
        else if vault.status == "allocated_unfunded" { ShieldedWalletPill(words: "Reserved (unfunded)", color: .gray) }
        else { Text(vault.isSwept ? (isBasePPv2 ? "Shielded (PPv2)" : "Swept to 0zk") : (vault.isActivated ? "Activated" : "Funded")).font(.caption).foregroundStyle(.secondary).fixedSize() }
    }
    private var liveBalancesText: String {
        if vault.balanceReadFailed == true { return "Balance read failed over RPC — refresh" }
        let weth = vault.liveWethDecimal.map { " · \(ShieldedDecimalParser.formattedDisplay($0)) WETH" } ?? ""
        let net = vault.polledChainId.map { $0 == 8453 ? " (Base)" : ($0 == 1 ? " (Ethereum)" : "") } ?? ""
        return "Live: \(ShieldedDecimalParser.formattedDisplay(vault.liveUsdcDecimal)) USDC · \(ShieldedDecimalParser.formattedDisplay(vault.liveEthDecimal)) ETH\(weth)\(net)"
    }
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    Text("#\(vault.addressIndex.formatted())").font(.caption.monospaced()).foregroundStyle(.secondary).fixedSize()
                    Text(title).font(.callout.weight(.medium)).lineLimit(1).truncationMode(.tail).help(title).fixedSize()
                    statusView
                    Spacer(minLength: 6)
                    ShieldedWalletAddress(address: vault.ephemeralAddress).fixedSize()
                }
                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 8) {
                        Text("#\(vault.addressIndex.formatted())").font(.caption.monospaced()).foregroundStyle(.secondary).fixedSize()
                        Text(title).font(.callout.weight(.medium)).lineLimit(1).truncationMode(.tail).help(title)
                        Spacer(minLength: 4)
                    }
                    TMFlowLayout(spacing: 8, lineSpacing: 4) {
                        statusView
                        ShieldedWalletAddress(address: vault.ephemeralAddress).fixedSize()
                    }
                }
            }
            let provider = vault.destinationDepositAddress?.trimmingCharacters(in: .whitespacesAndNewlines)
            let hop2 = vault.activationTxHash?.trimmingCharacters(in: .whitespacesAndNewlines)
            let hasProvider = provider.map { !$0.isEmpty } ?? false
            let hasHop2 = hop2.map { !$0.isEmpty } ?? false
            if hasProvider || hasHop2 {
                TMFlowLayout(spacing: 8, lineSpacing: 4) {
                    if let d = provider, !d.isEmpty {
                        HStack(spacing: 4) {
                            Text("Provider:").font(.caption2).foregroundStyle(.secondary).fixedSize()
                            ShieldedWalletAddress(address: d).fixedSize()
                        }
                    }
                    if let h = hop2, !h.isEmpty {
                        HStack(spacing: 4) {
                            Text("Hop 2:").font(.caption2).foregroundStyle(.secondary).fixedSize()
                            ShieldedWalletAddress(address: h).fixedSize()
                        }
                    }
                }
            }
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 10) {
                    Text(liveBalancesText).font(.caption).monospacedDigit().foregroundStyle(.secondary).fixedSize()
                    Spacer(minLength: 8)
                    sweepControl
                }
                VStack(alignment: .leading, spacing: 6) {
                    Text(liveBalancesText).font(.caption).monospacedDigit().foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    sweepControl
                }
            }
        }.padding(.vertical, 10)
    }
    @ViewBuilder private var sweepControl: some View {
        if isSweeping {
            HStack(spacing: 6) {
                ProgressView().controlSize(.small)
                Text("Re-shielding…").font(.caption).foregroundStyle(.secondary).fixedSize()
            }
        } else if canSweep {
            Button(isBasePPv2 ? "Shield into PPv2" : "Sweep to 0zk", action: onSweep).controlSize(.small).buttonStyle(.cloakPush).fixedSize()
        } else if let blocked = vault.sweepBlockedReason, !vault.isSwept {
            Text(blocked).font(.caption2).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
        }
    }
}
