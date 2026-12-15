#if DEBUG || CLOAK_SHIELDED_WALLET_DEV
import AppKit
import CloakChat
import CloakSupervisor
import CoreImage.CIFilterBuiltins
import SwiftUI

private enum AztecTab: String, CaseIterable, Identifiable {
    case assets = "Assets"
    case permissions = "Permissions"
    case activity = "Activity"
    var id: Self { self }
}

private enum AztecBridgeMode: String, CaseIterable, Identifiable {
    case deposit = "Bridge from Ethereum"
    case withdraw = "Withdraw to Ethereum"
    var id: Self { self }
}

private enum AztecWalletSheet: Identifiable {
    case send
    case receive
    case bridge
    case claimBridge(AztecBalancesSnapshot.PendingBridgeClaim)
    case exportBackup
    case restoreBackup
    case externalURL(URL)

    var id: String {
        switch self {
        case .send: "send"
        case .receive: "receive"
        case .bridge: "bridge"
        case .claimBridge(let claim): "claim:\(claim.claimId)"
        case .exportBackup: "exportBackup"
        case .restoreBackup: "restoreBackup"
        case .externalURL(let url): "external:\(url.absoluteString)"
        }
    }
}

private struct AdaptiveSplitRow<Leading: View, Trailing: View>: View {
    let spacing: CGFloat
    @ViewBuilder let leading: () -> Leading
    @ViewBuilder let trailing: () -> Trailing

    init(
        spacing: CGFloat = 8,
        @ViewBuilder leading: @escaping () -> Leading,
        @ViewBuilder trailing: @escaping () -> Trailing
    ) {
        self.spacing = spacing
        self.leading = leading
        self.trailing = trailing
    }

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: spacing) {
                leading()
                Spacer(minLength: spacing)
                trailing()
            }
            VStack(alignment: .leading, spacing: 6) {
                leading()
                trailing()
            }
        }
    }
}

private struct AztecQRCodeView: View {
    let payload: String
    private static let context = CIContext()

    private var qrImage: NSImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(payload.utf8)
        filter.correctionLevel = "M"
        guard let output = filter.outputImage else { return nil }
        let scaled = output.transformed(by: CGAffineTransform(scaleX: 7, y: 7))
        guard let cg = Self.context.createCGImage(scaled, from: scaled.extent) else { return nil }
        return NSImage(cgImage: cg, size: NSSize(width: 156, height: 156))
    }

    var body: some View {
        if let image = qrImage {
            Image(nsImage: image)
                .interpolation(.none)
                .resizable()
                .scaledToFit()
                .frame(width: 152, height: 152)
                .padding(10)
                .background(Color.white, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                .accessibilityLabel("Aztec QR code")
        }
    }
}

struct AztecWalletView: View {
    private static let releasesURL = URL(string: "https://github.com/regents-ai/cloak/releases")!
    private static let docsURL = URL(string: "https://docs.aztec.network")!
    private static let minBackupPassphraseLength = 12
    private static let customTokenTag = "__custom__"

    @Bindable var wallet: AztecWallet = .shared
    @State private var selectedTab: AztecTab = .assets
    @State private var selectedAccountType: AztecAccountType = .ecdsaR1SecureEnclave
    @State private var showTechnicalDetails = false
    @State private var showAdvancedFees = false
    @State private var historyLimit = 25
    @State private var activeSheet: AztecWalletSheet?

    @State private var receiveTokenTag = ""
    @State private var receiveCustomToken = ""
    @State private var receiveAmountDecimal = ""
    @State private var receiveMemo = ""

    @State private var sendRawInput = ""
    @State private var sendTokenTag = ""
    @State private var sendCustomToken = ""
    @State private var sendAmountDecimal = ""
    @State private var sendFeeRail = "private_fpc"
    @State private var sendMaxFeeAtomic = "100000"
    @State private var allowPublicHandshake = false
    @State private var allowPublicFeeJuice = false

    @State private var bridgeMode: AztecBridgeMode = .deposit
    @State private var bridgeTokenTag = ""
    @State private var bridgeAmountDecimal = ""
    @State private var withdrawRecipientL1 = ""
    @State private var withdrawPermissionlessRelayer = true
    @State private var withdrawPinnedCallerL1 = ""
    @State private var claimL1Finalized = false
    @State private var claimL2TreeIncluded = false
    @State private var claimL2Finalized = false

    @State private var backupPassphrase = ""
    @State private var backupConfirmPassphrase = ""
    @State private var restoreEnvelopeInput = ""
    @State private var restorePassphrase = ""

    private static func isValidBytes32(_ raw: String) -> Bool {
        let s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return s.hasPrefix("0x") && s.count == 66 && s.dropFirst(2).allSatisfy { $0.isASCII && $0.isHexDigit }
    }

    private static func isValidL1Address(_ raw: String) -> Bool {
        let s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return s.hasPrefix("0x") && s.count == 42 && s.dropFirst(2).allSatisfy { $0.isASCII && $0.isHexDigit }
    }

    private static func isValidNonNegativeAtomic(_ raw: String) -> Bool {
        let s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return !s.isEmpty && s.count <= 38 && s.allSatisfy { $0.isASCII && $0.isNumber }
    }

    private var defaultToken: AztecCuratedToken? { wallet.availableTokens.first }

    private func resolvedToken(for tag: String) -> AztecCuratedToken? {
        if tag == Self.customTokenTag { return nil }
        return wallet.availableTokens.first { $0.l2TokenAddress == tag } ?? defaultToken
    }

    private func resolvedTarget(tag: String, custom: String) -> (address: String, decimals: Int)? {
        if tag == Self.customTokenTag {
            let trimmed = custom.trimmingCharacters(in: .whitespacesAndNewlines)
            return Self.isValidBytes32(trimmed) ? (trimmed, 0) : nil
        }
        guard let tok = resolvedToken(for: tag) else { return nil }
        return (tok.l2TokenAddress, tok.decimals)
    }

    private var resolvedReceiveTarget: (address: String, decimals: Int)? {
        resolvedTarget(tag: receiveTokenTag, custom: receiveCustomToken)
    }

    private var receiveAtomicAmount: String? {
        resolvedReceiveTarget.flatMap { AztecAmountFormatter.parseDecimalToAtomic(receiveAmountDecimal, decimals: $0.decimals) }
    }

    private var isValidReceiveInput: Bool {
        receiveAtomicAmount != nil && receiveMemo.utf8.count <= 256
    }

    private var resolvedSendBareTarget: (address: String, decimals: Int)? {
        resolvedTarget(tag: sendTokenTag, custom: sendCustomToken)
    }

    private var sendBareAtomicAmount: String? {
        resolvedSendBareTarget.flatMap { AztecAmountFormatter.parseDecimalToAtomic(sendAmountDecimal, decimals: $0.decimals) }
    }

