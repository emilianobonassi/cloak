#if CLOAK_DEV_PRIVATE_FUNDS
import AppKit
import CloakChat
import SwiftUI

struct SealWorkspaceView: View {
    @State private var session = SealSession.shared
    @State private var expectedBinarySha256 = ""
    @State private var showAdvanced = false

    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    @State private var breakUI = BreakUIStore.shared
    private var effBalances: SealBalanceSnapshotDTO? {
        breakUI.sealFixture?.balances ?? session.balanceSnapshot
    }
    private var effBackup: SealBackupState {
        breakUI.sealFixture?.backupState ?? session.backupState
    }
    private var effPosture: SealNetworkPosture {
        breakUI.sealFixture?.networkPosture ?? session.networkPosture
    }
    private var effError: String? {
        breakUI.sealFixture?.errorMessage ?? session.errorMessage
    }
    private var effRecipient: String {
        breakUI.sealFixture?.recipientAddress ?? session.sendRecipient
    }
    private var effProver: SealProverMemoryDTO? {
        breakUI.sealFixture?.proverMemory ?? session.registry?.proverMemory
    }
    #else
    private var effBalances: SealBalanceSnapshotDTO? { session.balanceSnapshot }
    private var effBackup: SealBackupState { session.backupState }
    private var effPosture: SealNetworkPosture { session.networkPosture }
    private var effError: String? { session.errorMessage }
    private var effRecipient: String { session.sendRecipient }
    private var effProver: SealProverMemoryDTO? { session.registry?.proverMemory }
    #endif

    private var hasVerifiedBinary: Bool { session.verifiedBinary != nil }

    var body: some View {
        Form {
            headerSection
            balancesAndShieldSection
            privateSendSection
            backupSection
            advancedSection
        }
        .formStyle(.grouped)
        .textSelection(.enabled)
        .task { await session.loadRegistry() }
    }

    private var headerSection: some View {
        Section {
            VStack(alignment: .leading, spacing: 8) {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 8) {
                        Label("SEAL Private Pool", systemImage: "seal.fill")
                            .font(.headline)
                        ShieldedWalletPill(
                            words: "Sepolia Testnet Preview",
                            color: .orange,
                            flexible: true
                        )
                        if effBackup.needsExport {
                            ShieldedWalletPill(
                                words: "Backup Required",
                                color: .red,
                                flexible: true
                            )
                        }
                    }
                    VStack(alignment: .leading, spacing: 4) {
                        Label("SEAL Private Pool", systemImage: "seal.fill")
                            .font(.headline)
                        ShieldedWalletPill(
                            words: "Sepolia Testnet Preview",
                            color: .orange,
                            flexible: true
                        )
                    }
                }

                Text(
                    "Testnet preview only (Ethereum mainnet is locked off). Uses post-quantum proofs with no protocol viewing keys. Deposits, withdrawals, and swap quotes remain visible to on-chain or quote counterparties."
                )
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
                .help(session.registry?.securityDisclosure ?? "")

                if case .needsTor = effPosture {
                    HStack {
                        Label(effPosture.label, systemImage: "network.slash")
                            .font(.caption)
                            .foregroundStyle(.orange)
                        Spacer()
                        Button("Turn On Tor") { session.enableTorAndStart() }
                            .controlSize(.small)
                    }
                } else if !effPosture.isAllowed {
                    Label(effPosture.label, systemImage: "hand.raised.fill")
                        .font(.caption)
                        .foregroundStyle(.red)
                        .fixedSize(horizontal: false, vertical: true)
                }

                if let err = effError {
                    Label(err, systemImage: "exclamationmark.triangle.fill")
                        .font(.caption)
                        .foregroundStyle(.red)
                        .fixedSize(horizontal: false, vertical: true)
                }

                if let ok = session.statusMessage {
                    Label(ok, systemImage: "checkmark.circle.fill")
                        .font(.caption)
                        .foregroundStyle(.green)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .padding(.vertical, 2)
        }
    }

