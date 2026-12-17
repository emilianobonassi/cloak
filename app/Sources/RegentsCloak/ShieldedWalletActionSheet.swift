import CloakChat
import SwiftUI

struct ShieldedWalletActionSheet: View {
    let wallet: ShieldedWallet; let opened: ShieldedWalletOpened; let kind: ShieldedWalletAction.Kind
    var initialTokenSymbol: String? = nil
    var initialAmount: String? = nil
    var onConfigureNodes: (() -> Void)? = nil
    @Environment(\.dismiss) private var dismiss
    @State private var tokenID: String?; @State private var amount = ""; @State private var recipient = ""
    @State private var broadcastMode: ShieldedWalletBroadcastMode = .selfEoa
    @State private var broadcasterFee = "0.20"; @State private var broadcasterMaxCap = "0.25"; @State private var tipCapEth = "0.005"
    @State private var selectedRetryRecoveryKey = ""; @State private var problem: Problem?
    @State private var quotes = 0
    @State private var quoteSeq = 0
    @State private var review: Review?
    @State private var sends = 0
    @State private var step: ShieldedWalletSendStep?
    @State private var transactions: [String] = []
    @State private var privacyRiskAck = false
    @State private var allocatingFresh = false
    @State private var resolvingEns = false
    @State private var resolvedEnsPreview: ShieldedEnsPreview?
    private var isMainnetRailgunLocked: Bool {
        wallet.network != .testChain && wallet.network != .sepolia
    }

