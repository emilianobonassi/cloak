#if DEBUG || CLOAK_SHIELDED_WALLET_DEV
import AppKit
import CloakChat
import CloakSupervisor
import SwiftUI

struct AztecWalletView: View {
    private static let releasesURL = URL(string: "https://github.com/regents-ai/cloak/releases")!
    private static let docsURL = URL(string: "https://docs.aztec.network")!
    @Bindable var wallet: AztecWallet = .shared
    @State private var historyLimit = 25
    @State private var confirmExternalURL: URL?
    @State private var receiveTokenAddress = ""
    @State private var receiveAmountAtomic = ""

    private var trimmedReceiveToken: String {
        receiveTokenAddress.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var trimmedReceiveAmount: String {
        receiveAmountAtomic.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var isValidReceiveInput: Bool {
        let tok = trimmedReceiveToken
        let amt = trimmedReceiveAmount
        let validToken = tok.hasPrefix("0x") && tok.count == 66 && tok.dropFirst(2).allSatisfy { $0.isASCII && $0.isHexDigit }
        let validAmount = !amt.isEmpty && amt.allSatisfy { $0.isASCII && $0.isNumber } && amt.contains(where: { $0 != "0" })
        return validToken && validAmount
    }

    var body: some View {
        let pack = Launch.supervisor.manifest.pack(.aztec)
        let packState = Launch.supervisor.runtimePacks.state(for: .aztec)
        let status = wallet.balances?.status ?? wallet.account?.status ?? "locked"
        let needsReconcile = status == "reconciling" || status == "outcome_unknown"
        let busyNote = wallet.torBootstrapping ? "Starting isolated Tor circuit…" : nil
        Form {
            Section {
                HStack(spacing: 8) {
                    ShieldedWalletPill(words: "Aztec \(wallet.network.title)", color: .purple, flexible: true)
                    ShieldedWalletPill(words: status, color: needsReconcile ? .orange : (wallet.account == nil ? .gray : .green), flexible: true)
                    if wallet.torBootstrapping {
                        ShieldedWalletPill(words: "Tor connecting…", color: .blue, flexible: true)
                    }
                    Spacer()
                    Picker("Aztec Network", selection: Binding(get: { wallet.network }, set: { wallet.selectNetwork($0) })) {
                        Text("Testnet Alpha").tag(AztecNetwork.testnet)
                        Text("Local Sandbox").tag(AztecNetwork.sandbox)
                    }
                    .pickerStyle(.menu)
                    .labelsHidden()
                    .fixedSize()
                    .disabled(wallet.busy || wallet.proving)
                    Button("Docs…") { confirmExternalURL = Self.docsURL }.controlSize(.small)
                    if wallet.account != nil { Button("Lock") { wallet.lock() }.controlSize(.small) }
                }
                Text("BN254 Advisory: Aztec UltraHonk uses BN254. Keep shielded balances modest. Mainnet is compile-locked off in Alpha and public L1 Olla is excluded from Private Funds.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if !wallet.online {
                Section {
                    InlineNoticeBanner(
                        wallet.offlineSessionEnforced ? "Strict Offline Session blocks Aztec network requests." : "Local only blocks Aztec network access.",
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
                Section { ShieldedWalletProblemText(message: err) }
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
                    LabeledContent("Fee Credit (Public L2)") {
                        Text(verbatim: "\(wallet.balances?.feeCredit.amountAtomic ?? "0") \(wallet.balances?.feeCredit.asset ?? "FEE_JUICE")")
                            .monospacedDigit()
                            .foregroundStyle(.secondary)
                    }
                    HStack(spacing: 8) {
                        Button(wallet.busy ? "Working…" : (needsReconcile ? "Reconcile" : "Sync")) {
                            Task { await wallet.syncAndReconcile() }
                        }
                        .buttonStyle(.cloakProminent)
                        .disabled(!wallet.online || wallet.busy || wallet.proving)
                    }
                    DisclosureGroup("Create Single-Use Receive URI") {
                        TextField("Token Address", text: $receiveTokenAddress, prompt: Text("0x… (64 hex Aztec token contract)"))
                            .monospaced()
                            .disabled(wallet.busy || wallet.proving || needsReconcile)
                        TextField("Amount (Atomic)", text: $receiveAmountAtomic, prompt: Text("Positive integer atomic units"))
                            .monospacedDigit()
                            .disabled(wallet.busy || wallet.proving || needsReconcile)
                        Button("Generate Receive URI") {
                            Task { await wallet.generatePaymentRequest(tokenAddress: trimmedReceiveToken, amountAtomic: trimmedReceiveAmount) }
                        }
                        .disabled(wallet.busy || wallet.proving || needsReconcile || !isValidReceiveInput)
                    }
                    if let req = wallet.paymentRequest {
                        HStack(spacing: 6) {
                            Text(verbatim: req.paymentRequestUri)
                                .font(.caption2.monospaced())
                                .lineLimit(1)
                                .truncationMode(.middle)
                            ShieldedCopyButton(text: req.paymentRequestUri, sensitive: false, label: "Copy")
                        }
                    }
                } else {
                    Button(wallet.hasWallet ? "Unlock Aztec Account" : "Create Aztec Account") {
                        Task { await wallet.openOrCreateAccount(create: !wallet.hasWallet) }
                    }
                    .buttonStyle(.cloakProminent)
                    .disabled(wallet.busy || wallet.proving || !wallet.hasLocalHelperBinary)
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
                                    Text(verbatim: tx.actionKind).font(.callout.weight(.medium))
                                    ShieldedWalletAddress(address: tx.txHash, sensitive: false)
                                    Spacer()
                                    ShieldedWalletPill(words: tx.status, color: tx.status == "finalized" ? .green : .orange, flexible: true)
                                }
                            }
                        }
                        PagedListFooter(total: txs.count, visible: $historyLimit, step: 25, style: .pushFullWidth)
                    }
                }
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .contentMargins(.top, 8, for: .scrollContent)
        .task { wallet.refreshLocalPresence() }
        .sheet(isPresented: Binding(get: { confirmExternalURL != nil }, set: { if !$0 { confirmExternalURL = nil } })) {
            if let url = confirmExternalURL {
                ExternalBrowserConfirmSheet(url: url, onConfirm: { NSWorkspace.shared.open(url) }, onClose: { confirmExternalURL = nil })
            }
        }
        .sheet(isPresented: Binding(get: { wallet.pendingReview != nil }, set: { if !$0 { wallet.clearPendingReview() } })) {
            if let review = wallet.pendingReview {
                ActionSheetChrome(
                    title: "Who can see this?",
                    subtitle: "Verify privacy exposure before Touch ID approval.",
                    symbol: "eye.slash",
                    width: 500,
                    onDismissRequest: { if !wallet.proving { wallet.clearPendingReview() } }
                ) {
                    VStack(alignment: .leading, spacing: 8) {
                        LabeledContent("Fee Rail") { Text(verbatim: review.feeRail).monospacedDigit() }
                        LabeledContent("Recipient") { Text(verbatim: review.whoCanSeeThis.recipient).fixedSize(horizontal: false, vertical: true) }
                        LabeledContent("Public Network") { Text(verbatim: review.whoCanSeeThis.publicNetwork).fixedSize(horizontal: false, vertical: true) }
                        LabeledContent("Outside Services") { Text(verbatim: review.whoCanSeeThis.outsideServices).fixedSize(horizontal: false, vertical: true) }
                    }
                    .padding(20)
                } footer: {
                    Button("Cancel") { wallet.clearPendingReview() }
                        .keyboardShortcut(.cancelAction)
                        .disabled(wallet.proving)
                    Spacer()
                    Button(wallet.proving ? "Proving…" : "Approve & Send") {
                        Task { await wallet.approveAndSendPending() }
                    }
                    .buttonStyle(.cloakProminent)
                    .disabled(wallet.proving || !wallet.online)
                }
                .modalEditingGuard(wallet.proving)
            }
        }
    }
}
#endif
