import CloakChat
import CloakControl
import SwiftUI

/// Pinned attention banners for interrupted IMD payments and pending agent proposals.
struct IMDPinnedPaidBanner: View {
    let store: IMDStore
    let onLoadProposal: (IMDRequestProposal) -> Void

    var body: some View {
        if store.hasUncertainOrders {
            Section {
                AdaptiveSplitRow(minSpacer: nil) {
                    Label {
                        Text(
                            "Interrupted IMD payment awaiting confirmation. "
                                + "Reconcile before retrying or changing Permit2."
                        )
                        .fixedSize(horizontal: false, vertical: true)
                    } icon: {
                        Image(systemName: "exclamationmark.triangle.fill")
                    }
                    .foregroundStyle(.orange)
                } trailing: {
                    if let first = store.uncertainOrders.first {
                        Button("Reconcile") { store.reconcileOrder(first.operationId) }
                            .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                            .disabled(store.paidBusy || !store.available)
                    }
                }
            }
        }
        if !store.pendingProposals.isEmpty {
            Section {
                ForEach(store.pendingProposals.prefix(5)) { prop in
                    AdaptiveSplitRow(leadingMinWidth: 180) {
                        VStack(alignment: .leading, spacing: 3) {
                            Text(verbatim: "Agent proposal · \(prop.outputKind)")
                                .font(.callout.weight(.medium))
                            Text(verbatim: prop.brief)
                                .font(.caption).foregroundStyle(.secondary)
                                .lineLimit(2).fixedSize(horizontal: false, vertical: true)
                        }
                    } trailing: {
                        HStack(spacing: 6) {
                            Button("Review") { onLoadProposal(prop) }
                                .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                            Button("Dismiss") { store.dismissProposal(prop.proposalId) }
                                .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                                .disabled(store.paidBusy)
                        }
                    }
                }
            } header: {
                Text(verbatim: "Pending agent proposals (\(store.pendingProposals.count.formatted()))")
                    .monospacedDigit()
            }
        }
    }
}

/// Native macOS paid checkout steps (Preflight -> Quote -> Touch ID Review & Submit) inside Request tab.
struct IMDPaidCheckoutSection: View {
    let store: IMDStore
    let settings: AppSettings
    let outputKind: String
    let brief: String
    let publicSourceURL: String
    @Binding var goalSteps: UInt32
    @Binding var mainnetOptIn: Bool
    let rpcURL: String
    let now: Date
    @Environment(\.layoutDirection) private var layoutDirection