    private enum Field { case amount, to, broadcast, action }
    private struct Problem { let field: Field; let message: String }
    private struct Token: Identifiable {
        let id: String; let address: String?; let symbol: String; let decimals: Int; let balance: ShieldedUnits; let pending: ShieldedUnits
        func shieldedAmount(_ u: ShieldedUnits) -> ShieldedAmount { ShieldedAmount(units: u, decimals: decimals, symbol: symbol) }
        func amount(_ u: ShieldedUnits) -> String { shieldedAmount(u).formatted }
    }
    private struct Review { let quote: ShieldedQuote; let token: Token; let resolvedEnsName: String? }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 6) {
                Text(kind.title).font(.title2.weight(.semibold))
                if wallet.network == .testChain { ShieldedWalletPill(words: "Test funds", color: .orange, sep: true) }
            }.padding([.horizontal, .top], 24)
            if isMainnetRailgunLocked && transactions.isEmpty {
                InlineNoticeBanner("Mainnet RAILGUN signing is locked pending independent security audit. You can preview quotes here; live mainnet signing is blocked before Touch ID.", title: "Mainnet RAILGUN Locked (Preview Only)", tone: .off, symbol: "lock.fill")
                    .padding(.horizontal, 24).padding(.top, 10)
            }
            if !transactions.isEmpty { done } else if let review { reviewing(review) } else { form }
        }
        .frame(minWidth: 340, idealWidth: 560, minHeight: 420, idealHeight: kind == .deposit ? 520 : 640)
        .textSelection(.enabled)
        .dismissOnSheetRequest { if sends == 0 && quotes == 0 && !allocatingFresh && !resolvingEns { dismiss() } }
        .modalEditingGuard(sends > 0 || quotes > 0 || allocatingFresh || resolvingEns || review != nil || !amount.isEmpty || !recipient.isEmpty)
        .onChange(of: wallet.network) {
            resetQuoteState(clearProblem: true); resolvedEnsPreview = nil
            if sends == 0 { dismiss() }
        }
        .onChange(of: tokenID) {
            resetQuoteState(clearProblem: true)
            if let s = tokens.first(where: { $0.id == tokenID }) {
                let isEth = s.symbol.uppercased() == "ETH" || s.symbol.uppercased() == "WETH"
                broadcasterFee = isEth ? "0.0005" : "0.20"
                broadcasterMaxCap = isEth ? "0.001" : "0.25"
            }
        }
        .onChange(of: broadcastMode) { resetQuoteState(clearProblem: true) }
        .onChange(of: amount) { resetQuoteState() }
        .onChange(of: recipient) {
            resetQuoteState()
            if let ens = resolvedEnsPreview, !ens.matches(recipient) { resolvedEnsPreview = nil }
        }
        .onChange(of: tokens.map(\.id)) {
            if tokenID == nil || !tokens.contains(where: { $0.id == tokenID }) {
                tokenID = initialTokenSymbol.flatMap { sym in tokens.first { $0.symbol.caseInsensitiveCompare(sym) == .orderedSame }?.id } ?? tokens.first?.id
            }
        }
        .onAppear {
            tokenID = initialTokenSymbol.flatMap { sym in tokens.first { $0.symbol.caseInsensitiveCompare(sym) == .orderedSame }?.id } ?? tokens.first?.id
            if let initialAmount, !initialAmount.isEmpty { amount = initialAmount }
            if let s = tokens.first(where: { $0.id == tokenID }), s.symbol.uppercased() == "ETH" || s.symbol.uppercased() == "WETH" {
                broadcasterFee = "0.0005"; broadcasterMaxCap = "0.001"
            }
            broadcastMode = (kind != .deposit && wallet.network != .testChain) ? .publicBroadcaster : .selfEoa
        }
        .task { await CloakFundedWalletsStore.shared.ensureLocalPersonaAddressesLoaded(); if wallet.poolSnapshot == nil { await wallet.refreshPhase2ReadModelsQuietly() } }
    }

    private var chain: ShieldedChainId { wallet.network.shieldedChainId }
    private var tokens: [Token] {
        guard let snap = wallet.snapshot else { return [] }
        return kind == .deposit
            ? snap.publicTokens.map { Token(id: $0.token ?? "ETH", address: $0.token, symbol: $0.symbol, decimals: $0.decimals, balance: $0.amount, pending: ShieldedUnits(0)) }
            : snap.privateTokens.map { Token(id: $0.token, address: $0.token, symbol: $0.symbol, decimals: $0.decimals, balance: $0.available, pending: $0.pending) }
    }

    private var form: some View {
        let tokens = tokens, selected = tokens.first { $0.id == tokenID }
        return VStack(spacing: 0) {
            Form {
                Section {
                    if tokens.isEmpty {
                        VStack(alignment: .leading, spacing: 6) {
                            HStack(spacing: 8) {
                                let emptyText = wallet.syncs > 0 ? "Syncing wallet balances…"
                                    : (wallet.snapshot == nil ? "Sync first to choose a token."
                                        : (kind == .deposit
                                            ? "No public tokens on \(wallet.network.title) yet. Fund your staging 0x address and sync."
                                            : "No spendable private balance on \(wallet.network.title) yet. Deposit funds first."))
                                Text(emptyText).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                                Spacer()
                                if wallet.syncs > 0 { ProgressView().controlSize(.small) }
                                else {
                                    Button(wallet.snapshot == nil ? "Sync now" : "Refresh") { wallet.sync() }
                                        .buttonStyle(.cloakProminent)
                                        .controlSize(.small)
                                        .disabled(!wallet.online)
                                        .fixedSize()
                                }
                            }
                            if kind == .deposit, wallet.snapshot != nil, let staging = opened.publicAddress {
                                LabeledContent("Staging 0x address") {
                                    ShieldedWalletAddress(address: staging, sensitive: false, copyLabel: "Copy staging address")
                                }.font(.caption)
                            }
                            if let p = wallet.problem, p.place == .sync { ShieldedWalletProblemText(message: p.message) }
                        }
                    } else {
                        Picker("Token", selection: $tokenID) {
                            ForEach(tokens) { Text(name(of: $0, among: tokens)).tag(Optional($0.id)) }
                        }.disabled(quotes > 0)
                    }
                    LabeledContent("Amount") {
                        HStack(spacing: 8) {
                            TextField("", text: $amount, prompt: Text("0"))
                                .labelsHidden()
                                .monospacedDigit()
                                .textFieldStyle(.roundedBorder)
                                .disabled(quotes > 0)
                            Button("Max") { if let s = selected { amount = ShieldedAmount(units: s.balance, decimals: s.decimals, symbol: s.symbol).entry } }
                                .controlSize(.small).disabled(selected == nil || quotes > 0).fixedSize()
                                .tip(selected == nil ? "Sync wallet first to load token balance." : "Fill your full available balance.")
                        }
                    }
                    if kind != .deposit, let selected, !selected.pending.isZero {
                        Label("Locked / POI pending: \(selected.amount(selected.pending)) (not spendable until innocence check clears).", systemImage: "clock")
                            .font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                    }
                    problemText(.amount)
                    if kind != .deposit {
                        LabeledContent("To") {
                            if kind == .withdraw {
                                ShieldedEnsRecipientRow(
                                    wallet: wallet,
                                    recipient: $recipient,
                                    ensPreview: $resolvedEnsPreview,
                                    resolvingEns: $resolvingEns,
                                    allocatingFresh: $allocatingFresh,
                                    freshPurpose: "railgun_withdraw",
                                    disabled: quotes > 0,
                                    onError: { msg in problem = msg.map { Problem(field: .to, message: $0) } }
                                )
                            } else {
                                TextField("", text: $recipient, prompt: Text("0zk…")).labelsHidden().font(.callout.monospaced()).textFieldStyle(.roundedBorder).disabled(quotes > 0)
                            }
                        }
                        if kind == .withdraw, let ens = resolvedEnsPreview, ens.matches(recipient) {
                            ShieldedEnsPreviewBanner(preview: ens, network: wallet.network)
                        }
                        problemText(.to)
                    }
                }
                if let selected {
                    Section("Privacy checks") {
                        ShieldedPrivacyChecksCard(report: adviceReport(for: selected), ackBinding: $privacyRiskAck) { amount = $0 }
                    }
                }
                if kind != .deposit { broadcastSection(selected: selected) }
                if let problem, problem.field == .action {
                    Section {
                        ShieldedWalletProblemText(message: problem.message)
                        if problem.message.contains("check Activity") {
                            Button("Sync now") {
                                wallet.sync()
                                dismiss()
                            }.controlSize(.small)
                        }
                    }
                }
            }.formStyle(.grouped).scrollContentBackground(.hidden)
            VStack(alignment: .leading, spacing: 10) {
                ShieldedWalletOfflineNote(wallet: wallet).font(.callout).foregroundStyle(.secondary)
                HStack {
                    if quotes > 0 { ProgressView().controlSize(.small) }
                    Spacer()
                    Button("Cancel") {
                        quoteSeq += 1
                        dismiss()
                    }
                    .keyboardShortcut(.cancelAction)
                    .disabled(allocatingFresh || resolvingEns)
                    .fixedSize()
                    let needsAck = selected.map { adviceReport(for: $0).requiresExplicitAck } ?? false
                    Button("Review") { requestQuote(for: selected) }
                        .buttonStyle(.cloakProminent)
                        .keyboardShortcut(.defaultAction)
                        .disabled(
                            !wallet.online || wallet.isTransportOffline || quotes > 0
                                || allocatingFresh || resolvingEns || selected == nil || (needsAck && !privacyRiskAck)
                        )
                        .fixedSize()
                }
            }.padding(20)
        }
    }

    private func adviceReport(for selected: Token, overrideRecipient: String? = nil) -> PoolAdviceReport {
        let mSym: (String) -> Bool = { $0.caseInsensitiveCompare(selected.symbol) == .orderedSame || (selected.symbol.uppercased() == "WETH" && $0.uppercased() == "ETH") }, act = wallet.activitySnapshot?.entries ?? []
        let ownDeps = (wallet.notesSnapshot?.notes ?? []).filter { $0.lockReason != .spent && mSym($0.tokenSymbol) }.compactMap { ShieldedDecimalParser.parsePositiveAmount($0.amountDecimal) }
        let ownSigs = act.filter { $0.kind == .shield && $0.status != .failed && mSym($0.tokenSymbol) }.compactMap { e in ShieldedDecimalParser.parsePositiveAmount(e.amountDecimal).map { OwnDepositSignal(amount: $0, timestampUnix: e.timestampUnix) } }
        let recentEx = act.filter { $0.kind == .unshield && $0.status != .failed && mSym($0.tokenSymbol) }.compactMap { e in ShieldedDecimalParser.parsePositiveAmount(e.amountDecimal).map { OwnExitSignal(amount: $0, timestampUnix: e.timestampUnix) } }
        let effectiveRecipient = kind == .withdraw ? (overrideRecipient ?? ShieldedEnsPreview.effectiveAddress(resolvedEnsPreview, for: recipient)) : nil
        return ShieldedPoolAdvisor.evaluate(isPrivacyPoolsV2: false, isDeposit: kind == .deposit, isPrivateTransfer: kind == .send, usesRelayerOrBroadcaster: broadcastMode != .selfEoa, isRagequit: false, tokenSymbol: selected.symbol, amountDecimal: amount, availableBalanceDecimal: selected.shieldedAmount(selected.balance).posixEntry, poolSnapshot: wallet.poolSnapshot, ownDepositAmounts: ownDeps, ownDepositSignals: ownSigs, recentExitSignals: recentEx, recipientAddress: effectiveRecipient, ownDepositAddress: opened.publicAddress, knownPersonas: wallet.knownPersonaAddresses(), viaTor: wallet.phase2TransportPosture.viaTor, isOffline: wallet.isTransportOffline)
    }

    private func broadcastSection(selected: Token?) -> some View {
        Section {
            Picker("Broadcast", selection: $broadcastMode) {
                Text("Gasless broadcaster").tag(ShieldedWalletBroadcastMode.publicBroadcaster)
                Text("Sponsored EIP-7702").tag(ShieldedWalletBroadcastMode.relayAdapt7702)
                Text("Self-broadcast").tag(ShieldedWalletBroadcastMode.selfEoa)
            }.disabled(quotes > 0)
            switch broadcastMode {
            case .publicBroadcaster:
                LabeledContent("Broadcaster") {
                    if wallet.configuredBroadcasterURL.isEmpty {
                        HStack(spacing: 6) {
                            Text("Not configured").foregroundStyle(.orange)
                            if let onConfigureNodes {
                                Button("Configure…") {
                                    dismiss()
                                    onConfigureNodes()
                                }.controlSize(.mini).fixedSize()
                            }
                        }
                    } else {
                        Text(verbatim: wallet.configuredBroadcasterURL)
                            .font(.caption.monospaced())
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .help(wallet.configuredBroadcasterURL)
                    }
                }
                if wallet.network == .sepolia, selected?.symbol.uppercased() == "USDC" {
                    let sepoliaNote = "Sepolia has no Chainlink USDC/USD feed, so USDC broadcaster fees "
                        + "are blocked automatically. Use WETH or Self-broadcast on Sepolia."
                    Label(sepoliaNote, systemImage: "info.circle")
                        .font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                }
                LabeledContent("Broadcaster fee (\(selected?.symbol ?? "token"))") {
                    TextField("", text: $broadcasterFee, prompt: Text("0.5")).labelsHidden().monospacedDigit().textFieldStyle(.roundedBorder).frame(minWidth: 100, idealWidth: 120, maxWidth: 160)
                }
                LabeledContent("Max fee cap (\(selected?.symbol ?? "token"))") {
                    TextField("", text: $broadcasterMaxCap, prompt: Text("1")).labelsHidden().monospacedDigit().textFieldStyle(.roundedBorder).frame(minWidth: 100, idealWidth: 120, maxWidth: 160)
                }
                let pending = opened.pendingRecoveryKeys ?? []
                if !pending.isEmpty {
                    let visiblePending: [String] = {
                        var list = Array(pending.prefix(50))
                        if !selectedRetryRecoveryKey.isEmpty, !list.contains(selectedRetryRecoveryKey), pending.contains(selectedRetryRecoveryKey) {
                            list.append(selectedRetryRecoveryKey)
                        }
                        return list
                    }()
                    Picker("Retry pending broadcast", selection: $selectedRetryRecoveryKey) {
                        Text("None (new broadcast)").tag("")
                        ForEach(visiblePending, id: \.self) { Text(ShieldedWalletAddress.short($0)).tag($0) }
                    }
                }
            case .relayAdapt7702:
                LabeledContent("7702 contract") {
                    if wallet.configured7702Contract.isEmpty { Text("Not configured").foregroundStyle(.orange) }
                    else { ShieldedWalletAddress(address: wallet.configured7702Contract) }
                }
                LabeledContent("Max coinbase tip (\(chain.nativeSymbol))") {
                    TextField("", text: $tipCapEth, prompt: Text("0.005")).labelsHidden().monospacedDigit().textFieldStyle(.roundedBorder).frame(minWidth: 100, idealWidth: 120, maxWidth: 160)
                }
            case .selfEoa:
                Label("Self-broadcast pays gas from your public EOA and links it to this transaction on-chain.", systemImage: "exclamationmark.triangle.fill")
                    .font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            }
            problemText(.broadcast)
        } header: { Text("Privacy Broadcast") } footer: {
            if broadcastMode == .publicBroadcaster { Text("Fee is paid inside the ZK proof from your shielded balance. Zero \(chain.nativeSymbol) needed on your EOA; fees are checked against on-chain Chainlink oracles.") }
            else if broadcastMode == .relayAdapt7702 { Text("Uses a fresh zero-\(chain.nativeSymbol) ephemeral EOA with EIP-7702 authorization bound into the proof. Configure contract & builder RPC in Privacy & Nodes.") }
        }
    }

    private func reviewing(_ review: Review) -> some View {
        let terms = review.quote.terms, mode = terms.broadcastMode ?? .selfEoa
        let destination = kind == .deposit ? opened.privateAddress : terms.action.to
        let amtVal = review.token.shieldedAmount(terms.action.amount), protoVal = review.token.shieldedAmount(terms.protocolFee)
        let netVal = ShieldedAmount(units: terms.networkFee, decimals: 18, symbol: chain.nativeSymbol), arrVal = review.token.shieldedAmount(terms.arrives)
        return VStack(spacing: 0) {
            Form {
                Section {
                    LabeledContent("Amount") { Text(amtVal.formatted).monospacedDigit().tip(amtVal.isSubMicroDust ? "\(amtVal.entry) \(amtVal.symbol)" : "") }
                    if let destination { LabeledContent("To") { ShieldedWalletAddress(address: destination, sensitive: true, wrappedFull: true) } }
                    if let ens = review.resolvedEnsName { LabeledContent("Resolved ENS") { Text(verbatim: ens).font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle).help(ens) } }
                    if !terms.protocolFee.isZero { LabeledContent("Protocol fee") { Text(protoVal.formatted).monospacedDigit().tip(protoVal.isSubMicroDust ? "\(protoVal.entry) \(protoVal.symbol)" : "") } }
                    LabeledContent("Broadcast") {
                        HStack(spacing: 6) { Text(mode.title); if mode == .selfEoa && kind != .deposit { ShieldedWalletPill(words: "EOA linked", color: .orange, sep: true) } }
                    }
                    if let b = terms.broadcaster {
                        LabeledContent("Pinned broadcaster") { ShieldedWalletAddress(address: b.railgunAddress, sensitive: true, wrappedFull: true) }
                        if let fee = UInt128(b.feeAmount), let cap = UInt128(b.maxFeeCap) {
                            LabeledContent("Broadcaster fee") {
                                Text("\(review.token.amount(ShieldedUnits(fee))) (cap \(review.token.amount(ShieldedUnits(cap))))")
                                    .monospacedDigit().multilineTextAlignment(.trailing).fixedSize(horizontal: false, vertical: true)
                            }
                        }
                        if let fb = b.fallbackBroadcasters, !fb.isEmpty { LabeledContent("Auto-failover") { Text("\(fb.count.formatted()) fallback\(fb.count == 1 ? "" : "s")").monospacedDigit().foregroundStyle(.secondary) } }
                    }
                    if terms.oracleSanity?.verified == true { LabeledContent("Oracle fee check") { Text("Chainlink").foregroundStyle(.secondary) } }
                    if let s7 = terms.relayAdapt7702 { LabeledContent("7702 contract") { ShieldedWalletAddress(address: s7.contract, sensitive: false, wrappedFull: true) } }
                    if mode == .selfEoa { LabeledContent("Network fee") { Text("Up to \(netVal.formattedCeiling)").monospacedDigit() } }
                    LabeledContent("Arrives") { Text(arrVal.formatted).monospacedDigit().tip(arrVal.isSubMicroDust ? "\(arrVal.entry) \(arrVal.symbol)" : "") }
                } footer: { Text(kind.visibility(for: mode, on: chain)) }
                if let problem { Section { ShieldedWalletProblemText(message: problem.message) } }
            }.formStyle(.grouped).scrollContentBackground(.hidden)
            VStack(alignment: .leading, spacing: 10) {
                ShieldedWalletOfflineNote(wallet: wallet).font(.callout).foregroundStyle(.secondary)
                let backBtn = Button("Back") {
                    self.review = nil
                    problem = nil
                }
                .keyboardShortcut(.cancelAction)
                .disabled(sends > 0)
                .fixedSize()
                let confirmTitle = isMainnetRailgunLocked ? "Mainnet Locked" : (kind == .deposit ? "Deposit" : "Confirm & \(kind.title)")
                let confirmBtn = Button(confirmTitle) { confirm(review) }
                    .buttonStyle(.cloakProminent)
                    .keyboardShortcut(.defaultAction)
                    .disabled(!wallet.online || sends > 0 || isMainnetRailgunLocked)
                    .fixedSize()
                AdaptiveSplitRow(minSpacer: 8, trailingWrap: .trailing) {
                    progress
                } trailing: {
                    HStack(spacing: 8) { backBtn; confirmBtn }
                }
            }.padding(20)
        }
    }

    private var done: some View {
        VStack(spacing: 0) {
            Form { Section("Confirmed") { ForEach(Array(transactions.enumerated()), id: \.offset) { _, h in ShieldedWalletAddress(address: h) } } }.formStyle(.grouped).scrollContentBackground(.hidden)
            VStack(alignment: .leading, spacing: 10) {
                if let problem { ShieldedWalletProblemText(message: problem.message) }
                HStack { progress; Spacer(); Button("Done") { dismiss() }.buttonStyle(.cloakProminent).keyboardShortcut(.defaultAction).fixedSize() }
            }.padding(20)
        }
    }

    @ViewBuilder private var progress: some View {
        if sends > 0 { HStack(spacing: 8) { ProgressView().controlSize(.small); if let step { Text(step.words).foregroundStyle(.secondary) } } }
    }
    @ViewBuilder private func problemText(_ f: Field) -> some View { if let problem, problem.field == f { ShieldedWalletProblemText(message: problem.message) } }
    private func name(of token: Token, among tokens: [Token]) -> String {
        guard let addr = token.address, tokens.count(where: { $0.symbol == token.symbol }) > 1 else { return token.symbol }
        return "\(token.symbol) \(ShieldedWalletAddress.short(addr))"
    }

    private func resetQuoteState(clearProblem: Bool = false) {
        quoteSeq += 1; review = nil; privacyRiskAck = false
        if clearProblem { problem = nil }
    }

    private func requestQuote(for token: Token?) {
        guard wallet.online, quotes == 0, review == nil, transactions.isEmpty else { return }
        problem = nil
        guard let token else { problem = Problem(field: .action, message: tokens.isEmpty ? "Sync first to choose a token." : "Choose a token."); return }
        let units: ShieldedUnits
        switch ShieldedAmount.parse(amount, decimals: token.decimals) {
        case .amount(let v) where !v.isZero: units = v
        case .amount: problem = Problem(field: .amount, message: "Enter an amount greater than zero."); return
        case .invalid: problem = Problem(field: .amount, message: "Enter an amount."); return
        case .tooPrecise:
            let msg = token.decimals == 0 ? "Enter a whole number." : (token.decimals == 1 ? "Use at most 1 decimal place." : "Use at most \(token.decimals) decimal places.")
            problem = Problem(field: .amount, message: msg); return
        }
        var normalizedRecipient: String? = nil
        var ensToResolve: String? = nil
        var resolvedEnsName: String? = nil
        let rawRecipient = recipient.trimmingCharacters(in: .whitespacesAndNewlines)
        if kind == .withdraw {
            if rawRecipient.lowercased().hasSuffix(".eth") {
                guard rawRecipient.count <= 253 else {
                    problem = Problem(field: .to, message: "ENS name exceeds maximum length (253 characters)."); return
                }
                if let ens = resolvedEnsPreview, ens.matches(rawRecipient) {
                    normalizedRecipient = ens.address; resolvedEnsName = rawRecipient
                } else {
                    ensToResolve = rawRecipient
                }
            } else {
                guard rawRecipient.count <= 64 else {
                    problem = Problem(field: .to, message: "Enter a valid 0x Ethereum address or .eth name."); return
                }
                switch ShieldedEIP55.validate(rawRecipient) {
                case .valid(let c): normalizedRecipient = c
                case .invalidChecksum: problem = Problem(field: .to, message: ShieldedWalletProblem.invalidChecksum.message); return
                case .invalidFormat: problem = Problem(field: .to, message: "Enter a valid 0x Ethereum address or .eth name."); return
                }
            }
        } else if kind == .send { normalizedRecipient = rawRecipient }

        let broadcast: ShieldedBroadcastOptions
        if kind == .deposit || broadcastMode == .selfEoa {
            broadcast = .selfEoa
        } else if broadcastMode == .publicBroadcaster {
            guard let tokenAddr = token.address else { problem = Problem(field: .broadcast, message: "Choose a shielded ERC-20 token for gasless broadcast."); return }
            let url = wallet.configuredBroadcasterURL.trimmingCharacters(in: .whitespacesAndNewlines), bAddr = wallet.configuredBroadcasterAddress.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !url.isEmpty, !bAddr.isEmpty else { problem = Problem(field: .broadcast, message: "Configure a pinned broadcaster in Privacy & Nodes first."); return }
            guard case .amount(let feeU) = ShieldedAmount.parse(broadcasterFee, decimals: token.decimals), case .amount(let capU) = ShieldedAmount.parse(broadcasterMaxCap, decimals: token.decimals), !feeU.isZero, !capU.isZero else {
                problem = Problem(field: .broadcast, message: "Enter a valid broadcaster fee and max cap."); return
            }
            guard feeU.value <= capU.value else { problem = Problem(field: .broadcast, message: "Broadcaster fee exceeds your max fee cap."); return }
            let fb = wallet.configuredFallbackBroadcasters
            broadcast = ShieldedBroadcastOptions(mode: .publicBroadcaster, broadcaster: ShieldedBroadcasterSpec(url: url, railgunAddress: bAddr, feeToken: tokenAddr, feeAmount: String(feeU.value), maxFeeCap: String(capU.value), fallbackBroadcasters: fb.isEmpty ? nil : fb), relayAdapt7702: nil, retryRecoveryKey: selectedRetryRecoveryKey.isEmpty ? nil : selectedRetryRecoveryKey)
        } else {
            let c = wallet.configured7702Contract.trimmingCharacters(in: .whitespacesAndNewlines), b = wallet.configured7702BuilderRPC.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !c.isEmpty, !b.isEmpty else { problem = Problem(field: .broadcast, message: "Configure the EIP-7702 contract and builder RPC in Privacy & Nodes."); return }
            guard case .valid(let cc) = ShieldedEIP55.validate(c) else { problem = Problem(field: .broadcast, message: "The configured EIP-7702 contract has an invalid address or checksum."); return }
            guard case .amount(let tipU) = ShieldedAmount.parse(tipCapEth, decimals: 18), !tipU.isZero else { problem = Problem(field: .broadcast, message: "Enter a valid max coinbase tip in \(chain.nativeSymbol)."); return }
            broadcast = ShieldedBroadcastOptions(mode: .relayAdapt7702, broadcaster: nil, relayAdapt7702: ShieldedRelayAdapt7702Spec(contract: cc, builderRpc: b, maxCoinbaseTip: String(tipU.value)), retryRecoveryKey: nil)
        }

        let initialRecipient = normalizedRecipient
        let initialEnsName = resolvedEnsName
        let pendingEns = ensToResolve
        quoteSeq += 1
        let seq = quoteSeq
        quotes += 1
        Task {
            defer { quotes -= 1 }
            do {
                var finalRecipient = initialRecipient
                var finalEnsName = initialEnsName
                if let pendingEns {
                    let cc = try await wallet.resolveValidatedEnsAddressOverTor(pendingEns)
                    guard quoteSeq == seq else { return }
                    resolvedEnsPreview = ShieldedEnsPreview(name: pendingEns, address: cc)
                    if adviceReport(for: token, overrideRecipient: cc).requiresExplicitAck && !privacyRiskAck {
                        problem = Problem(field: .to, message: "Resolved \(pendingEns) → \(cc). Review the privacy warning below and confirm before quoting.")
                        return
                    }
                    finalRecipient = cc
                    finalEnsName = pendingEns
                }
                let action = ShieldedWalletAction(kind: kind, token: token.address, amount: units, to: finalRecipient)
                let quote = try await wallet.quote(action, broadcast: broadcast)
                guard quoteSeq == seq else { return }
                guard quote.terms.action.matches(action) else { problem = Problem(field: .action, message: "The quote didn’t match your request. Review again."); return }
                guard review == nil, transactions.isEmpty else { return }
                review = Review(quote: quote, token: token, resolvedEnsName: finalEnsName)
            } catch {
                guard quoteSeq == seq else { return }
                show(error)
            }
        }
    }

    private func confirm(_ review: Review) {
        guard wallet.online, sends == 0, transactions.isEmpty else { return }
        problem = nil; sends += 1
        Task {
            defer { sends -= 1; if sends == 0 { step = nil } }
            do { transactions += try await wallet.send(review.quote) { step = $0 } }
            catch {
                let keepReview = (error is CancellationError)
                    || ((error as? ShieldedWalletProblem)?.message == ShieldedWalletProblem.authenticationCancelled.message)
                if !keepReview { self.review = nil }
                show(error)
            }
        }
    }

    private func show(_ error: any Error) {
        guard let msg = ShieldedWallet.message(for: error) else { return }
        let code = (error as? ShieldedWalletFailure)?.code
        let f: Field = switch code { case "invalid-address": .to; case "invalid-amount", "insufficient-funds": .amount; default: .action }
        let extra = (sends > 0 && code == "network") ? " Sync and check Activity before sending again so you don’t submit twice." : ""
        problem = Problem(field: f, message: msg + extra)
    }
}

