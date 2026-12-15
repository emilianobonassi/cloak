import AppKit
import CloakChat
import SwiftUI

struct ArcFundsSections: View {
    let arc: ArcMode; let veniceAddress: String?; @Bindable var settings: AppSettings
    @State private var bridgeAmountText = "5"; @State private var bridgeRecipient = ""; @State private var bridgeProtocol: BridgeRail = .gateway
    @State private var gatewayDepositText = "5"; @State private var sendRecipient = ""; @State private var sendAmountText = "1"
    @State private var recoveryBurnTxHash = ""; @State private var showRecoveryInput = false
    @State private var confirmingAction: PendingAction?; @State private var mintGasWallet: ArcMode.MintGasWallet = .veniceBase
    @State private var clearingBurnTxHash: String?; @State private var refreshedAt: Date?; @State private var showExistingWallet = false; @State private var burnsLimit = 50
    @State private var gatewayLimit = 3

    private enum BridgeRail: String, CaseIterable, Identifiable {
        case gateway, cctpV2
        var id: Self { self }
        var title: String { self == .gateway ? "Circle Gateway (~0.5s)" : "Circle CCTP V2" }
    }

    private enum PendingAction: Identifiable {
        case depositGateway(ArcUSDC), bridgeGateway(recipient: String, amount: ArcUSDC, estimate: CircleGatewayEstimate?), bridgeCCTP(recipient: String, amount: ArcUSDC), sendArc(recipient: String, amount: ArcUSDC)
        var id: String {
            switch self {
            case .depositGateway(let a): "gw-dep-\(a.microUnits)"; case .bridgeGateway(let r, let a, _): "gw-br-\(r)-\(a.microUnits)"
            case .bridgeCCTP(let r, let a): "cctp-\(r)-\(a.microUnits)"; case .sendArc(let r, let a): "send-\(r)-\(a.microUnits)"
            }
        }
        var title: String {
            switch self {
            case .depositGateway(let a): "Deposit \(a.formattedUSD) USDC to Circle Gateway?"
            case .bridgeGateway(_, let a, _): "Bridge \(a.formattedUSD) USDC (Arc → Base) via Gateway?"
            case .bridgeCCTP(_, let a): "Burn \(a.formattedUSD) USDC (Arc → Base) via CCTP V2?"
            case .sendArc(_, let a): "Send \(a.formattedUSD) USDC on Arc?"
            }
        }
        var message: String {
            switch self {
            case .depositGateway(let a): return "Approves and deposits \(a.formattedUSD) USDC into Circle's non-custodial GatewayWallet on Arc Mainnet (chainID 5042). Gas is paid in Arc USDC."
            case .bridgeGateway(let r, let a, let e):
                let base = "Signs an EIP-712 BurnIntent for \(a.formattedUSD) USDC from your unified Circle Gateway balance on Arc (domain 26) to \(r) on Base (domain 6)."
                return e.map { "\(base)\n\nLive Circle quote: \($0.totalFeeUSDC) USDC total fee (base \($0.baseFeeUSDC)\($0.forwardingFeeUSDC.map { " + forwarder \($0)" } ?? "") USDC; max fee cap \($0.recommendedMaxFee.formattedUSD))." } ?? base
            case .bridgeCCTP(let r, let a): return "Burns \(a.formattedUSD) USDC on Arc Mainnet via TokenMessengerV2 for \(r) on Base (domain 6). Your burn hash is saved locally so you can poll IRIS v2 and mint on Base even after restart."
            case .sendArc(let r, let a): return "Transfers \(a.formattedUSD) ERC-20 USDC on Arc Mainnet (chainID 5042) to \(r). Public ledger transaction — irreversible once broadcast."
            }
        }
    }

    private static let onlyArcUSDC = "Send USDC on Arc Mainnet (chainID 5042) only — public ledger, not anonymous."

