import CloakChat
import CloakControl
import SwiftUI

/// Native macOS Token Allowance Inspector & 1-Click Revoker routed through Clear-Signing,
/// plus Safe Vault guardrails and native local DeFi module catalog (zero webview, zero mkcert).
struct WalletAllowanceView: View {
    let wallet: ShieldedWallet

    @Environment(\.dismiss) private var dismiss
    @State private var allowances: [WalletAllowanceEntry] = []
    @State private var scanning = false
    @State private var scannedOnce = false
    @State private var buildingRevokeId: String?
    @State private var pendingRevoke: WalletAllowanceRevokeBuildResponse?
    @State private var statusMessage: String?
    @State private var errorMessage: String?

    var body: some View {
        ActionSheetChrome(
            title: "Token Allowances & Signer",
            subtitle: "Review and revoke token spending approvals privately over Tor.",
            symbol: "hand.raised.shield.fill",
            width: 600,
            minWidth: 360,
            height: 560,
            onDismissRequest: { dismiss() }
        ) {
            HStack(spacing: 6) {
                if scanning {
                    ProgressView().controlSize(.mini)
                }
                Button(scanning ? "Scanning…" : "Scan Allowances") {
                    Task { await scan() }
                }
                .controlSize(.small)
                .disabled(!wallet.online || scanning)
                .fixedSize()
                .help(
                    wallet.online
                        ? "Check active ERC-20 spending approvals over Tor."
                        : "Offline mode is active — connect to scan token allowances."
                )
            }
        } content: {
            Form {
                if !wallet.online {
                    Section {
                        InlineNoticeBanner(
                            "Local only pauses network allowance checks. Switch to Anon Cloud or Private Cloud to scan.",
                            title: "Offline mode",
                            tone: .off
                        )
                    }
                }

                Section("Active Token Approvals") {
                    if allowances.isEmpty {
                        Text(
                            scannedOnce
                                ? "No active token spending approvals found for your wallet."
                                : "Click Scan Allowances to check active ERC-20 approvals for CoW, Permit2, Uniswap, and Morpho over Tor."
                        )
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    } else {
                        ForEach(allowances) { entry in
                            AdaptiveSplitRow(alignment: .center, verticalSpacing: 6, minSpacer: 8) {
                                VStack(alignment: .leading, spacing: 2) {
                                    HStack(spacing: 6) {
                                        Text(entry.spenderLabel)
                                            .font(.callout.weight(.medium))
                                            .lineLimit(1)
                                            .truncationMode(.middle)
                                            .help(entry.spender)
                                        if entry.isUnlimited {
                                            ShieldedWalletPill(words: "Unlimited", color: .red)
                                        }
                                    }
                                    Text(entry.allowanceFormatted)
                                        .font(.caption.monospacedDigit())
                                        .foregroundStyle(.secondary)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                            } trailing: {
                                Button(
                                    buildingRevokeId == entry.id ? "Preparing…" : "Revoke Access"
                                ) {
                                    Task { await prepareRevoke(entry) }
                                }
                                .controlSize(.small)
                                .buttonStyle(.cloakProminent)
                                .disabled(!wallet.online || buildingRevokeId != nil)
                                .fixedSize()
                            }
                        }
                    }
                }

                Section("Safe Vault Guardrails") {
                    Text(
                        "Safe v1.4.1 batches use MultiSendCallOnly (zero delegatecall), enforce exact-amount approvals, apply Zodiac Roles daily spending caps for Touch ID, and require a 7-day cancel window for social recovery."
                    )
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)

                    ForEach(WalletDeFiModuleDescriptor.catalog) { module in
                        LabeledContent(module.title) {
                            Text(module.isActive ? "Ready" : "Planned")
                                .font(.caption)
                                .foregroundStyle(module.isActive ? .green : .secondary)
                        }
                        .help(module.summary)
                    }
                }

                if let statusMessage {
                    Section {
                        InlineNoticeBanner(statusMessage, tone: .ready)
                    }
                }

                if let errorMessage {
                    Section {
                        ShieldedWalletProblemText(message: errorMessage)
                    }
                }
            }
            .formStyle(.grouped)
            .scrollContentBackground(.hidden)
        } footer: {
            Spacer()
            Button("Done") { dismiss() }
                .keyboardShortcut(.defaultAction)
                .fixedSize()
        }
        .textSelection(.enabled)
        .sheet(
            item: Binding<RevokeSheetItem?>(
                get: { pendingRevoke.map(RevokeSheetItem.init) },
                set: { pendingRevoke = $0?.payload }
            )
        ) { item in
            WalletClearSignSheet(
                tx: item.payload.tx,
                preview: item.payload.preview,
                isOffline: !wallet.online
            ) { signer in
                try await OwnerAuth.authenticateForSigning(
                    reason: "confirm revoking token spending approval",
                    bypassGrace: true
                )
                let lockPrefix = item.payload.preview.binding.localClearSigningDigestHex.prefix(14)
                statusMessage =
                    "Revoke intent verified (\(signer.title)) and bound to review lock \(lockPrefix)…."
            }
        }
    }

    private struct RevokeSheetItem: Identifiable {
        let payload: WalletAllowanceRevokeBuildResponse
        var id: String { payload.preview.binding.localClearSigningDigestHex }
    }

    private func scan() async {
        scanning = true
        errorMessage = nil
        defer {
            scanning = false
            scannedOnce = true
        }
        do {
            allowances = try await wallet.scanAllowances().allowances
        } catch {
            errorMessage = ShieldedWallet.message(for: error) ?? error.localizedDescription
        }
    }

    private func prepareRevoke(_ entry: WalletAllowanceEntry) async {
        buildingRevokeId = entry.id
        errorMessage = nil
        defer { buildingRevokeId = nil }
        do {
            pendingRevoke = try await wallet.buildAllowanceRevoke(
                token: entry.token,
                spender: entry.spender,
                simulate: wallet.online
            )
        } catch {
            errorMessage = ShieldedWallet.message(for: error) ?? error.localizedDescription
        }
    }
}
