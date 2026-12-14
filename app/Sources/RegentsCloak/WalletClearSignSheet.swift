import CloakChat
import SwiftUI

/// Human-first Clear-Signing review sheet with Ambire post-review mutation guard,
/// danger escalation, pre-sign simulation summary, and Touch ID / Safe / USB Hardware signer options.
struct WalletClearSignSheet: View {
    let tx: ClearSignUnsignedTx
    let preview: ClearSignPreviewResponse
    let isOffline: Bool
    var isPreviewOnly: Bool = false
    var onConfirm: (WalletSignerMethod, HardwareDeviceInfo?) async throws -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var signer: WalletSignerMethod = .eoaTouchID
    @State private var riskAcknowledged = false
    @State private var showDetails = false
    @State private var usbDevices: [HardwareDeviceInfo] = []
    @State private var working = false
    @State private var errorMessage: String?

    private var isMutated: Bool {
        WalletClearSignGuard.isMutated(tx: tx, against: preview.binding)
    }

    private var allowedUSBDevice: HardwareDeviceInfo? {
        usbDevices.first(where: { $0.versionAllowed })
    }

    private var disabledReason: String? {
        if working {
            return "Waiting for confirmation…"
        }
        if let baseReason = WalletClearSignGuard.approveDisabledReason(
            preview: preview,
            tx: tx,
            isOffline: isOffline,
            riskAcknowledged: riskAcknowledged
        ) {
            return baseReason
        }
        if signer == .usbHardware && allowedUSBDevice == nil {
            return "Connect an allowed USB Ledger or Trezor device first."
        }
        if isPreviewOnly && signer == .safeSecureEnclave {
            return
                "Safe Vault on-chain execution is not wired yet — choose Touch ID preview or USB Hardware."
        }
        return nil
    }

    private var primaryButtonTitle: String {
        if signer == .usbHardware {
            return isPreviewOnly ? "Prepare USB Packets" : "Prepare USB Signature"
        }
        return isPreviewOnly ? "Verify Revoke Plan" : "Confirm with Touch ID"
    }

    private var destinationLabel: String {
        let action = preview.decoded.action
        let isApproval =
            action.localizedCaseInsensitiveContains("Approve")
            || action.localizedCaseInsensitiveContains("Revoke")
        return isApproval ? "Spender" : "Destination"
    }

