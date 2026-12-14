#if DEBUG || CLOAK_SHIELDED_WALLET_DEV
import AppKit
import CloakChat
import CloakSupervisor
import SwiftUI

private enum AztecWalletSheet: Identifiable {
    case send
    case exportBackup
    case restoreBackup
    case externalURL(URL)

    var id: String {
        switch self {
        case .send: "send"
        case .exportBackup: "exportBackup"
        case .restoreBackup: "restoreBackup"
        case .externalURL(let url): "external:\(url.absoluteString)"
        }
    }
}

struct AztecWalletView: View {
    private static let releasesURL = URL(string: "https://github.com/regents-ai/cloak/releases")!
    private static let docsURL = URL(string: "https://docs.aztec.network")!
    private static let minBackupPassphraseLength = 12

    @Bindable var wallet: AztecWallet = .shared
    @State private var historyLimit = 25
    @State private var activeSheet: AztecWalletSheet?

    @State private var receiveTokenAddress = ""
    @State private var receiveAmountAtomic = ""
    @State private var receiveMemo = ""

    @State private var sendRawInput = ""
    @State private var sendBareTokenAddress = ""
    @State private var sendBareAmountAtomic = ""
    @State private var sendFeeRail = "private_fpc"
    @State private var sendMaxFeeAtomic = "1000"
    @State private var allowPublicHandshake = false
    @State private var allowPublicFeeJuice = false

    @State private var backupPassphrase = ""
    @State private var backupConfirmPassphrase = ""
    @State private var restoreEnvelopeInput = ""
    @State private var restorePassphrase = ""

    private static func isValidAztecBytes32(_ raw: String) -> Bool {
        let s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return s.hasPrefix("0x")
            && s.count == 66
            && s.dropFirst(2).allSatisfy { $0.isASCII && $0.isHexDigit }
    }

    private static func isValidPositiveAtomic(_ raw: String) -> Bool {
        let s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return !s.isEmpty
            && s.allSatisfy { $0.isASCII && $0.isNumber }
            && s.contains(where: { $0 != "0" })
    }

    private static func isValidNonNegativeAtomic(_ raw: String) -> Bool {
        let s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return !s.isEmpty && s.allSatisfy { $0.isASCII && $0.isNumber }
    }