    private var balancesAndShieldSection: some View {
        Section("Private Balances & Aave Earn") {
            if let snap = effBalances {
                LabeledContent("Synced Sepolia block") {
                    Text(snap.block)
                        .monospacedDigit()
                        .foregroundStyle(.secondary)
                }
                balanceRows("Private Cash", rows: snap.idleBalances)
                balanceRows("Private Aave Earn", rows: snap.aaveEarnBalances)
            } else {
                Text("No private Sepolia balance synced yet.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }

            HStack(spacing: 8) {
                Picker("Asset", selection: $session.depositPositionSpec) {
                    ForEach(session.registry?.positions ?? []) { pos in
                        Text("\(pos.symbol) (\(pos.isAaveEarn ? "Aave Earn" : "Private Cash"))")
                            .tag(pos.cliSpec)
                    }
                }
                .frame(minWidth: 0)

                TextField("Atomic units (e.g. 1000000 = 1 USDC)", text: $session.depositAmountAtomic)
                    .textFieldStyle(.roundedBorder)
                    .frame(minWidth: 110)

                Button("Preview Deposit") { session.prepareDepositBridge() }
                    .buttonStyle(.bordered)
                    .disabled(session.registry == nil)
            }

            if let pos = session.selectedDepositPosition,
               let formatted = SealAmountFormatter.humanPreview(
                   atomic: session.depositAmountAtomic,
                   decimals: pos.decimals,
                   symbol: pos.symbol
               )
            {
                Text("Equals \(formatted) (\(pos.decimals) decimals)")
                    .font(.caption)
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
            }

            if let intent = session.depositIntent {
                Label(
                    "Preview ready: Cloak wallet \(ShieldedWalletAddress.short(intent.fundingAddress)) → \(intent.symbol) (\(intent.amountAtomic) atomic units on Sepolia · public deposit)",
                    systemImage: "arrow.down.circle.fill"
                )
                .font(.caption)
                .foregroundStyle(.blue)
                .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var privateSendSection: some View {
        Section("Send Privately") {
            TextField("Recipient SEAL_… address", text: $session.sendRecipient)
                .textFieldStyle(.roundedBorder)
                .onChange(of: session.sendRecipient) { _, _ in
                    Task { await session.validateRecipientAddress() }
                }

            if !effRecipient.isEmpty {
                HStack {
                    Text(SealAddressFormatter.abbreviated(effRecipient))
                        .font(.caption.monospaced())
                        .foregroundStyle(.secondary)
                    Spacer()
                    Button("Copy") {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(effRecipient, forType: .string)
                    }
                    .controlSize(.small)
                }
            }

            if let check = session.sendAddressCheck {
                Label("Valid recipient (\(check.fingerprint))", systemImage: "checkmark.seal.fill")
                    .font(.caption)
                    .foregroundStyle(.green)
            } else if let addrErr = session.sendAddressError {
                Label(addrErr, systemImage: "xmark.octagon.fill")
                    .font(.caption)
                    .foregroundStyle(.red)
                    .fixedSize(horizontal: false, vertical: true)
            }

            HStack(spacing: 8) {
                TextField("Atomic shares (base units)", text: $session.sendAmountAtomic)
                    .textFieldStyle(.roundedBorder)
                Button("Send Privately") {
                    Task { await session.planPrivateSend(execute: true) }
                }
                .buttonStyle(.borderedProminent)
                .disabled(session.isBusy || !effPosture.isAllowed || !hasVerifiedBinary)
            }

            if let pos = session.selectedSendPosition,
               let formatted = SealAmountFormatter.humanPreview(
                   atomic: session.sendAmountAtomic,
                   decimals: pos.decimals,
                   symbol: pos.symbol
               )
            {
                Text("Equals \(formatted) (\(pos.decimals) decimals)")
                    .font(.caption)
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
            }

            if !hasVerifiedBinary {
                Text("Verify a pinned seal binary under Advanced & Worker Details to enable private sending.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }

            Text(session.sendKind.disclosure)
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var backupSection: some View {
        Section("Encrypted Backup") {
            Label(
                effBackup.statusTitle,
                systemImage: effBackup.needsExport
                    ? "exclamationmark.shield.fill"
                    : "checkmark.shield.fill"
            )
            .foregroundStyle(effBackup.needsExport ? .orange : .green)
            .font(.callout.weight(.semibold))

            Text(SealBackupState.mandatoryWarning)
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)

            Button("Export Backup") {
                Task { await session.exportEncryptedBackup() }
            }
            .buttonStyle(.bordered)
            .disabled(session.isBusy || !hasVerifiedBinary)

            if !hasVerifiedBinary {
                Text("Verify a pinned seal binary under Advanced & Worker Details to export a real encrypted backup.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var advancedSection: some View {
        Section {
            DisclosureGroup("Advanced & Worker Details", isExpanded: $showAdvanced) {
                Picker("Payment recovery", selection: $session.sendKind) {
                    ForEach(SealPaymentKind.allCases) { kind in
                        Text(kind.rawValue).tag(kind)
                    }
                }
                .pickerStyle(.segmented)

                Button("Dry-Run Plan Check (No Send)") {
                    Task { await session.planPrivateSend(execute: false) }
                }
                .buttonStyle(.bordered)
                .disabled(session.isBusy || !effPosture.isAllowed)

                LabeledContent("Private Swap Quote") {
                    Text(
                        session.rfqPreview.isAdapterPinned
                            ? "Pinned Sepolia adapter · \(session.rfqPreview.shares) atomic shares"
                            : "Unpinned adapter blocked"
                    )
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(session.rfqPreview.isAdapterPinned ? Color.secondary : .red)
                }

                Text(SealRfqQuoteSummary.makerVisibilityNote)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)

                if let mem = effProver {
                    LabeledContent("Prover memory headroom") {
                        let readable = ByteCountFormatter.string(
                            fromByteCount: Int64(mem.availableHeadroomBytes),
                            countStyle: .memory
                        )
                        Text("\(readable) · \(mem.sufficient ? "Ready" : "Low — pause local AI")")
                            .monospacedDigit()
                            .foregroundStyle(mem.sufficient ? .green : .orange)
                    }
                    .help(
                        "Requires >= 750 MiB free RAM. Runs inside macOS sandbox-exec with network egress restricted to Cloak's loopback Tor SOCKS5 bridge (requires a Tor-enabled seal-cli build)."
                    )
                }

                HStack(spacing: 8) {
                    TextField("Expected seal SHA-256 (64 hex)", text: $expectedBinarySha256)
                        .textFieldStyle(.roundedBorder)
                    Button("Verify SEAL Binary…") {
                        session.stagePinnedBinary(expectedSha256: expectedBinarySha256)
                    }
                    .buttonStyle(.bordered)
                }

                if let bin = session.verifiedBinary {
                    Label(
                        "Verified binary (\(bin.sha256Hex.prefix(16))…)",
                        systemImage: "checkmark.circle.fill"
                    )
                    .font(.caption.monospaced())
                    .foregroundStyle(.green)
                }
            }
        }
    }

    @ViewBuilder
    private func balanceRows(_ title: String, rows: [SealBalanceRowDTO]) -> some View {
        if rows.isEmpty {
            LabeledContent(title) {
                Text("0")
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
            }
        } else {
            ForEach(rows.prefix(12)) { row in
                LabeledContent("\(title) · \(row.symbol)") {
                    Text("\(row.assets) (\(row.shares) shares)")
                        .font(.caption.monospacedDigit())
                }
            }
        }
    }
}
#endif