    var body: some View {
        if !arc.isAllowedByProfile {
            Section {
                HStack(alignment: .top, spacing: 8) {
                    Image(systemName: settings.effectiveSecurityProfile.symbol).foregroundStyle(.orange).accessibilityHidden(true)
                    Text("\(settings.effectiveSecurityProfile.title) turns off Arc and Circle Bridge, because Arc is a public ledger. Choose \(SecurityProfile.privateCloud.title) in Settings → General to use them.")
                        .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
            }
        } else {
            Section {
                HStack(alignment: .top, spacing: 8) {
                    Image(systemName: "eye").foregroundStyle(.orange).padding(.top, 1).accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 3) {
                        HStack(spacing: 2) {
                            Text("Public Ledger").font(.callout.weight(.semibold))
                            InfoButton("Public Ledger", note: "Arc (chain ID 5042) uses USDC for gas and settles in about 0.5 s. Cloak keeps this key apart from Tempo, Base and \(Chat.Kind.v.name), and moves USDC to Base through Circle Gateway and CCTP V2, for example to fund Venice.")
                        }
                        Text("Arc is a public ledger for now, so anyone can see this wallet's transfers. Its key is kept apart from your other wallets.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                }.padding(.vertical, 2)
            }
            if !arc.transportReady { Section { InlineStartTorBanner(message: "Start Tor or turn off Tor routing to refresh or bridge on Arc.", settings: settings) } }
            if let stop = arc.stop { Section { InlineNoticeBanner(stop.detail, tone: .attention, onDismiss: { arc.dismissStop() }) } }
            if let notice = arc.lastNotice { Section { InlineNoticeBanner(notice, tone: .ready) } }
            walletBody
                .confirmationDialog(confirmingAction?.title ?? "", isPresented: Binding(get: { confirmingAction != nil }, set: { if !$0 { confirmingAction = nil } }), presenting: confirmingAction) { action in
                    Button("Confirm & Sign", role: .none) {
                        Task {
                            switch action {
                            case .depositGateway(let a): await arc.depositToGateway(amount: a)
                            case .bridgeGateway(let r, let a, let e): await arc.bridgeArcToBaseViaGateway(recipient: r, amount: a, maxFee: e?.recommendedMaxFee ?? ArcUSDC(microUnits: 250_000))
                            case .bridgeCCTP(let r, let a): await arc.bridgeArcToBaseViaCCTP(recipient: r, amount: a)
                            case .sendArc(let r, let a): await arc.transferUSDC(to: r, amount: a)
                            }
                        }
                    }
                    Button("Cancel", role: .cancel) {}
                } message: { Text(verbatim: $0.message) }
                .onAppear { if bridgeRecipient.isEmpty, let veniceAddress { bridgeRecipient = veniceAddress } }
                .sheet(isPresented: $showExistingWallet) {
                    ExistingWalletSheet(targetName: "Arc", excludeSlot: "Arc", onImportHex: { try await arc.importWallet(privateKeyHex: $0) }, onImportData: { try await arc.importWallet(keyData: $0) })
                }
                .confirmationDialog("Clear pending CCTP V2 burn from list?", isPresented: Binding(get: { clearingBurnTxHash != nil }, set: { if !$0 { clearingBurnTxHash = nil } }), presenting: clearingBurnTxHash) { txHash in
                    Button("Clear Entry", role: .destructive) { arc.dismissCCTPBurn(txHash: txHash) }
                    Button("Cancel", role: .cancel) {}
                } message: { txHash in
                    Text("This removes \(txHash) from Cloak's local tracker only. Copy the tx hash first if you have not yet completed the Base mint via Resume Burn.")
                }
        }
    }

    @ViewBuilder private var walletBody: some View {
        WalletPresenceGate(
            presence: arc.presence, readingLabel: "Reading Arc wallet…", unreadableLabel: "Cloak couldn't read the Arc wallet from Keychain.",
            absentHeader: "Arc Wallet", absentDescription: "Creates an isolated self-custodial Arc wallet offline in this Mac's Keychain (USDC gas, Circle Gateway & CCTP V2).",
            createButtonLabel: "Create Arc Wallet", canCreate: true, retry: { Task { await arc.findWallet() } }, create: { Task { await arc.createWallet() } }, onUseExisting: { showExistingWallet = true }
        ) { address in
            Section {
                WalletAddressRow(address: address, qrWarning: Self.onlyArcUSDC)
                LabeledContent("Network") {
                    let net = Text("Arc Mainnet · chainID 5042 · Circle domain 26").font(.callout).multilineTextAlignment(.trailing)
                    if let block = arc.status?.blockNumber {
                        let blk = Text("#\(block.formatted())").font(.caption.monospacedDigit()).foregroundStyle(.secondary).lineLimit(1)
                        ViewThatFits(in: .horizontal) {
                            HStack(spacing: 6) { net.lineLimit(1).fixedSize(); blk.fixedSize() }
                            VStack(alignment: .trailing, spacing: 2) { net.fixedSize(horizontal: false, vertical: true); blk }
                        }
                    } else { net.fixedSize(horizontal: false, vertical: true) }
                }
                LabeledContent("Balance") {
                    if let st = arc.status {
                        VStack(alignment: .trailing, spacing: 2) {
                            Text("\(st.erc20USDC.formattedUSD) USDC").fontWeight(.medium).monospacedDigit()
                            if st.nativeUSDC != st.erc20USDC { Text("Native 18-dec: \(st.nativeUSDC.formattedUSD)").font(.caption2).foregroundStyle(.secondary).monospacedDigit() }
                        }
                    } else if arc.reading { ProgressView().controlSize(.small) }
                    else { Button("Check Balance") { Task { await arc.refresh() } }.controlSize(.small).fixedSize() }
                }
                LabeledContent("Gateway") {
                    if let st = arc.status {
                        if let total = st.gatewayTotalUSDC {
                            VStack(alignment: .trailing, spacing: 2) {
                                Text("\(total.formattedUSD) USDC").monospacedDigit()
                                let ethPart = (st.gatewayEthUnits?.units ?? 0) > 0 ? " · Eth\u{00A0}\(ArcUSDC(microUnits: st.gatewayEthUnits?.units ?? 0).formattedUSD)" : ""
                                Text(verbatim: "Arc\u{00A0}\(ArcUSDC(microUnits: st.gatewayArcUnits?.units ?? 0).formattedUSD) · Base\u{00A0}\(ArcUSDC(microUnits: st.gatewayBaseUnits?.units ?? 0).formattedUSD)\(ethPart)").font(.caption2).foregroundStyle(.secondary).monospacedDigit().multilineTextAlignment(.trailing).fixedSize(horizontal: false, vertical: true)
                            }
                        } else {
                            VStack(alignment: .trailing, spacing: 2) {
                                Text("Unavailable").foregroundStyle(.orange)
                                if let err = st.gatewayError, !err.isEmpty { Text(verbatim: err).font(.caption2).foregroundStyle(.secondary).lineLimit(2).help(err) }
                            }
                        }
                    } else { Text("—").foregroundStyle(.secondary) }
                }
                let refreshTrailing = HStack(spacing: 8) {
                    if let refreshedAt, !arc.reading {
                        Text("Updated \(refreshedAt.formatted(date: .omitted, time: .standard))").font(.caption2.monospacedDigit()).foregroundStyle(.secondary).lineLimit(1)
                    }
                    if arc.reading { ProgressView().controlSize(.mini) }
                    Button { Task { await arc.refresh(); if arc.stop == nil { refreshedAt = .now } } } label: { Label(arc.reading ? "Refreshing…" : "Refresh Arc", systemImage: "arrow.clockwise") }
                        .controlSize(.small).fixedSize().disabled(arc.working || arc.reading)
                }
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 8, minSpacer: 8, trailingWrap: .trailing) {
                    ExportPrivateKeyButton(title: "Arc Wallet", address: address, loadKey: { try ArcWalletKeychain.key() })
                } trailing: { refreshTrailing }
            } header: {
                HStack(spacing: 2) { Text("Arc Wallet"); InfoButton("Arc Wallet", note: "Arc's native USDC uses 18 decimals. The ERC-20 USDC at 0x3600…0000 uses 6.") }
            } footer: { Text("Arc gas is paid in USDC. Keys stay in this Mac's Keychain and never sync to iCloud.").foregroundStyle(.secondary) }

            bridgeSection
            transferSection
        }
    }

    private var bridgeSection: some View {
        Section {
            AdaptiveSegmentedPicker(title: "Protocol", selection: $bridgeProtocol, labelsHidden: false, fixedSegmented: false) {
                ForEach(BridgeRail.allCases) { Text($0.title).tag($0) }
            }
            if bridgeProtocol == .gateway {
                let depDisabledTip = arcDisabledTip(amountText: gatewayDepositText, availableMicros: arc.status?.erc20USDC.microUnits)
                usdAmountRow("Deposit to Gateway", fieldLabel: "Gateway deposit amount", text: $gatewayDepositText, prompt: "5",
                    buttonTitle: arc.activeAction == .depositingGateway ? "Depositing…" : "Deposit",
                    disabledTip: depDisabledTip, helpTip: "Deposit Arc USDC into Circle Gateway.") {
                    if let p = ArcUSDC.parseUSD(gatewayDepositText), p.microUnits > 0 { confirmingAction = .depositGateway(p) }
                }
            }
            let recipientField = TextField("Base recipient address", text: $bridgeRecipient, prompt: Text("0x… Base address")).labelsHidden().textFieldStyle(.roundedBorder).multilineTextAlignment(.leading).font(.caption.monospaced())
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    Text("Base Recipient").fixedSize()
                    Spacer(minLength: 8)
                    recipientField.frame(minWidth: 160, maxWidth: 260)
                    if let veniceAddress, bridgeRecipient.lowercased() != veniceAddress.lowercased() {
                        Button("Use Venice Wallet") { bridgeRecipient = veniceAddress }.controlSize(.small).fixedSize()
                    }
                }
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 8) {
                        Text("Base Recipient").font(.caption).foregroundStyle(.secondary)
                        Spacer(minLength: 4)
                        if let veniceAddress, bridgeRecipient.lowercased() != veniceAddress.lowercased() {
                            Button("Use Venice Wallet") { bridgeRecipient = veniceAddress }.controlSize(.small).fixedSize()
                        }
                    }
                    recipientField
                }
            }
            let label = arc.activeAction == .estimatingGateway ? "Quoting Fee…" : ((arc.activeAction == .bridgingGateway || arc.activeAction == .bridgingCCTP) ? "Signing…" : (bridgeProtocol == .gateway ? "Bridge (Gateway)" : "Burn (CCTP V2)"))
            let bridgeAvail: UInt64? = bridgeProtocol == .gateway ? arc.status?.gatewayArcUnits?.units : arc.status?.erc20USDC.microUnits
            let bridgeDisabledTip = arcDisabledTip(
                amountText: bridgeAmountText, availableMicros: bridgeAvail,
                recipient: bridgeRecipient, invalidRecipientTip: "Enter a valid 0x Base recipient address.",
                overTip: bridgeProtocol == .gateway ? "Amount exceeds your Circle Gateway Arc balance (leave ~$0.01+ for Gateway fee)." : Self.defaultSpendableOverTip)
            usdAmountRow("Bridge Arc → Base", fieldLabel: "Bridge amount", text: $bridgeAmountText, prompt: "5",
                buttonTitle: label, prominent: true, disabledTip: bridgeDisabledTip, helpTip: "Bridge USDC from Arc Mainnet to Base.") {
                guard let p = ArcUSDC.parseUSD(bridgeAmountText), p.microUnits > 0 else { return }
                let dest = bridgeRecipient.trimmingCharacters(in: .whitespacesAndNewlines)
                guard ArcClient.isValidEVMAddress(dest) else { return }
                if bridgeProtocol == .gateway {
                    Task {
                        guard let q = await arc.estimateGatewayBridge(recipient: dest, amount: p),
                              arc.stop == nil,
                              bridgeProtocol == .gateway,
                              bridgeRecipient.trimmingCharacters(in: .whitespacesAndNewlines) == dest,
                              ArcUSDC.parseUSD(bridgeAmountText) == p else { return }
                        if let avail = arc.status?.gatewayArcUnits?.units {
                            let (total, ov) = p.microUnits.addingReportingOverflow(q.recommendedMaxFee.microUnits)
                            if ov || total > avail {
                                arc.rejectPreflight("Insufficient Circle Gateway Arc balance for \(p.formattedUSD) + estimated max fee (\(q.recommendedMaxFee.formattedUSD)). Available: \(ArcUSDC(microUnits: avail).formattedUSD).")
                                return
                            }
                        }
                        confirmingAction = .bridgeGateway(recipient: dest, amount: p, estimate: q)
                    }
                } else { confirmingAction = .bridgeCCTP(recipient: dest, amount: p) }
            }
            if let c = arc.journalCorruption {
                VStack(alignment: .leading, spacing: 8) {
                    InlineNoticeBanner("Cloak couldn't read your saved Arc bridge journal (\(c.reason)). " + (c.quarantinedFile.map { "The unreadable file was kept as \($0.lastPathComponent). " } ?? "") + "New CCTP burns stay blocked until you reset the journal.", title: "Arc Bridge Journal Quarantined", tone: .attention)
                    TMFlowLayout(spacing: 8) {
                        if let b = c.quarantinedFile { Button("Reveal Backup") { NSWorkspace.shared.activateFileViewerSelecting([b]) }.controlSize(.small).fixedSize() }
                        Button("Reset Journal & Resume") { arc.acknowledgeAndResetCorruptJournal() }.controlSize(.small).buttonStyle(.cloakProminent).fixedSize()
                    }
                }
            }
            if !arc.queuedCCTPBurns.isEmpty {
                let shownBurns = Array(arc.queuedCCTPBurns.prefix(burnsLimit))
                let burnsTitle = Text("Pending CCTP V2 Burns (\(arc.queuedCCTPBurns.count.formatted()))").font(.caption.weight(.semibold)).monospacedDigit()
                let gasPicker = HStack(spacing: 6) {
                    Text("Base gas wallet").font(.caption2).foregroundStyle(.secondary).fixedSize()
                    Picker("Base mint gas wallet", selection: $mintGasWallet) { ForEach(ArcMode.MintGasWallet.allCases) { Text($0.title).tag($0) } }
                        .labelsHidden().controlSize(.small).frame(minWidth: 120, maxWidth: 180)
                        .help("Choose which local wallet pays Base ETH gas for MessageTransmitterV2.receiveMessage (USDC always mints to the burn's recipient).")
                }
                VStack(alignment: .leading, spacing: 10) {
                    AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, minSpacer: 8, trailingWrap: .leading) { burnsTitle.fixedSize() } trailing: { gasPicker }
                    VStack(alignment: .leading, spacing: 8) {
                        ForEach(shownBurns, id: \.burnTxHash) { rec in
                            let att = arc.attestation(for: rec.burnTxHash)
                            VStack(alignment: .leading, spacing: 6) {
                                HStack {
                                    Text(verbatim: "Burn: \(rec.amount.microUnits > 0 ? "\(rec.amount.formattedUSD) " : "")USDC → Base").font(.caption.weight(.medium)).monospacedDigit(); Spacer()
                                    Button("Clear") { clearingBurnTxHash = rec.burnTxHash }.buttonStyle(.borderless).font(.caption2).foregroundStyle(.secondary).fixedSize()
                                }
                                HStack(spacing: 6) {
                                    Text(rec.burnTxHash).font(.caption2.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle).textSelection(.enabled).help(rec.burnTxHash)
                                    Spacer(minLength: 4)
                                    CopyButton("Copy burn tx hash", side: 20, text: rec.burnTxHash)
                                }
                                TMFlowLayout(spacing: 8) {
                                    Button(arc.activeAction == .pollingAttestation ? "Checking IRIS…" : "Check IRIS v2 Attestation") { Task { await arc.pollCCTPAttestation(for: rec.burnTxHash) } }.controlSize(.small).fixedSize().disabled(arc.working)
                                    if att?.isReady == true {
                                        Button(arc.activeAction == .mintingCCTP ? "Minting…" : "Complete Base Mint") { Task { await arc.completeCCTPMint(for: rec.burnTxHash, gasWallet: mintGasWallet) } }
                                            .buttonStyle(.cloakProminent).controlSize(.small).fixedSize().disabled(arc.working)
                                    }
                                }
                            }.padding(8).background(.quaternary.opacity(0.4), in: RoundedRectangle(cornerRadius: 6))
                        }
                    }
                    PagedListFooter(total: arc.queuedCCTPBurns.count, visible: $burnsLimit, style: .pushFullWidth)
                }.padding(.vertical, 4)
            }
            ForEach(arc.recentGatewayTransfers.prefix(gatewayLimit)) { rec in
                let refHash = rec.mintTxHash ?? rec.transferId
                let infoBlock = VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: "Gateway \(rec.amount.formattedUSD) USDC → Base · \(rec.status.capitalized)").font(.caption.weight(.medium)).monospacedDigit()
                    HStack(spacing: 6) {
                        Text(refHash).font(.caption2.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle).textSelection(.enabled).help(refHash)
                        CopyButton("Copy transfer hash", side: 20, text: refHash)
                    }
                }
                let statusBtn = Button(arc.activeAction == .checkingGatewayStatus ? "Checking…" : "Check Status") { Task { await arc.checkGatewayTransferStatus(transferId: rec.transferId) } }.controlSize(.small).fixedSize().disabled(arc.working)
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, minSpacer: 8, leadingMinWidth: 140, trailingWrap: .trailing) { infoBlock } trailing: { statusBtn }
            }
            if arc.recentGatewayTransfers.count > 3 {
                PagedListFooter(total: arc.recentGatewayTransfers.count, visible: $gatewayLimit, style: .pushFullWidth)
            }
            if bridgeProtocol == .cctpV2 {
                VStack(alignment: .leading, spacing: 0) {
                    DisclosureHeader("Resume Burn", isExpanded: $showRecoveryInput, secondaryTitle: true)
                    if showRecoveryInput {
                        HStack(spacing: 6) {
                            TextField("Arc burn transaction hash", text: $recoveryBurnTxHash, prompt: Text("0x… 66-char Arc burn txHash")).labelsHidden().textFieldStyle(.roundedBorder).multilineTextAlignment(.leading).font(.caption.monospaced())
                            Button("Check IRIS") { Task { await arc.recoverCCTPBurn(txHash: recoveryBurnTxHash) } }.controlSize(.small).fixedSize()
                                .disabled(arc.working || !ArcClient.isValidTxHash(recoveryBurnTxHash))
                                .tip(!ArcClient.isValidTxHash(recoveryBurnTxHash) ? "Paste a valid 66-character 0x Arc burn transaction hash." : "Query Circle IRIS v2 attestation for this burn.")
                        }.padding(.top, 6)
                    }
                }
            }
        } header: { Text("Circle Bridge") } footer: {
            let feeNote = arc.status?.cctpArcToBaseFastFeeBps.map { "Fast bridge fee to Base right now: \($0.formatted()) bps." } ?? "Circle settles Arc deposits in about 0.5 s and sends the USDC to Base."
            Text("\(feeNote) Leave a little Arc USDC for gas (about $0.01). Private Cloud can't pay on Arc yet, so bridge Arc USDC to your Venice Wallet to pay per prompt.").foregroundStyle(.secondary)
        }
    }

    private func usdAmountRow(
        _ title: String, fieldLabel: String, text: Binding<String>, prompt: String,
        buttonTitle: String, prominent: Bool = false, disabledTip: String?, helpTip: String,
        action: @escaping () -> Void
    ) -> some View {
        AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, minSpacer: 8, trailingWrap: .trailing) {
            Text(title).fixedSize()
        } trailing: {
            HStack(spacing: 6) {
                Text("$").foregroundStyle(.secondary)
                TextField(fieldLabel, text: text, prompt: Text(prompt)).labelsHidden().textFieldStyle(.roundedBorder).multilineTextAlignment(.leading)
                    .font(.callout.monospacedDigit()).frame(minWidth: 80, maxWidth: 120)
                Button(buttonTitle, action: action)
                    .buttonStyle(prominent ? .cloakProminent : .cloakPush)
                    .controlSize(.small).fixedSize().disabled(disabledTip != nil).tip(disabledTip ?? helpTip)
            }
        }
    }

    private static let defaultSpendableOverTip = "Amount exceeds spendable Arc USDC balance (leave ~$0.01 for gas)."

    private func arcDisabledTip(
        amountText: String,
        availableMicros: UInt64?,
        reserveMicros: UInt64 = BridgeAsset.nativeGasReserveMicros,
        recipient: String? = nil,
        invalidRecipientTip: String? = nil,
        overTip: String = defaultSpendableOverTip
    ) -> String? {
        if !arc.transportReady { return "Start Tor or turn off Tor routing first." }
        if arc.working { return "Another Arc operation is already running." }
        if let recipient, !ArcClient.isValidEVMAddress(recipient) { return invalidRecipientTip }
        let micros = ArcUSDC.parseUSD(amountText)?.microUnits ?? 0
        if micros == 0 { return "Enter an amount greater than 0." }
        if let avail = availableMicros, micros > (avail > reserveMicros ? avail - reserveMicros : 0) { return overTip }
        return nil
    }

    private var transferSection: some View {
        Section("Transfer") {
            LabeledContent("Recipient") { TextField("Arc recipient address", text: $sendRecipient, prompt: Text("0x… Arc address")).labelsHidden().textFieldStyle(.roundedBorder).multilineTextAlignment(.leading).font(.caption.monospaced()).frame(maxWidth: 260) }
            let sendDisabledTip = arcDisabledTip(
                amountText: sendAmountText, availableMicros: arc.status?.erc20USDC.microUnits,
                recipient: sendRecipient, invalidRecipientTip: "Enter a valid 0x Arc recipient address.")
            usdAmountRow("Send Arc USDC", fieldLabel: "Send amount", text: $sendAmountText, prompt: "1",
                buttonTitle: arc.activeAction == .transferring ? "Sending…" : "Send",
                disabledTip: sendDisabledTip, helpTip: "Send ERC-20 USDC on Arc Mainnet.") {
                guard let p = ArcUSDC.parseUSD(sendAmountText), p.microUnits > 0 else { return }
                let dest = sendRecipient.trimmingCharacters(in: .whitespacesAndNewlines)
                guard ArcClient.isValidEVMAddress(dest) else { return }
                confirmingAction = .sendArc(recipient: dest, amount: p)
            }
        }
    }
}