    private var canPrepareSend: Bool {
        guard let inspected = wallet.inspectedRequest,
              inspected.valid,
              inspected.kind != "zkmoney_bearer_claim_link",
              !(inspected.expired ?? false),
              !(inspected.networkMismatch ?? false),
              Self.isValidNonNegativeAtomic(sendMaxFeeAtomic) else {
            return false
        }
        if inspected.requiresPublicHandshake && !allowPublicHandshake { return false }
        if sendFeeRail == "native_fee_juice" && !allowPublicFeeJuice { return false }
        if inspected.kind == "aztec_bare_address" {
            return sendBareAtomicAmount != nil
        }
        return true
    }

    private var activeBridgeToken: AztecCuratedToken? { resolvedToken(for: bridgeTokenTag) }

    private var bridgeAtomicAmount: String? {
        guard let tok = activeBridgeToken else { return nil }
        return AztecAmountFormatter.parseDecimalToAtomic(bridgeAmountDecimal, decimals: tok.decimals)
    }

    private var canSubmitBridge: Bool {
        guard bridgeAtomicAmount != nil else { return false }
        if bridgeMode == .deposit { return activeBridgeToken != nil }
        guard Self.isValidL1Address(withdrawRecipientL1) else { return false }
        if !withdrawPermissionlessRelayer { return Self.isValidL1Address(withdrawPinnedCallerL1) }
        return true
    }

    private var canExportBackup: Bool {
        backupPassphrase.count >= Self.minBackupPassphraseLength && backupPassphrase == backupConfirmPassphrase
    }

    private var canRestoreBackup: Bool {
        !restoreEnvelopeInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && restorePassphrase.count >= Self.minBackupPassphraseLength
    }