    private var trimmedReceiveToken: String {
        receiveTokenAddress.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var trimmedReceiveAmount: String {
        receiveAmountAtomic.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var isValidReceiveInput: Bool {
        Self.isValidAztecBytes32(trimmedReceiveToken)
            && Self.isValidPositiveAtomic(trimmedReceiveAmount)
            && receiveMemo.utf8.count <= 256
    }

    private var canPrepareSend: Bool {
        guard let inspected = wallet.inspectedRequest,
              inspected.valid,
              inspected.kind != "zkmoney_bearer_claim_link",
              !(inspected.expired ?? false),
              !(inspected.networkMismatch ?? false) else {
            return false
        }
        guard Self.isValidNonNegativeAtomic(sendMaxFeeAtomic) else { return false }
        if inspected.requiresPublicHandshake && !allowPublicHandshake { return false }
        if sendFeeRail == "native_fee_juice" && !allowPublicFeeJuice { return false }
        if inspected.kind == "aztec_bare_address" {
            return Self.isValidAztecBytes32(sendBareTokenAddress)
                && Self.isValidPositiveAtomic(sendBareAmountAtomic)
        }
        return true
    }

    private var canExportBackup: Bool {
        backupPassphrase.count >= Self.minBackupPassphraseLength
            && backupPassphrase == backupConfirmPassphrase
    }

    private var canRestoreBackup: Bool {
        !restoreEnvelopeInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && restorePassphrase.count >= Self.minBackupPassphraseLength
    }

    var body: some View {
        let pack = Launch.supervisor.manifest.pack(.aztec)
        let packState = Launch.supervisor.runtimePacks.state(for: .aztec)
        let status = wallet.balances?.status ?? wallet.account?.status ?? "locked"
        let needsReconcile = wallet.needsReconcile
        let busyNote = wallet.torBootstrapping ? "Starting isolated Tor circuit…" : nil

        Form {
            Section {
                HStack(spacing: 8) {
                    ShieldedWalletPill(words: "Aztec \(wallet.network.title)", color: .purple, flexible: true)
                    ShieldedWalletPill(
                        words: status,
                        color: needsReconcile ? .orange : (wallet.account == nil ? .gray : .green),
                        flexible: true
                    )
                    if wallet.torBootstrapping {
                        ShieldedWalletPill(words: "Tor connecting…", color: .blue, flexible: true)
                    }
                    Spacer()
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
                    Button("Docs…") { activeSheet = .externalURL(Self.docsURL) }
                        .controlSize(.small)
                    if wallet.account != nil {
                        Button("Lock") { wallet.lock() }
                            .controlSize(.small)
                    }
                }
                Text("BN254 Advisory: Aztec UltraHonk uses BN254. Keep shielded balances modest. Mainnet is compile-locked off in Alpha and public L1 Olla is excluded from Private Funds.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if !wallet.online {
                Section {
                    InlineNoticeBanner(
                        wallet.offlineSessionEnforced
                            ? "Strict Offline Session blocks Aztec network requests."
                            : "Local only blocks Aztec network access.",
                        title: "Offline",
                        tone: .off,
                        symbol: "lock.fill"
                    )
                }
            }

            if !wallet.hasLocalHelperBinary || packState.isBusy {
                Section("Aztec Runtime Pack (anon_funds_aztec)") {
                    RuntimePackInstallCard(
                        title: "Aztec runtime pack",
                        pack: pack,
                        state: packState,
                        fallbackURL: Self.releasesURL,
                        summary: "Install the SHA-256-verified Aztec helper, Barretenberg prover, and BN254 CRS pack.",
                        offlineNotice: "Switch out of Local only / Strict Offline Session to download over Tor.",
                        online: wallet.online,
                        busyNote: busyNote,
                        routeLabel: "over Tor",
                        errorDetail: wallet.lastError,
                        onStart: { Task { await wallet.installRuntimePack() } },
                        onCancel: { Launch.supervisor.runtimePacks.cancel(.aztec) }
                    )
                }
            }

            if let err = wallet.lastError {
                Section {
                    ShieldedWalletProblemText(message: err)
                }
            }

            Section("Account & Balances") {
                if needsReconcile {
                    InlineNoticeBanner(
                        "Spending is locked until L1 MessageSent gap-limit scan and pending transaction reconciliation complete.",
                        title: "Reconciliation Required",
                        tone: .attention,
                        symbol: "exclamationmark.triangle.fill"
                    )
                }
                if let acct = wallet.account {
                    LabeledContent("Account") {
                        ShieldedWalletAddress(address: acct.accountAddress, copyLabel: "Copy Aztec address")
                    }
                    LabeledContent("Synced Block") {
                        Text(verbatim: "\(wallet.balances?.syncedBlock ?? 0)")
                            .monospacedDigit()
                            .foregroundStyle(.secondary)
                    }
                    LabeledContent("Fee Credit (Public L2)") {
                        Text(
                            verbatim: "\(wallet.balances?.feeCredit.amountAtomic ?? "0") \(wallet.balances?.feeCredit.asset ?? "FEE_JUICE")"
                        )
                        .monospacedDigit()
                        .foregroundStyle(.secondary)
                    }
                    let privateBalances = wallet.balances?.spendablePrivate ?? []
                    if privateBalances.isEmpty {
                        LabeledContent("Spendable Private") {
                            Text("No shielded notes synced yet.")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    } else {
                        ForEach(privateBalances) { bal in
                            LabeledContent(bal.symbol ?? "Shielded Token") {
                                HStack(spacing: 8) {
                                    Text(verbatim: bal.amountAtomic)
                                        .monospacedDigit()
                                    ShieldedWalletAddress(address: bal.tokenAddress, sensitive: false)
                                }
                            }
                        }
                    }
                    let pendingClaims = wallet.balances?.pendingBridgeClaims ?? []
                    if !pendingClaims.isEmpty {
                        LabeledContent("Pending Bridge Claims") {
                            Text(verbatim: "\(pendingClaims.count) awaiting L1/L2 finality")
                                .font(.caption)
                                .monospacedDigit()
                                .foregroundStyle(.orange)
                        }
                    }
                    HStack(spacing: 8) {
                        Button(wallet.busy ? "Working…" : (needsReconcile ? "Reconcile" : "Sync")) {
                            Task { await wallet.syncAndReconcile() }
                        }
                        .buttonStyle(.cloakProminent)
                        .disabled(!wallet.online || wallet.busy || wallet.proving)

                        Button("Send…") {
                            resetSendDrafts()
                            wallet.clearInspectedRequest()
                            wallet.lastError = nil
                            activeSheet = .send
                        }
                        .disabled(!wallet.online || wallet.busy || wallet.proving || needsReconcile)

                        Button("Backup…") {
                            resetBackupDrafts()
                            wallet.clearExportedBackup()
                            wallet.lastError = nil
                            activeSheet = .exportBackup
                        }
                        .disabled(wallet.busy || wallet.proving)
                    }

                    DisclosureGroup("Create Single-Use Receive URI") {
                        TextField(
                            "Token Address",
                            text: $receiveTokenAddress,
                            prompt: Text("0x… (64 hex Aztec token contract)")
                        )
                        .monospaced()
                        .disabled(wallet.busy || wallet.proving || needsReconcile)
                        TextField(
                            "Amount (Atomic)",
                            text: $receiveAmountAtomic,
                            prompt: Text("Positive integer atomic units")
                        )
                        .monospacedDigit()
                        .disabled(wallet.busy || wallet.proving || needsReconcile)
                        TextField(
                            "Memo (Optional)",
                            text: $receiveMemo,
                            prompt: Text("Plain text, max 256 bytes")
                        )
                        .disabled(wallet.busy || wallet.proving || needsReconcile)
                        if receiveMemo.utf8.count > 256 {
                            Text("Memo exceeds 256-byte limit.")
                                .font(.caption)
                                .foregroundStyle(.red)
                        }
                        Button("Generate Receive URI") {
                            Task {
                                await wallet.generatePaymentRequest(
                                    tokenAddress: trimmedReceiveToken,
                                    amountAtomic: trimmedReceiveAmount,
                                    memo: receiveMemo
                                )
                            }
                        }
                        .disabled(wallet.busy || wallet.proving || needsReconcile || !isValidReceiveInput)
                    }

                    if let req = wallet.paymentRequest {
                        HStack(spacing: 6) {
                            Text(verbatim: req.paymentRequestUri)
                                .font(.caption2.monospaced())
                                .lineLimit(1)
                                .truncationMode(.middle)
                                .privacySensitive()
                            ShieldedCopyButton(text: req.paymentRequestUri, sensitive: true, label: "Copy")
                        }
                    }
                } else {
                    HStack(spacing: 8) {
                        Button(wallet.hasWallet ? "Unlock Aztec Account" : "Create Aztec Account") {
                            Task { await wallet.openOrCreateAccount(create: !wallet.hasWallet) }
                        }
                        .buttonStyle(.cloakProminent)
                        .disabled(wallet.busy || wallet.proving || !wallet.hasLocalHelperBinary)

                        if !wallet.hasWallet {
                            Button("Restore Backup…") {
                                resetRestoreDrafts()
                                wallet.lastError = nil
                                activeSheet = .restoreBackup
                            }
                            .disabled(wallet.busy || wallet.proving || !wallet.hasLocalHelperBinary)
                        }
                    }
                }
            }

            if let txs = wallet.balances?.recentTransactions {
                Section("Recent Activity") {
                    if txs.isEmpty {
                        Text("No Aztec transactions yet.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    } else {
                        LazyVStack(alignment: .leading, spacing: 6) {
                            ForEach(Array(txs.prefix(historyLimit))) { tx in
                                HStack(spacing: 8) {
                                    Text(verbatim: tx.actionKind)
                                        .font(.callout.weight(.medium))
                                    ShieldedWalletAddress(address: tx.txHash, sensitive: false)
                                    Spacer()
                                    ShieldedWalletPill(
                                        words: tx.status,
                                        color: tx.status == "finalized" ? .green : .orange,
                                        flexible: true
                                    )
                                }
                            }
                        }
                        PagedListFooter(
                            total: txs.count,
                            visible: $historyLimit,
                            step: 25,
                            style: .pushFullWidth
                        )
                    }
                }
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .contentMargins(.top, 8, for: .scrollContent)
        .task { wallet.refreshLocalPresence() }
        .onChange(of: wallet.network) { _, _ in
            resetAllDrafts()
            activeSheet = nil
        }
        .onChange(of: wallet.account == nil) { _, isLocked in
            if isLocked {
                resetAllDrafts()
                if case .send = activeSheet { activeSheet = nil }
                if case .exportBackup = activeSheet { activeSheet = nil }
            }
        }
        .onChange(of: wallet.pendingReview != nil) { _, hasReview in
            if hasReview && activeSheet == nil {
                activeSheet = .send
            }
        }
        .sheet(item: $activeSheet, onDismiss: handleSheetDismiss) { sheet in
            switch sheet {
            case .externalURL(let url):
                ExternalBrowserConfirmSheet(
                    url: url,
                    onConfirm: { NSWorkspace.shared.open(url) },
                    onClose: { activeSheet = nil }
                )
            case .send:
                sendOrReviewSheet
            case .exportBackup:
                exportBackupSheet
            case .restoreBackup:
                restoreBackupSheet
            }
        }
    }

    @ViewBuilder
    private var sendOrReviewSheet: some View {
        if let review = wallet.pendingReview {
            ActionSheetChrome(
                title: "Who can see this?",
                subtitle: "Verify privacy exposure before Touch ID approval.",
                symbol: "eye.slash",
                width: 520,
                onDismissRequest: {
                    if !wallet.proving {
                        wallet.clearPendingReview()
                        activeSheet = nil
                    }
                }
            ) {
                Form {
                    if let err = wallet.lastError {
                        Section {
                            ShieldedWalletProblemText(message: err)
                        }
                    }
                    if review.isSelfPayment == true {
                        Section {
                            InlineNoticeBanner(
                                "This transfer sends notes back to your own Aztec address.",
                                title: "Self-Payment",
                                tone: .attention,
                                symbol: "arrow.triangle.2.circlepath"
                            )
                        }
                    }
                    Section("Privacy Exposure") {
                        LabeledContent("Fee Rail") {
                            Text(verbatim: review.feeRail).monospacedDigit()
                        }
                        if let maxFee = review.maxFeeAtomic {
                            LabeledContent("Max Fee (Atomic)") {
                                Text(verbatim: maxFee).monospacedDigit()
                            }
                        }
                        LabeledContent("Recipient") {
                            Text(verbatim: review.whoCanSeeThis.recipient)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        LabeledContent("Public Network") {
                            Text(verbatim: review.whoCanSeeThis.publicNetwork)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        LabeledContent("Outside Services") {
                            Text(verbatim: review.whoCanSeeThis.outsideServices)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
                .formStyle(.grouped)
                .frame(maxHeight: 380)
            } footer: {
                Button("Back") {
                    wallet.clearPendingReview()
                }
                .disabled(wallet.proving)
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
                        if wallet.pendingReview == nil {
                            activeSheet = nil
                        }
                    }
                }
                .buttonStyle(.cloakProminent)
                .disabled(wallet.proving || !wallet.online)
            }
            .modalEditingGuard(wallet.proving)
        } else {
            ActionSheetChrome(
                title: "Send Private Transfer",
                subtitle: "Inspect a cloak-aztec-pay:v1: URI or Aztec address before preparing a proof.",
                symbol: "paperplane",
                width: 540,
                onDismissRequest: {
                    if !wallet.busy { activeSheet = nil }
                }
            ) {
                Form {
                    if let err = wallet.lastError {
                        Section {
                            ShieldedWalletProblemText(message: err)
                        }
                    }
                    Section("Payment Request or Recipient") {
                        TextField(
                            "Request URI or Address",
                            text: $sendRawInput,
                            prompt: Text("cloak-aztec-pay:v1:… or 0x… (64 hex)"),
                            axis: .vertical
                        )
                        .lineLimit(2...4)
                        .monospaced()
                        .disabled(wallet.busy)
                        .onChange(of: sendRawInput) { _, _ in
                            wallet.clearInspectedRequest()
                            allowPublicHandshake = false
                        }
                        HStack {
                            Button(wallet.busy ? "Inspecting…" : "Inspect Request") {
                                Task { await wallet.inspectPaymentRequest(sendRawInput) }
                            }
                            .disabled(wallet.busy || sendRawInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                            Spacer()
                        }
                    }
                    if let inspected = wallet.inspectedRequest {
                        Section("Inspection Result") {
                            if let warning = inspected.warning, !warning.isEmpty {
                                InlineNoticeBanner(
                                    warning,
                                    title: inspected.kind == "zkmoney_bearer_claim_link"
                                        ? "Bearer Claim Link"
                                        : "Privacy & Safety Check",
                                    tone: .attention,
                                    symbol: "exclamationmark.triangle.fill"
                                )
                            }
                            if inspected.isSelfPayment == true {
                                InlineNoticeBanner(
                                    "Recipient matches your active Aztec account.",
                                    title: "Self-Payment",
                                    tone: .attention,
                                    symbol: "arrow.triangle.2.circlepath"
                                )
                            }
                            if let recipient = inspected.recipient {
                                LabeledContent("Recipient") {
                                    ShieldedWalletAddress(address: recipient, copyLabel: "Copy recipient")
                                }
                            }
                            if inspected.kind == "aztec_payment_request" {
                                if let tok = inspected.tokenAddress {
                                    LabeledContent("Token") {
                                        ShieldedWalletAddress(address: tok, sensitive: false)
                                    }
                                }
                                if let amt = inspected.amountAtomic {
                                    LabeledContent("Amount (Atomic)") {
                                        Text(verbatim: amt).monospacedDigit()
                                    }
                                }
                                if let memo = inspected.memoSanitizedPlainText, !memo.isEmpty {
                                    LabeledContent("Memo (Untrusted)") {
                                        Text(verbatim: memo)
                                            .fixedSize(horizontal: false, vertical: true)
                                    }
                                }
                            } else if inspected.kind == "aztec_bare_address" {
                                TextField(
                                    "Token Address",
                                    text: $sendBareTokenAddress,
                                    prompt: Text("0x… (64 hex Aztec token contract)")
                                )
                                .monospaced()
                                .disabled(wallet.busy)
                                TextField(
                                    "Amount (Atomic)",
                                    text: $sendBareAmountAtomic,
                                    prompt: Text("Positive integer atomic units")
                                )
                                .monospacedDigit()
                                .disabled(wallet.busy)
                            }
                            if inspected.kind != "zkmoney_bearer_claim_link" {
                                Picker("Fee Rail", selection: $sendFeeRail) {
                                    Text("Private FPC (Recommended)").tag("private_fpc")
                                    Text("Sponsored FPC (Dev/Testnet)").tag("sponsored_fpc")
                                    Text("Native Fee Juice (Public L2)").tag("native_fee_juice")
                                }
                                .disabled(wallet.busy)
                                .onChange(of: sendFeeRail) { _, next in
                                    if next != "native_fee_juice" { allowPublicFeeJuice = false }
                                }
                                TextField(
                                    "Max Fee (Atomic)",
                                    text: $sendMaxFeeAtomic,
                                    prompt: Text("1000")
                                )
                                .monospacedDigit()
                                .disabled(wallet.busy)
                                if inspected.requiresPublicHandshake {
                                    Toggle(
                                        "Allow public first-contact handshake tagged to recipient",
                                        isOn: $allowPublicHandshake
                                    )
                                    .disabled(wallet.busy)
                                }
                                if sendFeeRail == "native_fee_juice" {
                                    Toggle(
                                        "Allow Native Fee Juice (publicly identifies my Aztec address)",
                                        isOn: $allowPublicFeeJuice
                                    )
                                    .disabled(wallet.busy)
                                }
                            }
                        }
                    }
                }
                .formStyle(.grouped)
                .frame(maxHeight: 420)
            } footer: {
                Button("Cancel") { activeSheet = nil }
                    .keyboardShortcut(.cancelAction)
                    .disabled(wallet.busy)
                Spacer()
                Button(wallet.busy ? "Preparing…" : "Review Transfer…") {
                    let inspected = wallet.inspectedRequest
                    let isURI = inspected?.kind == "aztec_payment_request"
                    Task {
                        await wallet.preparePrivateTransfer(
                            paymentRequestUri: isURI ? sendRawInput : nil,
                            recipient: isURI ? nil : inspected?.recipient,
                            tokenAddress: isURI ? nil : sendBareTokenAddress,
                            amountAtomic: isURI ? nil : sendBareAmountAtomic,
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

    private var exportBackupSheet: some View {
        ActionSheetChrome(
            title: "Export Encrypted Backup (.cloakaztec)",
            subtitle: "Encrypted with PBKDF2-HMAC-SHA512 (600,000 rounds) and ChaCha20-Poly1305.",
            symbol: "key.fill",
            width: 520,
            onDismissRequest: {
                if !wallet.busy { activeSheet = nil }
            }
        ) {
            Form {
                if let err = wallet.lastError {
                    Section {
                        ShieldedWalletProblemText(message: err)
                    }
                }
                if let backup = wallet.exportedBackup {
                    Section("Encrypted Recovery Envelope") {
                        InlineNoticeBanner(
                            "Store this envelope and passphrase offline. Restoring always locks spending until an L1 MessageSent gap-limit scan completes.",
                            title: "Keep Offline",
                            tone: .attention,
                            symbol: "lock.shield"
                        )
                        Text(verbatim: backup.envelopeBase64)
                            .font(.caption2.monospaced())
                            .lineLimit(4)
                            .truncationMode(.middle)
                            .privacySensitive()
                        HStack {
                            ShieldedCopyButton(
                                text: backup.envelopeBase64,
                                sensitive: true,
                                label: "Copy Envelope"
                            )
                            Spacer()
                            Text(verbatim: "\(backup.format) v\(backup.version)")
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                        }
                    }
                } else {
                    Section("Backup Passphrase") {
                        SecureField("Passphrase (12+ characters)", text: $backupPassphrase)
                            .disabled(wallet.busy)
                        SecureField("Confirm Passphrase", text: $backupConfirmPassphrase)
                            .disabled(wallet.busy)
                        if !backupConfirmPassphrase.isEmpty && backupPassphrase != backupConfirmPassphrase {
                            Text("Passphrases do not match.")
                                .font(.caption)
                                .foregroundStyle(.red)
                        }
                    }
                }
            }
            .formStyle(.grouped)
            .frame(maxHeight: 340)
        } footer: {
            Button(wallet.exportedBackup == nil ? "Cancel" : "Done") {
                activeSheet = nil
            }
            .keyboardShortcut(.cancelAction)
            .disabled(wallet.busy)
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
            subtitle: "Restored accounts stay spend-locked in reconciling state until L1 MessageSent gap-limit scan finishes.",
            symbol: "arrow.counterclockwise.circle",
            width: 520,
            onDismissRequest: {
                if !wallet.busy { activeSheet = nil }
            }
        ) {
            Form {
                if let err = wallet.lastError {
                    Section {
                        ShieldedWalletProblemText(message: err)
                    }
                }
                Section("Encrypted Backup Envelope (\(wallet.network.title))") {
                    TextField(
                        "Base64 Envelope",
                        text: $restoreEnvelopeInput,
                        prompt: Text("Paste base64 .cloakaztec envelope"),
                        axis: .vertical
                    )
                    .lineLimit(3...5)
                    .monospaced()
                    .disabled(wallet.busy)
                    SecureField("Backup Passphrase (12+ characters)", text: $restorePassphrase)
                        .disabled(wallet.busy)
                }
            }
            .formStyle(.grouped)
            .frame(maxHeight: 340)
        } footer: {
            Button("Cancel") { activeSheet = nil }
                .keyboardShortcut(.cancelAction)
                .disabled(wallet.busy)
            Spacer()
            Button(wallet.busy ? "Restoring…" : "Restore Account") {
                let env = restoreEnvelopeInput
                let pass = restorePassphrase
                restorePassphrase = ""
                Task {
                    await wallet.restoreEncryptedBackup(envelopeBase64: env, passphrase: pass)
                    if wallet.account != nil && wallet.lastError == nil {
                        activeSheet = nil
                    }
                }
            }
            .buttonStyle(.cloakProminent)
            .disabled(wallet.busy || !canRestoreBackup)
        }
        .modalEditingGuard(wallet.busy)
    }

    private func handleSheetDismiss() {
        resetSendDrafts()
        resetBackupDrafts()
        resetRestoreDrafts()
        wallet.clearInspectedRequest()
        wallet.clearExportedBackup()
        if !wallet.proving {
            wallet.clearPendingReview()
        }
    }

    private func resetSendDrafts() {
        sendRawInput = ""
        sendBareTokenAddress = ""
        sendBareAmountAtomic = ""
        sendFeeRail = "private_fpc"
        sendMaxFeeAtomic = "1000"
        allowPublicHandshake = false
        allowPublicFeeJuice = false
    }

    private func resetBackupDrafts() {
        backupPassphrase = ""
        backupConfirmPassphrase = ""
    }

    private func resetRestoreDrafts() {
        restoreEnvelopeInput = ""
        restorePassphrase = ""
    }

    private func resetAllDrafts() {
        receiveTokenAddress = ""
        receiveAmountAtomic = ""
        receiveMemo = ""
        resetSendDrafts()
        resetBackupDrafts()
        resetRestoreDrafts()
    }
}
#endif