private extension ShieldedWalletAction.Kind {
    var title: String { switch self { case .deposit: "Deposit"; case .send: "Send"; case .withdraw: "Withdraw" } }
    func visibility(for mode: ShieldedWalletBroadcastMode, on chain: ShieldedChainId) -> String {
        switch self {
        case .deposit: "Visible on \(chain.displayName): your public address, the token and the amount."
        case .send:
            switch mode {
            case .publicBroadcaster: "Visible on \(chain.displayName): the broadcaster submitted the proof. Your public address is never linked; the amount, token and recipient stay private."
            case .relayAdapt7702: "Visible on \(chain.displayName): a fresh zero-\(chain.nativeSymbol) ephemeral EOA authorized RelayAdapt7702. Your public address is never linked."
            case .selfEoa: "Visible on \(chain.displayName): your public address paid the network fee. The amount, token and recipient stay private."
            }
        case .withdraw:
            switch mode {
            case .publicBroadcaster: "Visible on \(chain.displayName): the recipient, token and amount. The broadcaster paid gas; your own public address is not linked."
            case .relayAdapt7702: "Visible on \(chain.displayName): the recipient, token and amount via a fresh ephemeral EIP-7702 EOA."
            case .selfEoa: "Visible on \(chain.displayName): your public address paid gas, plus the recipient, token and amount."
            }
        }
    }
}

extension ShieldedWalletSendStep {
    var words: String { switch self { case .proving: "Proving…"; case .sending: "Sending…"; case .confirming: "Confirming…" } }
}