    var body: some View {
        let pack = Launch.supervisor.manifest.pack(.aztec)
        let packState = Launch.supervisor.runtimePacks.state(for: .aztec)
        let needsReconcile = wallet.needsReconcile
        let busyNote = wallet.torBootstrapping ? "Starting isolated Tor circuit…" : nil

        Form {
            Section {
                headerRow(needsReconcile: needsReconcile)
                if wallet.account != nil {
                    Picker("Section", selection: $selectedTab) {
                        Text("Assets").tag(AztecTab.assets)
                        Text(wallet.activeAuthWitCount > 0 ? "Permissions (\(wallet.activeAuthWitCount))" : "Permissions")
                            .tag(AztecTab.permissions)
                        Text("Activity").tag(AztecTab.activity)
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                }
            }

            if !wallet.online {
                Section {
                    InlineNoticeBanner(
                        wallet.offlineSessionEnforced
                            ? "Strict Offline Session blocks Aztec network requests."
                            : "Local only blocks Aztec network access.",
                        title: "Offline", tone: .off, symbol: "lock.fill"
                    )
                }
            }

            if !wallet.hasLocalHelperBinary || packState.isBusy {
                Section("Aztec Runtime Pack") {
                    RuntimePackInstallCard(
                        title: "Aztec private runtime",
                        pack: pack, state: packState, fallbackURL: Self.releasesURL,
                        summary: "Installs the verified Aztec helper, Apple Silicon Barretenberg prover, and CRS pack.",
                        offlineNotice: "Switch out of Local only to download over Tor.",
                        online: wallet.online, busyNote: busyNote, routeLabel: "over Tor",
                        errorDetail: wallet.lastError,
                        onStart: { Task { await wallet.installRuntimePack() } },
                        onCancel: { Launch.supervisor.runtimePacks.cancel(.aztec) }
                    )
                }
            }

            if let err = wallet.lastError {
                Section { ShieldedWalletProblemText(message: err) }
            }

            if let acct = wallet.account {
                switch selectedTab {
                case .assets:
                    assetsTabSections(account: acct, needsReconcile: needsReconcile)
                case .permissions:
                    permissionsTabSections
                case .activity:
                    activityTabSections(needsReconcile: needsReconcile)
                }
            } else {
                lockedOnboardingSection
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .contentMargins(.top, 8, for: .scrollContent)
        .textSelection(.enabled)
        .task {
            wallet.refreshLocalPresence()
            syncDefaultTokenTags()
        }
        .onChange(of: wallet.network) { _, _ in
            resetDrafts(includeReceive: true)
            syncDefaultTokenTags()
            activeSheet = nil
        }
        .onChange(of: wallet.account == nil) { _, isLocked in
            if isLocked {
                resetDrafts(includeReceive: true)
                selectedTab = .assets
                if case .externalURL = activeSheet {} else if case .restoreBackup = activeSheet {} else {
                    activeSheet = nil
                }
            } else {
                syncDefaultTokenTags()
            }
        }
        .onChange(of: wallet.pendingReview != nil) { _, hasReview in
            if hasReview && activeSheet == nil { activeSheet = .send }
        }
        .sheet(item: $activeSheet, onDismiss: handleSheetDismiss) { sheet in
            switch sheet {
            case .externalURL(let url):
                ExternalBrowserConfirmSheet(
                    url: url,
                    onConfirm: { NSWorkspace.shared.open(url) },
                    onClose: { activeSheet = nil }
                )
            case .receive: receiveSheet
            case .send: sendOrReviewSheet
            case .bridge: bridgeSheet
            case .claimBridge(let claim): claimBridgeSheet(claim)
            case .exportBackup: exportBackupSheet
            case .restoreBackup: restoreBackupSheet
            }
        }
    }

    private func headerRow(needsReconcile: Bool) -> some View {
        let dotColor: Color = needsReconcile ? .orange : (wallet.account == nil ? .secondary : .green)
        let statusLabel: String? = {
            if wallet.torBootstrapping { return "Connecting over Tor…" }
            if wallet.proving { return wallet.provingStageLabel ?? "Generating proof…" }
            if needsReconcile { return nil }
            return wallet.account == nil ? "Locked" : "Ready"
        }()

        return AdaptiveSplitRow {
            HStack(spacing: 8) {
                Circle()
                    .fill(dotColor)
                    .frame(width: 8, height: 8)
                Text("Aztec Private")
                    .font(.headline)
                    .lineLimit(1)
                    .fixedSize()
                if let statusLabel {
                    Text(verbatim: "· \(statusLabel)")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.tail)
                }
                if needsReconcile {
                    ShieldedWalletPill(words: "Needs reconcile", color: .orange, flexible: true)
                }
            }
        } trailing: {
            HStack(spacing: 8) {
                Picker(
                    "Aztec Network",
                    selection: Binding(get: { wallet.network }, set: { wallet.selectNetwork($0) })
                ) {
                    Text("Testnet Alpha").tag(AztecNetwork.testnet)
                    Text("Local Sandbox").tag(AztecNetwork.sandbox)
                }
                .pickerStyle(.menu)
                .labelsHidden()
                .fixedSize()
                .disabled(wallet.busy || wallet.proving)
                if wallet.account != nil {
                    Button("Lock") { wallet.lock() }
                        .controlSize(.small)
                        .fixedSize()
                        .disabled(wallet.proving)
                }
            }
        }
    }

    private var lockedOnboardingSection: some View {
        Section("Private Account") {
            Text("Hold and send confidential notes on Aztec with local Apple Silicon proving and Tor routing. Keys stay on this Mac.")
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)

            if !wallet.hasWallet {
                Picker("Account Security", selection: $selectedAccountType) {
                    Text("Apple Secure Enclave (Touch ID Hardware AA)").tag(AztecAccountType.ecdsaR1SecureEnclave)
                    Text("Schnorr (Portable Backup)").tag(AztecAccountType.schnorr)
                }
                .disabled(wallet.busy || wallet.proving)
                Text(
                    selectedAccountType == .ecdsaR1SecureEnclave
                        ? "Recommended: generates a secp256r1 hardware key bound to your Aztec account contract."
                        : "Standard Aztec Schnorr account contract for portable encrypted backups."
                )
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            }

            HStack(spacing: 8) {
                Button(wallet.hasWallet ? "Unlock Aztec Account" : "Create Aztec Account") {
                    Task { await wallet.openOrCreateAccount(create: !wallet.hasWallet, accountType: selectedAccountType) }
                }
                .buttonStyle(.cloakProminent)
                .disabled(wallet.busy || wallet.proving || !wallet.hasLocalHelperBinary)

                if !wallet.hasWallet {
                    Button("Restore Backup…") {
                        resetDrafts()
                        wallet.lastError = nil
                        activeSheet = .restoreBackup
                    }
                    .disabled(wallet.busy || wallet.proving || !wallet.hasLocalHelperBinary)
                }
            }
        }
    }

    @ViewBuilder
    private func assetsTabSections(account acct: AztecAccountSummary, needsReconcile: Bool) -> some View {
        if needsReconcile {
            Section {
                InlineNoticeBanner(
                    "Finish L1 bridge scan and pending transaction reconciliation to unlock sending and bridging.",
                    title: "Reconciliation Required", tone: .attention, symbol: "exclamationmark.triangle.fill"
                )
            }
        }

        Section("Quick Actions") {
            AdaptiveSplitRow {
                HStack(spacing: 8) {
                    if needsReconcile {
                        Button(wallet.busy ? "Reconciling…" : "Reconcile Now") {
                            Task { await wallet.syncAndReconcile() }
                        }
                        .buttonStyle(.cloakProminent)
                        .disabled(!wallet.online || wallet.busy || wallet.proving)
                    } else {
                        Button("Send…") {
                            resetDrafts()
                            syncDefaultTokenTags()
                            wallet.clearInspectedRequest()
                            wallet.lastError = nil
                            activeSheet = .send
                        }
                        .buttonStyle(.cloakProminent)
                        .disabled(!wallet.online || wallet.busy || wallet.proving)
                    }
                    Button("Receive…") {
                        syncDefaultTokenTags()
                        wallet.lastError = nil
                        activeSheet = .receive
                    }
                    .disabled(wallet.busy || wallet.proving || needsReconcile)
                }
            } trailing: {
                HStack(spacing: 8) {
                    Button("Bridge…") {
                        resetDrafts()
                        syncDefaultTokenTags()
                        wallet.clearBridgeDrafts()
                        wallet.lastError = nil
                        activeSheet = .bridge
                    }
                    .disabled(wallet.busy || wallet.proving || needsReconcile)
                    if !needsReconcile {
                        Button(wallet.busy ? "Syncing…" : "Sync") {
                            Task { await wallet.syncAndReconcile() }
                        }
                        .controlSize(.small)
                        .disabled(!wallet.online || wallet.busy || wallet.proving)
                    }
                }
            }
            if let summary = wallet.lastProvingSummary {
                Label(summary, systemImage: "bolt.shield")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }

        Section("Confidential Balances") {
            let balanceMap = Dictionary(
                uniqueKeysWithValues: (wallet.balances?.spendablePrivate ?? []).map {
                    ($0.tokenAddress.lowercased(), $0.amountAtomic)
                }
            )
            ForEach(wallet.availableTokens) { token in
                let rawAtomic = balanceMap[token.l2TokenAddress.lowercased()] ?? "0"
                let formatted = AztecAmountFormatter.format(atomic: rawAtomic, decimals: token.decimals, symbol: token.symbol)
                AdaptiveSplitRow(spacing: 10) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(verbatim: token.symbol)
                            .font(.callout.weight(.semibold))
                            .lineLimit(1)
                            .truncationMode(.tail)
                        Text(verbatim: token.name)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .lineLimit(2)
                            .truncationMode(.tail)
                    }
                } trailing: {
                    Text(verbatim: formatted)
                        .font(.callout.monospacedDigit())
                        .lineLimit(1)
                        .minimumScaleFactor(0.75)
                        .truncationMode(.middle)
                        .privacySensitive()
                }
            }
            let extraBalances = (wallet.balances?.spendablePrivate ?? []).filter { bal in
                !wallet.availableTokens.contains { $0.l2TokenAddress.caseInsensitiveCompare(bal.tokenAddress) == .orderedSame }
            }
            ForEach(extraBalances) { bal in
                LabeledContent(bal.symbol ?? "Custom Token") {
                    Text(verbatim: "\(bal.amountAtomic) units")
                        .monospacedDigit()
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .privacySensitive()
                }
            }
        }

        let pendingClaims = wallet.balances?.pendingBridgeClaims ?? []
        if !pendingClaims.isEmpty {
            Section("Pending L1 → L2 Bridge Claims") {
                ForEach(pendingClaims) { claim in
                    AdaptiveSplitRow {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(verbatim: wallet.formatAmount(atomic: claim.amountAtomic, tokenAddress: claim.tokenAddress, isL1: true))
                                .font(.callout.weight(.medium).monospacedDigit())
                                .lineLimit(1)
                                .minimumScaleFactor(0.75)
                                .truncationMode(.middle)
                            Text(verbatim: "Deposit #\(claim.depositNonce) · \(claim.status)")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                        }
                    } trailing: {
                        Button("Claim…") {
                            claimL1Finalized = claim.status == "claiming"
                            claimL2TreeIncluded = claim.status == "claiming"
                            claimL2Finalized = false
                            wallet.lastError = nil
                            activeSheet = .claimBridge(claim)
                        }
                        .controlSize(.small)
                        .fixedSize()
                        .disabled(wallet.busy || wallet.proving || needsReconcile)
                    }
                }
            }
        }

