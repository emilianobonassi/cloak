import CloakChat
import CloakControl
import SwiftUI

/// Native macOS Token Allowance Inspector & Clear-Signing Revoke Previewer,
/// plus Safe Vault guardrails and native local DeFi module catalog (zero webview, zero mkcert).
struct WalletAllowanceView: View {
    let wallet: ShieldedWallet

    @Environment(\.dismiss) private var dismiss
    @State private var allowances: [WalletAllowanceEntry] = []
    @State private var scanning = false
    @State private var scannedOnce = false
    @State private var buildingRevokeId: String?
    @State private var pendingRevoke: WalletAllowanceRevokeBuildResponse?
    @State private var previewNotice: String?
    @State private var errorMessage: String?

    private var canRunNetworkChecks: Bool {
        wallet.hasOpenedSession && wallet.canRunTorAllowanceRPC
    }

    private var unavailableReason: (title: String, message: String)? {
        if !wallet.hasOpenedSession {
            return (
                "Wallet not opened",
                "Open your Private Funds wallet first to scan active token approvals over Tor."
            )
        }
        if !wallet.online {
            return (
                "Offline mode",
                "Local only pauses network allowance checks. Switch to Anon Cloud or Private Cloud with Tor to scan."
            )
        }
        if wallet.isTransportOffline {
            return (
                "Tor required",
                "Tor is not connected yet. Wait for Tor to finish connecting to scan token allowances."
            )
        }
        if !wallet.canRunTorAllowanceRPC {
            return (
                "Tor required",
                "Allowance scans and pre-sign simulation require Tor routing. Enable Tor routing in Security Profile settings to scan."
            )
        }
        return nil
    }

    var body: some View {
        ActionSheetChrome(
            title: "Token Allowances & Signer",
            subtitle: "Inspect active token approvals over Tor and preview clear-signed revokes.",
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
                .disabled(!canRunNetworkChecks || scanning)
                .fixedSize()
                .help(
                    unavailableReason?.message
                        ?? "Check active ERC-20 spending approvals over Tor."
                )
            }
        } content: {
            Form {
                if let unavailable = unavailableReason {
                    Section {
                        InlineNoticeBanner(
                            unavailable.message,
                            title: unavailable.title,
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
                                    buildingRevokeId == entry.id
                                        ? "Preparing…"
                                        : "Preview Revoke…"
                                ) {
                                    Task { await prepareRevoke(entry) }
                                }
                                .controlSize(.small)
                                .buttonStyle(.cloakProminent)
                                .disabled(!canRunNetworkChecks || buildingRevokeId != nil)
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
                            Text(module.statusLabel)
                                .font(.caption)
                                .foregroundStyle(module.isActive ? .orange : .secondary)
                        }
                        .help(module.summary)
                    }
                }

                if let previewNotice {
                    Section {
                        InlineNoticeBanner(
                            previewNotice,
                            title: "Preview only — not broadcast on-chain",
                            tone: .attention
                        )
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
                isOffline: wallet.isTransportOffline,
                isPreviewOnly: true
            ) { signer, usbDevice in
                let lockPrefix = item.payload.preview.binding.localClearSigningDigestHex.prefix(14)
                switch signer {
                case .eoaTouchID:
                    try await OwnerAuth.authenticateForSigning(
                        reason: "verify local revoke preview (not yet broadcast on-chain)",
                        bypassGrace: true
                    )
                    previewNotice =
                        "Revoke preview verified locally with Touch ID and bound to review lock \(lockPrefix)… — NOT broadcast on-chain yet. Your on-chain allowance is still active."
                case .usbHardware:
                    guard let device = usbDevice, device.versionAllowed else {
                        throw WalletAllowancePreviewError.noAllowedHardwareDevice
                    }
                    guard let publicAddress = wallet.openedPublicAddress else {
                        throw WalletAllowancePreviewError.missingPublicAddress
                    }
                    let hwRequest = HardwareSignTxRequest(
                        vendor: device.vendor,
                        model: device.model,
                        transport: device.transport,
                        firmwareVersion: device.firmwareVersion,
                        appVersion: device.appVersion,
                        accountIndex: 0,
                        deviceAddress: publicAddress,
                        binding: item.payload.preview.binding,
                        tx: item.payload.tx
                    )
                    let hwResponse = try await wallet.hardwareSignTx(hwRequest)
                    previewNotice =
                        "Prepared \(hwResponse.hidPacketsHex.count) USB HID signing packet(s) for \(device.vendor.capitalized) \(device.model) bound to review lock \(lockPrefix)… — NOT signed on physical hardware or broadcast on-chain yet. Your on-chain allowance is still active."
                case .safeSecureEnclave:
                    throw WalletAllowancePreviewError.safeExecutionNotWired
                }
            }
        }
    }

    private enum WalletAllowancePreviewError: LocalizedError {
        case noAllowedHardwareDevice
        case missingPublicAddress
        case safeExecutionNotWired

        var errorDescription: String? {
            switch self {
            case .noAllowedHardwareDevice:
                "Connect an allowed USB Ledger or Trezor device to prepare USB signing packets."
            case .missingPublicAddress:
                "Open a spend-capable wallet with an Ethereum address to prepare USB signing packets."
            case .safeExecutionNotWired:
                "Safe Vault on-chain execution is not wired yet."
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
                simulate: wallet.canRunTorAllowanceRPC
            )
        } catch {
            errorMessage = ShieldedWallet.message(for: error) ?? error.localizedDescription
        }
    }
}