    var body: some View {
        ActionSheetChrome(
            title: preview.decoded.action,
            subtitle: preview.decoded.protocol,
            symbol: preview.decoded.blindCalldataWarning
                ? "exclamationmark.triangle.fill"
                : "checkmark.shield.fill",
            symbolTint: isMutated || preview.requiresExplicitRiskAck ? .red : .accentColor,
            width: 520,
            minWidth: 340,
            height: 540,
            onDismissRequest: {
                if !working {
                    dismiss()
                }
            }
        ) {
            EmptyView()
        } content: {
            Form {
                if isMutated {
                    Section {
                        InlineNoticeBanner(
                            "The transaction details changed after this preview was generated. Close and start again before confirming.",
                            title: "Changed after review",
                            tone: .blocked
                        )
                    }
                }

                if isPreviewOnly {
                    Section {
                        InlineNoticeBanner(
                            "Verifies the clear-signed revoke payload locally without broadcasting on-chain. Your on-chain allowance stays active until signed broadcast is sent.",
                            title: "Local preview only",
                            tone: .attention
                        )
                    }
                }

                Section("What this will do") {
                    Text(preview.decoded.summary)
                        .font(.body.weight(.medium))
                        .fixedSize(horizontal: false, vertical: true)

                    if let amount = preview.decoded.amountFormatted {
                        LabeledContent("Amount") {
                            Text(amount)
                                .monospacedDigit()
                                .fontWeight(.semibold)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }

                    let destination = preview.decoded.spenderOrRecipient ?? preview.decoded.target
                    LabeledContent(destinationLabel) {
                        HStack(spacing: 6) {
                            VStack(alignment: .trailing, spacing: 2) {
                                if let ens = tx.ensName, !ens.isEmpty {
                                    Text(ens)
                                        .lineLimit(1)
                                        .truncationMode(.middle)
                                        .help(ens)
                                }
                                Text(destination)
                                    .font(.caption.monospaced())
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                                    .help(destination)
                            }
                            ShieldedCopyButton(text: destination, sensitive: false, label: "Copy")
                                .fixedSize()
                        }
                    }

                    if let simulation = preview.simulation {
                        let succeeded = simulation.status == "ok"
                        let label =
                            succeeded
                            ? (simulation.routedViaTor
                                ? "Checked over Tor"
                                : "Simulated on local test chain")
                            : (simulation.revertReason ?? "Simulation reverted")
                        LabeledContent("Simulation") {
                            Label(
                                label,
                                systemImage: succeeded
                                    ? "checkmark.circle.fill"
                                    : "xmark.octagon.fill"
                            )
                            .font(.callout)
                            .foregroundStyle(succeeded ? .green : .red)
                            .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }

                if !preview.risks.isEmpty {
                    Section("Safety warnings") {
                        ForEach(preview.risks) { flag in
                            InlineNoticeBanner(
                                flag.detail,
                                title: flag.title,
                                tone: flag.severity >= .critical ? .blocked : .attention
                            )
                        }
                        if preview.requiresExplicitRiskAck {
                            Toggle(
                                "I understand this warning and still want to continue.",
                                isOn: $riskAcknowledged
                            )
                            .toggleStyle(.checkbox)
                            .disabled(working || isMutated)
                        }
                    }
                }

                Section {
                    DisclosureGroup("Signing method & technical details", isExpanded: $showDetails) {
                        Picker("Signer", selection: $signer) {
                            ForEach(WalletSignerMethod.allCases) { method in
                                Text(method.title).tag(method)
                            }
                        }
                        .disabled(working)

                        if signer == .usbHardware {
                            HStack {
                                Text(
                                    usbDevices.isEmpty
                                        ? "No USB Ledger or Trezor connected."
                                        : "\(usbDevices.count) USB device(s) detected."
                                )
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                Spacer()
                                Button("Rescan USB") {
                                    usbDevices = ShieldedMacUSBHardwareScanner.scanUSBDevices()
                                }
                                .controlSize(.small)
                            }
                            Text(ShieldedHardwareDisclosure.txSigningNotice)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                        } else if isPreviewOnly && signer == .safeSecureEnclave {
                            Text(
                                "Safe Vault on-chain execution is not wired yet. Switch to Touch ID or USB Hardware to verify this revoke plan."
                            )
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                        }

                        LabeledContent("Review lock") {
                            HStack(spacing: 6) {
                                Text(preview.binding.localClearSigningDigestHex)
                                    .font(.caption2.monospaced())
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                                    .help(preview.binding.localClearSigningDigestHex)
                                ShieldedCopyButton(
                                    text: preview.binding.localClearSigningDigestHex,
                                    sensitive: false,
                                    label: "Copy"
                                )
                                .fixedSize()
                            }
                        }

                        LabeledContent("Network & selector") {
                            Text(
                                "Chain \(tx.chainId) · Nonce \(tx.nonce) · \(preview.decoded.selectorHex)"
                            )
                            .font(.caption.monospaced())
                            .monospacedDigit()
                        }

                        if let subcalls = preview.decoded.subcalls, !subcalls.isEmpty {
                            ForEach(Array(subcalls.enumerated()), id: \.offset) { index, call in
                                Text("\(index + 1). \(call.summary)")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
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
            if working {
                ProgressView().controlSize(.small)
            }
            Spacer()
            Button("Cancel") { dismiss() }
                .keyboardShortcut(.cancelAction)
                .disabled(working)
                .fixedSize()
            Button(primaryButtonTitle) {
                confirm()
            }
            .buttonStyle(.cloakProminent)
            .keyboardShortcut(.defaultAction)
            .disabled(disabledReason != nil)
            .fixedSize()
            .help(disabledReason ?? "Review and verify this clear-signed plan.")
        }
        .textSelection(.enabled)
        .onChange(of: signer) { _, next in
            if next == .usbHardware && usbDevices.isEmpty {
                usbDevices = ShieldedMacUSBHardwareScanner.scanUSBDevices()
            }
        }
    }

    private func confirm() {
        guard disabledReason == nil else {
            return
        }
        working = true
        errorMessage = nil
        let selectedDevice = signer == .usbHardware ? allowedUSBDevice : nil
        Task {
            defer { working = false }
            do {
                try await onConfirm(signer, selectedDevice)
                dismiss()
            } catch {
                errorMessage = ShieldedWallet.message(for: error) ?? error.localizedDescription
            }
        }
    }
}