        Section("Account & Recovery") {
            LabeledContent("Aztec Address") {
                ShieldedWalletAddress(address: acct.accountAddress, copyLabel: "Copy Aztec address")
            }
            LabeledContent("Signing Protection") {
                Text(verbatim: wallet.activeAccountType.shortLabel)
                    .foregroundStyle(.secondary)
            }
            HStack(spacing: 8) {
                Button("Export Encrypted Backup…") {
                    resetDrafts()
                    wallet.clearExportedBackup()
                    wallet.lastError = nil
                    activeSheet = .exportBackup
                }
                .disabled(wallet.busy || wallet.proving)
                Spacer()
                Button("Aztec Docs ↗") { activeSheet = .externalURL(Self.docsURL) }
                    .buttonStyle(.borderless)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            DisclosureGroup(isExpanded: $showTechnicalDetails) {
                LabeledContent("Synced Block") {
                    Text(verbatim: "\(wallet.balances?.syncedBlock ?? 0)").monospacedDigit().foregroundStyle(.secondary)
                }
                LabeledContent("Contract") {
                    Text(verbatim: wallet.balances?.accountContractName ?? acct.accountContractName ?? "SchnorrAccountContract")
                        .font(.caption.monospaced()).foregroundStyle(.secondary)
                }
                if let p256 = wallet.balances?.p256PublicKeyHex ?? acct.p256PublicKeyHex {
                    LabeledContent("Secure Enclave P-256") {
                        ShieldedWalletAddress(address: p256, sensitive: false, copyLabel: "Copy P-256 public key")
                    }
                }
                LabeledContent("Public Fee Juice") {
                    Text(verbatim: "\(wallet.balances?.feeCredit.amountAtomic ?? "0") \(wallet.balances?.feeCredit.asset ?? "FEE_JUICE")")
                        .monospacedDigit().foregroundStyle(.secondary)
                }
                LabeledContent("Local Prover") {
                    Text(verbatim: wallet.balances?.proverActive == true ? "Active (native bb)" : "Standby (native bb)")
                        .font(.caption).foregroundStyle(.secondary)
                }
                Text("Cryptography note: Aztec UltraHonk currently uses BN254. Keep shielded Testnet Alpha balances modest; Mainnet remains locked until independent security audit completes.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            } label: {
                Text("Technical details")
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .contentShape(Rectangle())
            }
        }
    }

    @ViewBuilder
    private var permissionsTabSections: some View {
        Section("App Permissions (AuthWit)") {
            Text("Apps and contracts you explicitly authorize to act on your private account. Permissions are contract-scoped and time-limited.")
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)

            if wallet.authWits.isEmpty {
                VStack(alignment: .leading, spacing: 4) {
                    Text("No active permissions")
                        .font(.callout.weight(.medium))
                    Text("When you approve a private swap or dApp permission via Wallet SDK, it appears here with a 1-click Revoke button.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(.vertical, 4)
            } else {
                ForEach(wallet.authWits) { grant in
                    HStack(alignment: .top, spacing: 10) {
                        VStack(alignment: .leading, spacing: 3) {
                            HStack(spacing: 6) {
                                Text(verbatim: grant.callerLabel)
                                    .font(.callout.weight(.medium))
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                                Text(verbatim: grant.visibility == "private" ? "Private" : "Public")
                                    .font(.caption2)
                                    .foregroundStyle(.secondary)
                                    .fixedSize()
                            }
                            Text(verbatim: grant.scopeSummary)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .lineLimit(3)
                                .truncationMode(.tail)
                                .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                                .fixedSize(horizontal: false, vertical: true)
                            Text(verbatim: "Expires \(Date(timeIntervalSince1970: TimeInterval(grant.expiresAtUnix)).formatted(date: .abbreviated, time: .shortened))")
                                .font(.caption2)
                                .foregroundStyle(.tertiary)
                                .lineLimit(1)
                        }
                        .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                        if grant.status == "active" {
                            Button("Revoke") {
                                Task { await wallet.revokeAuthWit(grant.authwitId) }
                            }
                            .controlSize(.small)
                            .fixedSize()
                            .disabled(wallet.busy || wallet.proving)
                        } else {
                            Text(verbatim: grant.status.capitalized)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .fixedSize()
                        }
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func activityTabSections(needsReconcile: Bool) -> some View {
        let txs = wallet.balances?.recentTransactions ?? []
        Section("Transactions") {
            if txs.isEmpty {
                Text("No Aztec transactions yet.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            } else {
                LazyVStack(alignment: .leading, spacing: 8) {
                    ForEach(Array(txs.prefix(historyLimit))) { tx in
                        AdaptiveSplitRow {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(verbatim: humanActionTitle(tx.actionKind))
                                    .font(.callout.weight(.medium))
                                    .lineLimit(1)
                                    .truncationMode(.tail)
                                HStack(spacing: 6) {
                                    if let tok = tx.tokenAddress, let amt = tx.amountAtomic {
                                        Text(verbatim: wallet.formatAmount(atomic: amt, tokenAddress: tok))
                                            .font(.caption.monospacedDigit())
                                            .lineLimit(1)
                                            .truncationMode(.middle)
                                            .privacySensitive()
                                    }
                                    ShieldedWalletAddress(address: tx.txHash, sensitive: false)
                                }
                            }
                            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                        } trailing: {
                            VStack(alignment: .trailing, spacing: 2) {
                                Text(verbatim: humanTxStatus(tx.status))
                                    .font(.caption.weight(.medium))
                                    .foregroundStyle(tx.status == "finalized" ? .green : .orange)
                                    .lineLimit(1)
                                if let ms = tx.provingDurationMs, ms > 0 {
                                    Text(verbatim: String(format: "%.1fs · %@", Double(ms) / 1_000.0, tx.proverEngine ?? "bb"))
                                        .font(.caption2.monospacedDigit())
                                        .foregroundStyle(.secondary)
                                        .lineLimit(1)
                                        .truncationMode(.tail)
                                }
                            }
                            .fixedSize(horizontal: true, vertical: false)
                        }
                    }
                }
                PagedListFooter(total: txs.count, visible: $historyLimit, step: 25, style: .pushFullWidth)
            }
            HStack {
                Spacer()
                Button(wallet.busy ? "Working…" : (needsReconcile ? "Reconcile" : "Refresh")) {
                    Task { await wallet.syncAndReconcile() }
                }
                .controlSize(.small)
                .disabled(!wallet.online || wallet.busy || wallet.proving)
            }
        }
    }

    private var receiveSheet: some View {
        let qrPayload = wallet.paymentRequest?.paymentRequestUri ?? wallet.account?.accountAddress ?? ""
        return ActionSheetChrome(
            title: "Receive Private Funds",
            subtitle: "Share your Aztec address or create a single-use private payment link.",
            symbol: "qrcode", width: 520,
            onDismissRequest: { if !wallet.busy { activeSheet = nil } }
        ) {
            Form {
                if let err = wallet.lastError {
                    Section { ShieldedWalletProblemText(message: err) }
                }
                if !qrPayload.isEmpty {
                    Section(wallet.paymentRequest == nil ? "Your Aztec Address" : "Single-Use Payment Link") {
                        HStack {
                            Spacer()
                            AztecQRCodeView(payload: qrPayload)
                            Spacer()
                        }
                        HStack(spacing: 8) {
                            Text(verbatim: qrPayload)
                                .font(.caption2.monospaced())
                                .lineLimit(2)
                                .truncationMode(.middle)
                                .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                                .privacySensitive()
                            ShieldedCopyButton(text: qrPayload, sensitive: true, label: "Copy")
                                .fixedSize()
                        }
                    }
                }
                Section("Create Private Payment Link") {
                    tokenAmountFields(
                        tag: $receiveTokenTag,
                        custom: $receiveCustomToken,
                        amount: $receiveAmountDecimal,
                        decimals: resolvedReceiveTarget?.decimals ?? 6,
                        onTokenChange: { _ in wallet.clearPaymentRequest() },
                        onFieldChange: { wallet.clearPaymentRequest() }
                    )
                    TextField("Memo (Optional)", text: $receiveMemo, prompt: Text("Plain text, max 256 bytes"))
                        .onChange(of: receiveMemo) { _, _ in wallet.clearPaymentRequest() }
                    if receiveMemo.utf8.count > 256 {
                        Text("Memo exceeds 256-byte limit.").font(.caption).foregroundStyle(.red)
                    }
                    HStack(spacing: 8) {
                        Button(wallet.busy ? "Creating…" : "Create Payment Link") {
                            guard let target = resolvedReceiveTarget, let atomic = receiveAtomicAmount else { return }
                            Task { await wallet.generatePaymentRequest(tokenAddress: target.address, amountAtomic: atomic, memo: receiveMemo) }
                        }
                        .disabled(wallet.busy || !isValidReceiveInput)
                        if wallet.paymentRequest != nil {
                            Button("Show Address QR") { wallet.clearPaymentRequest() }
                                .controlSize(.small)
                        }
                    }
                }
            }
            .formStyle(.grouped)
            .frame(maxHeight: 430)
            .textSelection(.enabled)
        } footer: {
            Spacer()
            Button("Done") { activeSheet = nil }.keyboardShortcut(.cancelAction).disabled(wallet.busy)
        }
        .modalEditingGuard(wallet.busy)
    }

    @ViewBuilder
    private var sendOrReviewSheet: some View {
        if let review = wallet.pendingReview {
            ActionSheetChrome(
                title: "Who can see this?",
                subtitle: "Review privacy exposure before Touch ID approval.",
                symbol: "eye.slash", width: 520,
                onDismissRequest: {
                    if !wallet.proving {
                        wallet.clearPendingReview()
                        activeSheet = nil
                    }
                }
            ) {
                Form {
                    if let err = wallet.lastError {
                        Section { ShieldedWalletProblemText(message: err) }
                    }
                    if wallet.proving {
                        Section {
                            HStack(spacing: 10) {
                                ProgressView().controlSize(.small)
                                Text(verbatim: wallet.provingStageLabel ?? "Generating Apple Silicon proof…")
                                    .font(.callout)
                            }
                        }
                    }
                    if review.isSelfPayment == true {
                        Section {
                            InlineNoticeBanner(
                                "This transfer sends private notes back to your own Aztec address.",
                                title: "Self-Payment", tone: .attention, symbol: "arrow.triangle.2.circlepath"
                            )
                        }
                    }
                    Section("Privacy & Fee Summary") {
                        LabeledContent("Fee Mode") { Text(verbatim: humanFeeRail(review.feeRail)) }
                        LabeledContent("Recipient") {
                            Text(verbatim: review.whoCanSeeThis.recipient).fixedSize(horizontal: false, vertical: true)
                        }
                        LabeledContent("Public Network") {
                            Text(verbatim: review.whoCanSeeThis.publicNetwork).fixedSize(horizontal: false, vertical: true)
                        }
                        LabeledContent("Network Route") {
                            Text(verbatim: review.whoCanSeeThis.outsideServices).fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
                .formStyle(.grouped)
                .frame(maxHeight: 380)
                .textSelection(.enabled)
            } footer: {
                Button("Back") { wallet.clearPendingReview() }.disabled(wallet.proving)
                Button("Cancel") {
                    wallet.clearPendingReview()
                    activeSheet = nil
                }
                .keyboardShortcut(.cancelAction)
                .disabled(wallet.proving)
                Spacer()
                Button(wallet.proving ? "Proving…" : "Approve & Send") {
                    Task {
                        await wallet.approveAndSendPending()
                        if wallet.pendingReview == nil { activeSheet = nil }
                    }
                }
                .buttonStyle(.cloakProminent)
                .disabled(wallet.proving || !wallet.online)
            }
            .modalEditingGuard(wallet.proving)
        } else {
            ActionSheetChrome(
                title: "Send Private Transfer",
                subtitle: "Paste a private payment link or an Aztec address.",
                symbol: "paperplane", width: 540,
                onDismissRequest: { if !wallet.busy { activeSheet = nil } }
            ) {
                Form {
                    if let err = wallet.lastError {
                        Section { ShieldedWalletProblemText(message: err) }
                    }
                    Section("Recipient or Payment Link") {
                        TextField(
                            "Payment Link or Address", text: $sendRawInput,
                            prompt: Text("cloak-aztec-pay:v1:… or 0x…"), axis: .vertical
                        )
                        .lineLimit(2...3)
                        .monospaced()
                        .disabled(wallet.busy)
                        .onChange(of: sendRawInput) { _, _ in
                            wallet.clearInspectedRequest()
                            allowPublicHandshake = false
                        }
                        Button(wallet.busy ? "Inspecting…" : "Continue") {
                            Task { await wallet.inspectPaymentRequest(sendRawInput) }
                        }
                        .disabled(wallet.busy || sendRawInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    }
                    if let inspected = wallet.inspectedRequest {
                        Section("Transfer Details") {
                            if let warning = inspected.warning, !warning.isEmpty {
                                InlineNoticeBanner(
                                    warning,
                                    title: inspected.kind == "zkmoney_bearer_claim_link" ? "Bearer Claim Link" : "Privacy Check",
                                    tone: .attention, symbol: "exclamationmark.triangle.fill"
                                )
                            }
                            if let recipient = inspected.recipient {
                                LabeledContent("Recipient") {
                                    ShieldedWalletAddress(address: recipient, copyLabel: "Copy recipient")
                                }
                            }
                            if inspected.kind == "aztec_payment_request",
                               let tok = inspected.tokenAddress, let amt = inspected.amountAtomic {
                                LabeledContent("Amount") {
                                    Text(verbatim: wallet.formatAmount(atomic: amt, tokenAddress: tok)).monospacedDigit()
                                }
                                if let memo = inspected.memoSanitizedPlainText, !memo.isEmpty {
                                    LabeledContent("Memo") {
                                        Text(verbatim: memo)
                                            .lineLimit(4)
                                            .truncationMode(.tail)
                                            .multilineTextAlignment(.trailing)
                                            .frame(minWidth: 0, maxWidth: .infinity, alignment: .trailing)
                                            .fixedSize(horizontal: false, vertical: true)
                                    }
                                }
                            } else if inspected.kind == "aztec_bare_address" {
                                tokenAmountFields(
                                    tag: $sendTokenTag,
                                    custom: $sendCustomToken,
                                    amount: $sendAmountDecimal,
                                    decimals: resolvedSendBareTarget?.decimals ?? 6,
                                    onTokenChange: { next in
                                        if let tok = resolvedToken(for: next) {
                                            sendMaxFeeAtomic = tok.defaultMaxFeeAtomic
                                        }
                                    },
                                    onFieldChange: {}
                                )
                            }
                            if inspected.kind != "zkmoney_bearer_claim_link" {
                                Picker("Fee Payment", selection: $sendFeeRail) {
                                    Text("Private fee (Recommended)").tag("private_fpc")
                                    Text("Sponsored (Testnet free gas)").tag("sponsored_fpc")
                                    if showAdvancedFees || sendFeeRail == "native_fee_juice" {
                                        Text("Native Fee Juice (Public L2)").tag("native_fee_juice")
                                    }
                                }
                                .onChange(of: sendFeeRail) { _, next in
                                    if next != "native_fee_juice" { allowPublicFeeJuice = false }
                                }
                                if inspected.requiresPublicHandshake {
                                    Toggle("Allow public first-contact handshake for this recipient", isOn: $allowPublicHandshake)
                                }
                                if sendFeeRail == "native_fee_juice" {
                                    Toggle("Acknowledge Native Fee Juice reveals my Aztec address on L2", isOn: $allowPublicFeeJuice)
                                }
                                DisclosureGroup("Advanced fee options", isExpanded: $showAdvancedFees) {
                                    TextField("Max Fee (Atomic)", text: $sendMaxFeeAtomic, prompt: Text("100000"))
                                        .monospacedDigit()
                                    if sendFeeRail != "native_fee_juice" {
                                        Button("Switch to Native Fee Juice (Public L2)") {
                                            sendFeeRail = "native_fee_juice"
                                        }
                                        .font(.caption)
                                    }
                                }
                            }
                        }
                    }
                }
                .formStyle(.grouped)
                .frame(maxHeight: 430)
                .textSelection(.enabled)
            } footer: {
                Button("Cancel") { activeSheet = nil }.keyboardShortcut(.cancelAction).disabled(wallet.busy)
                Spacer()
                Button(wallet.busy ? "Preparing…" : "Review Transfer…") {
                    let inspected = wallet.inspectedRequest
                    let isURI = inspected?.kind == "aztec_payment_request"
                    Task {
                        await wallet.preparePrivateTransfer(
                            paymentRequestUri: isURI ? sendRawInput : nil,
                            recipient: isURI ? nil : inspected?.recipient,
                            tokenAddress: isURI ? nil : resolvedSendBareTarget?.address,
                            amountAtomic: isURI ? nil : sendBareAtomicAmount,
                            feeRail: sendFeeRail,
                            maxFeeAtomic: sendMaxFeeAtomic.trimmingCharacters(in: .whitespacesAndNewlines),
                            allowPublicHandshake: allowPublicHandshake,
                            allowPublicFeeJuice: allowPublicFeeJuice
                        )
                    }
                }
                .buttonStyle(.cloakProminent)
                .disabled(wallet.busy || !wallet.online || !canPrepareSend)
            }
            .modalEditingGuard(wallet.busy)
        }
    }

    private var bridgeSheet: some View {
        ActionSheetChrome(
            title: "Ethereum ↔ Aztec Bridge",
            subtitle: "Move tokens into or out of confidential Aztec notes with deterministic recovery.",
            symbol: "arrow.left.arrow.right.circle", width: 540,
            onDismissRequest: { if !wallet.busy { activeSheet = nil } }
        ) {
            Form {
                if let err = wallet.lastError {
                    Section { ShieldedWalletProblemText(message: err) }
                }
                Section {
                    Picker("Direction", selection: $bridgeMode) {
                        ForEach(AztecBridgeMode.allCases) { mode in Text(mode.rawValue).tag(mode) }
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    .onChange(of: bridgeMode) { _, _ in wallet.clearBridgeDrafts() }
                }

                Section(bridgeMode == .deposit ? "Deposit Details (L1 → Private Aztec)" : "Withdrawal Details (Private Aztec → L1)") {
                    Picker("Token", selection: $bridgeTokenTag) {
                        ForEach(wallet.availableTokens) { tok in
                            Text("\(tok.symbol) — \(tok.name)").tag(tok.l2TokenAddress)
                        }
                    }
                    .onChange(of: bridgeTokenTag) { _, _ in wallet.clearBridgeDrafts() }
                    TextField("Amount", text: $bridgeAmountDecimal, prompt: Text("e.g. 40.00"))
                        .monospacedDigit()
                        .onChange(of: bridgeAmountDecimal) { _, _ in wallet.clearBridgeDrafts() }
                    if bridgeMode == .deposit {
                        Text("Your claim secret is derived deterministically and persisted before signing — it can always be recovered from your Cloak backup.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    } else {
                        TextField("Ethereum Recipient", text: $withdrawRecipientL1, prompt: Text("0x… (40 hex Ethereum address)"))
                            .monospaced()
                            .onChange(of: withdrawRecipientL1) { _, _ in wallet.clearBridgeDrafts() }
                        Toggle("Private exit via permissionless relayer (Recommended)", isOn: $withdrawPermissionlessRelayer)
                            .onChange(of: withdrawPermissionlessRelayer) { _, _ in wallet.clearBridgeDrafts() }
                        if !withdrawPermissionlessRelayer {
                            TextField("Pinned L1 Caller", text: $withdrawPinnedCallerL1, prompt: Text("0x… (40 hex L1 caller)"))
                                .monospaced()
                                .onChange(of: withdrawPinnedCallerL1) { _, _ in wallet.clearBridgeDrafts() }
                        }
                    }
                }

                if bridgeMode == .deposit, let dep = wallet.preparedBridgeDeposit {
                    Section("Prepared Deposit (Durable)") {
                        LabeledContent("Deposit Nonce") { Text(verbatim: "#\(dep.depositNonce)").monospacedDigit() }
                        LabeledContent("Exact Approve") {
                            Text(verbatim: wallet.formatAmount(atomic: dep.exactErc20ApproveAmountAtomic, tokenAddress: dep.tokenAddress, isL1: true))
                                .monospacedDigit()
                        }
                        LabeledContent("Pinned Portal") { ShieldedWalletAddress(address: dep.portalAddress, sensitive: false) }
                        LabeledContent("Secret Hash") { ShieldedWalletAddress(address: dep.secretHashHex, sensitive: false) }
                    }
                } else if bridgeMode == .withdraw, let wd = wallet.preparedWithdrawal {
                    Section("Withdrawal Disclosure") {
                        Text(verbatim: wd.disclosure)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
            .formStyle(.grouped)
            .frame(maxHeight: 430)
            .textSelection(.enabled)
        } footer: {
            Button("Close") { activeSheet = nil }.keyboardShortcut(.cancelAction).disabled(wallet.busy)
            Spacer()
            Button(wallet.busy ? "Preparing…" : (bridgeMode == .deposit ? "Prepare Deposit" : "Prepare Withdrawal")) {
                guard let tok = activeBridgeToken, let atomic = bridgeAtomicAmount else { return }
                Task {
                    if bridgeMode == .deposit {
                        await wallet.prepareBridgeDeposit(token: tok, amountAtomic: atomic)
                    } else {
                        await wallet.prepareWithdrawal(
                            l1Recipient: withdrawRecipientL1,
                            amountAtomic: atomic,
                            callerOnL1: withdrawPermissionlessRelayer ? nil : withdrawPinnedCallerL1
                        )
                    }
                }
            }
            .buttonStyle(.cloakProminent)
            .disabled(wallet.busy || !canSubmitBridge)
        }
        .modalEditingGuard(wallet.busy)
    }

    private func claimBridgeSheet(_ claim: AztecBalancesSnapshot.PendingBridgeClaim) -> some View {
        let isFinalizing = claim.status == "claiming"
        let canProceed = claimL1Finalized && claimL2TreeIncluded && (!isFinalizing || claimL2Finalized)
        return ActionSheetChrome(
            title: isFinalizing ? "Finalize Private Bridge Claim" : "Claim Private Bridge Notes",
            subtitle: isFinalizing
                ? "Confirm L2 finality to mark this bridge deposit claimed."
                : "Re-derives your claim secret locally and verifies L1→L2 inclusion.",
            symbol: "tray.and.arrow.down.fill", width: 500,
            onDismissRequest: { if !wallet.busy { activeSheet = nil } }
        ) {
            Form {
                if let err = wallet.lastError {
                    Section { ShieldedWalletProblemText(message: err) }
                }
                Section("Deposit Summary") {
                    LabeledContent("Amount") {
                        Text(verbatim: wallet.formatAmount(atomic: claim.amountAtomic, tokenAddress: claim.tokenAddress, isL1: true))
                            .monospacedDigit()
                    }
                    LabeledContent("Deposit Nonce") { Text(verbatim: "#\(claim.depositNonce)").monospacedDigit() }
                    LabeledContent("Status") { Text(verbatim: claim.status.capitalized).foregroundStyle(.secondary) }
                    LabeledContent("Secret Hash") { ShieldedWalletAddress(address: claim.secretHashHex, sensitive: false) }
                    Toggle("Ethereum L1 deposit transaction is finalized", isOn: $claimL1Finalized)
                    Toggle("Aztec L1→L2 message tree inclusion confirmed", isOn: $claimL2TreeIncluded)
                    if isFinalizing {
                        Toggle("Aztec L2 private claim transaction is finalized", isOn: $claimL2Finalized)
                    }
                }
            }
            .formStyle(.grouped)
            .frame(maxHeight: 350)
            .textSelection(.enabled)
        } footer: {
            Button("Cancel") { activeSheet = nil }.keyboardShortcut(.cancelAction).disabled(wallet.busy)
            Spacer()
            Button(wallet.busy ? "Claiming…" : (isFinalizing ? "Mark Claim Finalized" : "Start Private Claim")) {
                Task {
                    await wallet.claimBridgeDeposit(
                        claimId: claim.claimId,
                        l1Finalized: claimL1Finalized,
                        l2MessageTreeIncluded: claimL2TreeIncluded,
                        finalizeL2: isFinalizing && claimL2Finalized
                    )
                    if wallet.lastError == nil { activeSheet = nil }
                }
            }
            .buttonStyle(.cloakProminent)
            .disabled(wallet.busy || !canProceed)
        }
        .modalEditingGuard(wallet.busy)
    }

    private var exportBackupSheet: some View {
        ActionSheetChrome(
            title: "Export Encrypted Backup (.cloakaztec)",
            subtitle: "Encrypted with PBKDF2-HMAC-SHA512 (600,000 rounds) and ChaCha20-Poly1305.",
            symbol: "key.fill", width: 520,
            onDismissRequest: { if !wallet.busy { activeSheet = nil } }
        ) {
            Form {
                if let err = wallet.lastError {
                    Section { ShieldedWalletProblemText(message: err) }
                }
                if let backup = wallet.exportedBackup {
                    Section("Encrypted Recovery Envelope") {
                        InlineNoticeBanner(
                            "Store this envelope and passphrase offline. Restoring locks spending until an L1 bridge scan finishes.",
                            title: "Keep Offline", tone: .attention, symbol: "lock.shield"
                        )
                        Text(verbatim: backup.envelopeBase64)
                            .font(.caption2.monospaced()).lineLimit(4).truncationMode(.middle).privacySensitive()
                        HStack {
                            ShieldedCopyButton(text: backup.envelopeBase64, sensitive: true, label: "Copy Envelope")
                            Spacer()
                            Text(verbatim: "\(backup.format) v\(backup.version)").font(.caption2).foregroundStyle(.secondary)
                        }
                    }
                } else {
                    Section("Backup Passphrase") {
                        SecureField("Passphrase (12+ characters)", text: $backupPassphrase).disabled(wallet.busy)
                        SecureField("Confirm Passphrase", text: $backupConfirmPassphrase).disabled(wallet.busy)
                        if !backupConfirmPassphrase.isEmpty && backupPassphrase != backupConfirmPassphrase {
                            Text("Passphrases do not match.").font(.caption).foregroundStyle(.red)
                        }
                    }
                }
            }
            .formStyle(.grouped)
            .frame(maxHeight: 340)
            .textSelection(.enabled)
        } footer: {
            Button(wallet.exportedBackup == nil ? "Cancel" : "Done") { activeSheet = nil }
                .keyboardShortcut(.cancelAction).disabled(wallet.busy)
            Spacer()
            if wallet.exportedBackup == nil {
                Button(wallet.busy ? "Encrypting…" : "Export Backup") {
                    let secretPass = backupPassphrase
                    backupPassphrase = ""
                    backupConfirmPassphrase = ""
                    Task { await wallet.exportEncryptedBackup(passphrase: secretPass) }
                }
                .buttonStyle(.cloakProminent)
                .disabled(wallet.busy || !canExportBackup)
            }
        }
        .modalEditingGuard(wallet.busy)
    }

    private var restoreBackupSheet: some View {
        ActionSheetChrome(
            title: "Restore Aztec Backup (.cloakaztec)",
            subtitle: "Restored accounts stay in reconciling state until L1 bridge gap-limit scan completes.",
            symbol: "arrow.counterclockwise.circle", width: 520,
            onDismissRequest: { if !wallet.busy { activeSheet = nil } }
        ) {
            Form {
                if let err = wallet.lastError {
                    Section { ShieldedWalletProblemText(message: err) }
                }
                Section("Encrypted Backup (\(wallet.network.title))") {
                    TextField(
                        "Base64 Envelope", text: $restoreEnvelopeInput,
                        prompt: Text("Paste base64 .cloakaztec envelope"), axis: .vertical
                    )
                    .lineLimit(3...5).monospaced().disabled(wallet.busy)
                    SecureField("Backup Passphrase (12+ characters)", text: $restorePassphrase).disabled(wallet.busy)
                }
            }
            .formStyle(.grouped)
            .frame(maxHeight: 340)
            .textSelection(.enabled)
        } footer: {
            Button("Cancel") { activeSheet = nil }.keyboardShortcut(.cancelAction).disabled(wallet.busy)
            Spacer()
            Button(wallet.busy ? "Restoring…" : "Restore Account") {
                let env = restoreEnvelopeInput
                let pass = restorePassphrase
                restorePassphrase = ""
                Task {
                    await wallet.restoreEncryptedBackup(envelopeBase64: env, passphrase: pass)
                    if wallet.account != nil && wallet.lastError == nil { activeSheet = nil }
                }
            }
            .buttonStyle(.cloakProminent)
            .disabled(wallet.busy || !canRestoreBackup)
        }
        .modalEditingGuard(wallet.busy)
    }

    @ViewBuilder
    private func tokenAmountFields(
        tag: Binding<String>,
        custom: Binding<String>,
        amount: Binding<String>,
        decimals: Int,
        onTokenChange: @escaping (String) -> Void,
        onFieldChange: @escaping () -> Void
    ) -> some View {
        Picker("Token", selection: tag) {
            ForEach(wallet.availableTokens) { tok in
                Text("\(tok.symbol) — \(tok.name)").tag(tok.l2TokenAddress)
            }
            Text("Custom token contract…").tag(Self.customTokenTag)
        }
        .disabled(wallet.busy)
        .onChange(of: tag.wrappedValue) { _, next in onTokenChange(next) }
        if tag.wrappedValue == Self.customTokenTag {
            TextField("Token Contract", text: custom, prompt: Text("0x… (64 hex)"))
                .monospaced()
                .onChange(of: custom.wrappedValue) { _, _ in onFieldChange() }
        }
        TextField(decimals == 0 ? "Amount (Units)" : "Amount", text: amount, prompt: Text("e.g. 40.00"))
            .monospacedDigit()
            .onChange(of: amount.wrappedValue) { _, _ in onFieldChange() }
    }

    private func humanActionTitle(_ raw: String) -> String {
        switch raw {
        case "private_transfer": "Private Send"
        case "bridge_claim": "Bridge Claim"
        case "bridge_withdraw": "Withdraw to Ethereum"
        default: raw.replacingOccurrences(of: "_", with: " ").capitalized
        }
    }

    private func humanTxStatus(_ raw: String) -> String {
        switch raw {
        case "finalized": "Confirmed"
        case "submitted": "Confirming"
        case "persisted": "Pending"
        case "outcome_unknown": "Needs reconcile"
        default: raw.capitalized
        }
    }

    private func humanFeeRail(_ raw: String) -> String {
        switch raw {
        case "private_fpc": "Private fee (FPC)"
        case "sponsored_fpc": "Sponsored (Testnet free gas)"
        case "native_fee_juice": "Native Fee Juice (Public L2)"
        default: raw
        }
    }

    private func syncDefaultTokenTags() {
        let firstAddr = defaultToken?.l2TokenAddress ?? Self.customTokenTag
        if receiveTokenTag.isEmpty || (receiveTokenTag != Self.customTokenTag && !wallet.availableTokens.contains { $0.l2TokenAddress == receiveTokenTag }) {
            receiveTokenTag = firstAddr
        }
        if sendTokenTag.isEmpty || (sendTokenTag != Self.customTokenTag && !wallet.availableTokens.contains { $0.l2TokenAddress == sendTokenTag }) {
            sendTokenTag = firstAddr
        }
        if bridgeTokenTag.isEmpty || !wallet.availableTokens.contains(where: { $0.l2TokenAddress == bridgeTokenTag }) {
            bridgeTokenTag = firstAddr
        }
        if let tok = defaultToken { sendMaxFeeAtomic = tok.defaultMaxFeeAtomic }
    }

    private func handleSheetDismiss() {
        resetDrafts()
        wallet.clearInspectedRequest()
        wallet.clearBridgeDrafts()
        wallet.clearExportedBackup()
        if !wallet.proving { wallet.clearPendingReview() }
    }

    private func resetDrafts(includeReceive: Bool = false) {
        if includeReceive {
            receiveCustomToken = ""
            receiveAmountDecimal = ""
            receiveMemo = ""
        }
        sendRawInput = ""
        sendCustomToken = ""
        sendAmountDecimal = ""
        sendFeeRail = "private_fpc"
        sendMaxFeeAtomic = defaultToken?.defaultMaxFeeAtomic ?? "100000"
        allowPublicHandshake = false
        allowPublicFeeJuice = false
        showAdvancedFees = false
        bridgeMode = .deposit
        bridgeAmountDecimal = ""
        withdrawRecipientL1 = ""
        withdrawPermissionlessRelayer = true
        withdrawPinnedCallerL1 = ""
        claimL1Finalized = false
        claimL2TreeIncluded = false
        claimL2Finalized = false
        backupPassphrase = ""
        backupConfirmPassphrase = ""
        restoreEnvelopeInput = ""
        restorePassphrase = ""
    }
}
#endif