    var body: some View {
        if outputKind == "research_goal" {
            Section("Bounded research goal limits (v1)") {
                Stepper(value: $goalSteps, in: 1...8) {
                    Text(verbatim: "Max research steps: \(goalSteps) (ceiling: 8)")
                        .monospacedDigit()
                }
                Text(
                    "Research-only goals only. Purchased child jobs, schedules, "
                        + "and deployments are disabled in Cloak v1."
                )
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
        }
        if let check = store.draftCheck, check.disclosureScan.passed {
            Section("Paid checkout with Cloak IMD wallet") {
                if store.walletStatus?.configured != true {
                    AdaptiveSplitRow(minSpacer: nil) {
                        Text(
                            "Create a dedicated IMD Ethereum wallet in Wallet & Settings "
                                + "to quote and pay directly inside Cloak."
                        )
                            .font(.callout).foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    } trailing: {
                        Button("Open Wallet & Settings") { store.section = .settings }
                            .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                    }
                } else {
                    Toggle("Confirm Ethereum Mainnet (eip155:1) IMD spend", isOn: $mainnetOptIn)
                        .fixedSize(horizontal: false, vertical: true)
                    AdaptiveSplitRow(minSpacer: nil) {
                        Button(store.paidBusy ? "Checking…" : "Check Preflight") {
                            store.runRemotePreflight(
                                outputKind: outputKind,
                                brief: brief,
                                publicSourceURL: publicSourceURL,
                                requestedGoalSteps: outputKind == "research_goal" ? goalSteps : nil,
                                settings: settings
                            )
                        }
                        .buttonStyle(.cloakPush).fixedSize()
                        .disabled(store.paidBusy || !store.available)
                    } trailing: {
                        if let pre = store.preflight, pre.blockers.isEmpty {
                            Button(store.paidBusy ? "Quoting…" : "Request Quote") {
                                store.requestPaidQuote(
                                    outputKind: outputKind,
                                    brief: brief,
                                    publicSourceURL: publicSourceURL,
                                    requestedGoalSteps: pre.effectiveMaxSteps ?? goalSteps,
                                    mainnetOptIn: mainnetOptIn
                                )
                            }
                            .buttonStyle(.cloakProminent).fixedSize()
                            .disabled(store.paidBusy || !store.available || !mainnetOptIn)
                        }
                    }
                    if let pre = store.preflight {
                        preflightSummaryView(pre)
                    }
                    if let quote = store.preparedQuote {
                        quoteReviewCard(quote)
                    }
                }
                if let err = store.paidError {
                    Label {
                        Text(verbatim: err).fixedSize(horizontal: false, vertical: true)
                    } icon: { Image(systemName: "exclamationmark.triangle") }
                    .font(.caption).foregroundStyle(.red)
                }
                if let note = store.paidNotice {
                    Label {
                        Text(verbatim: note).fixedSize(horizontal: false, vertical: true)
                    } icon: { Image(systemName: "checkmark.circle") }
                    .font(.caption).foregroundStyle(.green)
                }
            }
        }
    }

    @ViewBuilder
    private func preflightSummaryView(_ pre: IMDRemotePreflightResult) -> some View {
        StatusPill(
            pre.blockers.isEmpty ? "Preflight ready" : "Preflight blocked (\(pre.blockers.count))",
            pre.blockers.isEmpty ? .ready : .blocked
        )
        if let summary = pre.planSummary, !summary.isEmpty {
            Text(verbatim: summary).font(.callout).fixedSize(horizontal: false, vertical: true)
        }
        if let maxSteps = pre.effectiveMaxSteps {
            Text(verbatim: "Effective max steps: \(maxSteps)").font(.caption.monospacedDigit())
                .foregroundStyle(.secondary)
        }
        ForEach(Array(pre.blockers.enumerated()), id: \.offset) { _, blocker in
            Text(verbatim: "• Blocker: \(blocker)").font(.caption).foregroundStyle(.red)
                .fixedSize(horizontal: false, vertical: true)
        }
        ForEach(Array(pre.suggestions.prefix(5).enumerated()), id: \.offset) { _, sug in
            Text(verbatim: "• \(sug)").font(.caption).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    @ViewBuilder
    private func quoteReviewCard(_ quote: IMDPreparedQuote) -> some View {
        let exp = Date(timeIntervalSince1970: TimeInterval(quote.review.expiresAt))
        let expired = exp <= now
        VStack(alignment: .leading, spacing: 6) {
            AdaptiveSplitRow(minSpacer: nil) {
                Text(expired ? "Quote expired" : "Exact quote ready for Touch ID")
                    .font(.callout.weight(.semibold))
            } trailing: {
                StatusPill(
                    expired ? "Expired" : imdFormatAtomicDisplay(quote.review.amountAtomic),
                    expired ? .blocked : .working
                )
            }
            Text(verbatim: "Order \(quote.orderId) · \(quote.review.action) · Chain \(quote.review.chainId)")
                .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
            HStack(spacing: 6) {
                Text(verbatim: "Pay to: \(quote.review.payTo)")
                    .font(.caption.monospaced()).lineLimit(1).truncationMode(.middle)
                    .environment(\.layoutDirection, .leftToRight)
                Spacer(minLength: 4)
                CopyButton("Copy pay-to address", side: 20, text: quote.review.payTo)
            }
            let expLabel = exp.formatted(date: .abbreviated, time: .standard)
            Text(verbatim: "\(expired ? "Expired" : "Expires") \(expLabel) · Hash \(quote.reviewedPayloadHash.prefix(14))…")
                .font(.caption2.monospacedDigit()).foregroundStyle(expired ? .red : .secondary)
                .environment(\.layoutDirection, layoutDirection)
            if expired {
                Text("This quote has expired. Request a fresh quote before paying.")
                    .font(.caption).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
            }
            HStack {
                Spacer()
                Button(store.paidBusy ? "Authorizing…" : "Approve & Pay with Touch ID") {
                    store.approveAndSubmitQuote(mainnetOptIn: mainnetOptIn, rpcURL: rpcURL)
                }
                .buttonStyle(.cloakProminent).fixedSize()
                .disabled(store.paidBusy || !store.available || !mainnetOptIn || expired)
                .accessibilityIdentifier("cloak.imd.approveAndPay")
            }
        }
        .padding(.vertical, 4)
    }
}

/// 6-dimension Activity -> Mine order tracking and bearer-less paid-by recovery.
struct IMDMineOrdersSection: View {
    let store: IMDStore
    let canInspect: Bool

    var body: some View {
        Section {
            AdaptiveSplitRow(minSpacer: nil) {
                Text(
                    store.orders.isEmpty
                        ? "No paid IMD orders recorded in Cloak yet."
                        : "\(store.orders.count.formatted()) local IMD order(s)"
                )
                .font(.callout).foregroundStyle(.secondary).monospacedDigit()
            } trailing: {
                Button("Recover Past Orders") { store.recoverOrdersByPayer() }
                    .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                    .disabled(store.paidBusy || !store.available || store.walletStatus?.configured != true)
                    .help("Queries public GET /requests/paid-by/:address after restoring a .cloakvault backup.")
            }
            if let err = store.paidError {
                Label {
                    Text(verbatim: err).fixedSize(horizontal: false, vertical: true)
                } icon: { Image(systemName: "exclamationmark.triangle") }
                .font(.caption).foregroundStyle(.red)
            }
            if let note = store.paidNotice {
                Label {
                    Text(verbatim: note).fixedSize(horizontal: false, vertical: true)
                } icon: { Image(systemName: "checkmark.circle") }
                .font(.caption).foregroundStyle(.green)
            }
            ForEach(store.orders) { ord in
                orderCard(ord)
            }
        } header: {
            Text("My paid orders")
        }
    }

    @ViewBuilder
    private func orderCard(_ ord: IMDOrderStatusSummary) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            AdaptiveSplitRow(minSpacer: nil) {
                Text(verbatim: ord.orderId ?? ord.operationId)
                    .font(.callout.monospaced()).lineLimit(1).truncationMode(.middle)
                    .environment(\.layoutDirection, .leftToRight)
            } trailing: {
                HStack(spacing: 6) {
                    StatusPill(paymentLabel(ord.paymentTrack), paymentTone(ord.paymentTrack))
                    StatusPill(admissionLabel(ord.admissionTrack), admissionTone(ord.admissionTrack))
                }
            }
            let amtLabel = imdFormatAtomicDisplay(ord.amountAtomic)
            Text(verbatim: "\(amtLabel) · Chain \(ord.chainId) · To \(ord.payTo.prefix(10))…")
                .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
            if let tx = ord.paymentTrack.txHash, !tx.isEmpty {
                HStack(spacing: 6) {
                    Text(verbatim: "Tx: \(tx)").font(.caption2.monospaced())
                        .lineLimit(1).truncationMode(.middle)
                        .environment(\.layoutDirection, .leftToRight)
                    Spacer(minLength: 4)
                    CopyButton("Copy transaction hash", side: 18, text: tx)
                }
            }
            if ord.admissionTrack.state == "refusedAfterPayment" {
                let reason = ord.admissionTrack.reason ?? "Admission refused after payment settlement."
                let refund = ord.admissionTrack.refundStatus ?? "Not verified by IMD"
                Text(verbatim: "Refused after payment: \(reason) · Refund: \(refund)")
                    .font(.caption).foregroundStyle(.orange)
                    .fixedSize(horizontal: false, vertical: true)
            } else if let reason = ord.paymentTrack.reason, !reason.isEmpty {
                Text(verbatim: reason).font(.caption).foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack(spacing: 8) {
                if let target = ord.targetRoute {
                    Button("Inspect \(target.title)") { store.show(target) }
                        .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                        .disabled(!canInspect)
                }
                if ord.needsReconcile {
                    Button("Reconcile") { store.reconcileOrder(ord.operationId) }
                        .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                        .disabled(store.paidBusy || !store.available)
                }
            }
        }
        .padding(.vertical, 3)
    }

    private func paymentLabel(_ t: IMDOrderPaymentTrackDTO) -> String {
        switch t.state {
        case "confirmed": "Payment confirmed"
        case "signedPending": "Signed · pending"
        case "uncertain": "Payment uncertain"
        case "refunded": "Refunded"
        case "failed": "Payment failed"
        case "quoted": "Quoted"
        default: t.state
        }
    }

    private func paymentTone(_ t: IMDOrderPaymentTrackDTO) -> Tone {
        switch t.state {
        case "confirmed", "refunded": .ready
        case "signedPending", "quoted": .working
        case "uncertain": .attention
        case "failed": .blocked
        default: .off
        }
    }

    private func admissionLabel(_ t: IMDOrderAdmissionTrackDTO) -> String {
        switch t.state {
        case "accepted": "Accepted"
        case "refusedAfterPayment": "Refused after payment"
        case "expired": "Expired"
        case "pending": "Admission pending"
        default: "Not submitted"
        }
    }

    private func admissionTone(_ t: IMDOrderAdmissionTrackDTO) -> Tone {
        switch t.state {
        case "accepted": .ready
        case "pending": .working
        case "refusedAfterPayment": .attention
        case "expired": .blocked
        default: .off
        }
    }
}

/// Dedicated IMD Ethereum wallet custody, spend caps, and bounded Permit2 controls in Wallet & Settings.
struct IMDWalletSettingsSection: View {
    let store: IMDStore
    @Binding var rpcURL: String
    @Binding var mainnetOptIn: Bool
    @State private var allowedRecipient = ""
    @State private var perRequestIMD = "5"
    @State private var cumulativeIMD = "25"
    @State private var permit2GrantIMD = "10"
    @State private var hydratedPolicy = false

    var body: some View {
        Section("Paid requester wallet (dedicated Ethereum key)") {
            if let ws = store.walletStatus, ws.configured, let addr = ws.address {
                VStack(alignment: .leading, spacing: 4) {
                    HStack {
                        Text("Address").font(.caption).foregroundStyle(.secondary)
                        Spacer()
                        StatusPill(ws.backing.label, ws.backing.degradedFallback ? .attention : .ready)
                        CopyButton("Copy IMD wallet address", side: 20, text: addr)
                    }
                    Text(verbatim: addr).font(.caption.monospaced()).textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                        .environment(\.layoutDirection, .leftToRight)
                    Text(
                        "Backed up in Wallet Recovery (.cloakvault) under IMD Ethereum Wallet. "
                            + "Never shared with watched worker wallets."
                    )
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                AdaptiveSplitRow(minSpacer: nil) {
                    Button(store.walletBusy ? "Reading chain…" : "Refresh On-Chain Balances") {
                        store.refreshOnChainWallet(rpcURL: rpcURL)
                    }
                    .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                    .disabled(store.walletBusy || !store.available)
                } trailing: {
                    if let oc = store.onChainStatus {
                        StatusPill(oc.payerKind.uppercased(), .ready)
                    }
                }
                if let oc = store.onChainStatus {
                    LabeledContent("IMD balance", value: oc.tokenBalanceDisplay).monospacedDigit()
                    LabeledContent("ETH gas balance", value: oc.ethBalanceDisplay).monospacedDigit()
                    LabeledContent("Permit2 allowance", value: oc.permit2AllowanceDisplay).monospacedDigit()
                    if !oc.hasMinimumGas {
                        Text("Low ETH gas (< 0.0005 ETH) — add ETH before sending Permit2 approve or revoke.")
                            .font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                    }
                    if oc.unlimitedAllowanceDetected {
                        Text("Unlimited Permit2 allowance detected on-chain. Use Revoke Permit2 (0) to reset.")
                            .font(.caption).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
                    }
                }
                TextField("Secondary Ethereum RPC URL (optional https://)", text: $rpcURL)
                    .textFieldStyle(.roundedBorder).environment(\.layoutDirection, .leftToRight)
            } else {
                Text(
                    "No dedicated IMD requester wallet yet. "
                        + "Watching workers and checking briefs requires zero wallet keys."
                )
                    .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                Button(store.walletBusy ? "Creating…" : "Create Dedicated IMD Wallet") {
                    store.createDedicatedWallet()
                }
                .buttonStyle(.cloakProminent).fixedSize().disabled(store.walletBusy)
            }
            if let err = store.walletError {
                Label {
                    Text(verbatim: err).fixedSize(horizontal: false, vertical: true)
                } icon: { Image(systemName: "exclamationmark.triangle") }
                .font(.caption).foregroundStyle(.red)
            }
            if let note = store.walletNotice {
                Label {
                    Text(verbatim: note).fixedSize(horizontal: false, vertical: true)
                } icon: { Image(systemName: "checkmark.circle") }
                .font(.caption).foregroundStyle(.green)
            }
        }
        if store.walletStatus?.configured == true {
            Section("IMD spend caps & Permit2 allowance") {
                TextField("Allowed payTo recipient (0x…)", text: $allowedRecipient)
                    .textFieldStyle(.roundedBorder).environment(\.layoutDirection, .leftToRight)
                HStack(spacing: 8) {
                    TextField("Per-request cap (IMD)", text: $perRequestIMD).textFieldStyle(.roundedBorder)
                    TextField("Cumulative cap (IMD)", text: $cumulativeIMD).textFieldStyle(.roundedBorder)
                    Button("Save Caps") { saveCaps() }
                        .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                        .disabled(store.walletBusy)
                }
                Toggle("Allow Ethereum Mainnet Permit2 transaction", isOn: $mainnetOptIn)
                    .fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 8) {
                    TextField("Bounded Permit2 grant (IMD)", text: $permit2GrantIMD)
                        .textFieldStyle(.roundedBorder)
                    Button("Approve Permit2") { approveGrant() }
                        .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                        .disabled(store.walletBusy || !store.available || store.hasUncertainOrders || !mainnetOptIn)
                    Button("Revoke (0)") {
                        store.approvePermit2(amountAtomic: "0", mainnetOptIn: mainnetOptIn, rpcURL: rpcURL)
                    }
                    .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                    .disabled(store.walletBusy || !store.available || store.hasUncertainOrders)
                }
                if store.hasUncertainOrders {
                    Text(
                        "Permit2 allowance changes are locked while an IMD payment is pending or uncertain. "
                            + "Reconcile in Activity → Mine first."
                    )
                        .font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                }
                if let rule = store.journalPolicy?.rules.values.first {
                    let spentStr = imdFormatAtomicDisplay(rule.cumulativeSpentAtomic)
                    let capStr = imdFormatAtomicDisplay(rule.cumulativeCapAtomic)
                    Text(verbatim: "Recorded spend: \(spentStr) / \(capStr) cap")
                    .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                }
            }
            .onAppear { hydrateFromPolicy() }
            .onChange(of: store.journalPolicy) { _, _ in hydrateFromPolicy() }
        }
    }

    private func hydrateFromPolicy() {
        guard !hydratedPolicy, let pol = store.journalPolicy else { return }
        hydratedPolicy = true
        if !pol.allowedRecipients.isEmpty {
            allowedRecipient = pol.allowedRecipients.joined(separator: ", ")
        }
        if let rule = pol.rules.values.first {
            let per = imdFormatAtomicDisplay(rule.perRequestCapAtomic, symbol: "")
            let cum = imdFormatAtomicDisplay(rule.cumulativeCapAtomic, symbol: "")
            perRequestIMD = per.trimmingCharacters(in: .whitespaces)
            cumulativeIMD = cum.trimmingCharacters(in: .whitespaces)
        }
    }

    private func saveCaps() {
        guard let perAtom = imdDecimalToAtomicString(perRequestIMD),
              let cumAtom = imdDecimalToAtomicString(cumulativeIMD)
        else {
            store.setWalletError("Enter valid non-negative IMD cap amounts (up to 18 decimals).")
            return
        }
        store.saveSpendPolicy(
            allowedRecipient: allowedRecipient,
            perRequestCapAtomic: perAtom,
            cumulativeCapAtomic: cumAtom,
            mainnetOptInRequired: true
        )
    }

    private func approveGrant() {
        guard let grantAtom = imdDecimalToAtomicString(permit2GrantIMD), grantAtom != "0" else {
            store.setWalletError("Enter a positive IMD Permit2 allowance amount, or use Revoke (0).")
            return
        }
        store.approvePermit2(amountAtomic: grantAtom, mainnetOptIn: mainnetOptIn, rpcURL: rpcURL)
    }
}
