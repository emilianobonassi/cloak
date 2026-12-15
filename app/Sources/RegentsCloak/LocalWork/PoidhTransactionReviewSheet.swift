import CloakChat
import SwiftUI

enum PoidhActionSheetMode: Identifiable, Equatable {
    case createClaim(id: PoidhID, title: String)
    case joinOpenBounty(id: PoidhID, title: String, minContributionWei: String?)
    case withdraw(network: PoidhID.Network, amountEth: String)
    case createBounty(draft: PoidhLocalDraftDTO?)
    case governanceAction(id: PoidhID, title: String, actionTitle: String, summary: String, action: PoidhTxActionRequest)

    var id: String {
        switch self {
        case .createClaim(let bid, _): "claim:\(bid.network.slug):\(bid.number)"
        case .joinOpenBounty(let bid, _, _): "join:\(bid.network.slug):\(bid.number)"
        case .withdraw(let net, _): "withdraw:\(net.slug)"
        case .createBounty(let draft): "create:\(draft?.draftId ?? "new")"
        case .governanceAction(let bid, _, let actionTitle, _, _): "gov:\(bid.network.slug):\(bid.number):\(actionTitle)"
        }
    }

    var sheetTitle: String {
        switch self {
        case .createClaim: "Submit Proof Claim"
        case .joinOpenBounty: "Add ETH to Open Bounty"
        case .withdraw: "Withdraw Pending ETH"
        case .createBounty: "Create POIDH Bounty"
        case .governanceAction(_, _, let actionTitle, _, _): actionTitle
        }
    }

    var sheetSubtitle: String {
        switch self {
        case .createClaim(let bid, let title): "\(bid.label) · \(title)"
        case .joinOpenBounty(let bid, let title, _): "\(bid.label) · \(title)"
        case .withdraw(let net, let amount): "\(net.name) · \(amount) available"
        case .createBounty(let draft): draft == nil ? "Private local draft or on-chain publish" : "Editing local draft"
        case .governanceAction(let bid, let title, _, _, _): "\(bid.label) · \(title)"
        }
    }
}

struct PoidhTransactionReviewSheet: View {
    @Bindable var store: PoidhStore
    let mode: PoidhActionSheetMode
    let policy: PoidhPolicyContext
    let connection: WorkReadConnection
    let readLiveContext: @MainActor () -> PoidhLiveAuthContext
    @Environment(\.dismiss) private var dismiss

    @State private var claimTitle = ""
    @State private var claimDescription = ""
    @State private var proofURL = ""
    @State private var contributionEth = ""
    @State private var bountyNetwork: PoidhID.Network = .base
    @State private var isOpenBounty = true
    @State private var bountyTitle = ""
    @State private var bountyDescription = ""
    @State private var bountyRewardEth = ""
    @State private var editingDraftID: String?
    @State private var draftSavedMessage: String?
    @State private var submittedOp: PoidhOpRecordDTO?

    private var busy: Bool {
        store.preparingTx || store.executingTx || store.loadingWallet
    }

    private var hasWallet: Bool {
        store.walletStatus?.configured == true
    }

    private var parsedJoinWei: String? {
        Ether.wei(eth: contributionEth.trimmingCharacters(in: .whitespacesAndNewlines))
    }

    private var parsedBountyWei: String? {
        Ether.wei(eth: bountyRewardEth.trimmingCharacters(in: .whitespacesAndNewlines))
    }

    private var canSaveDraft: Bool {
        guard case .createBounty = mode, !busy else { return false }
        let title = bountyTitle.trimmingCharacters(in: .whitespacesAndNewlines)
        let desc = bountyDescription.trimmingCharacters(in: .whitespacesAndNewlines)
        return !title.isEmpty && !desc.isEmpty && parsedBountyWei != nil
    }

    private var canPrepare: Bool {
        guard hasWallet, connection.canRead, !busy else { return false }
        switch mode {
        case .createClaim:
            let title = claimTitle.trimmingCharacters(in: .whitespacesAndNewlines)
            let desc = claimDescription.trimmingCharacters(in: .whitespacesAndNewlines)
            let url = proofURL.trimmingCharacters(in: .whitespacesAndNewlines)
            return !title.isEmpty && !desc.isEmpty && !url.isEmpty
        case .joinOpenBounty:
            return parsedJoinWei != nil
        case .withdraw, .governanceAction:
            return true
        case .createBounty:
            return canSaveDraft
        }
    }

    var body: some View {
        ActionSheetChrome(
            title: store.preparedOp != nil ? "Review & Sign Transaction" : mode.sheetTitle,
            subtitle: mode.sheetSubtitle,
            symbol: store.preparedOp != nil ? "checkmark.shield" : "signature",
            width: 560,
            height: 520,
            onDismissRequest: { if !busy { closeSheet() } }
        ) {
            Form {
                if let err = store.txError {
                    Section {
                        InlineNoticeBanner(err, tone: .attention)
                    }
                }
                if let err = store.walletError {
                    Section {
                        InlineNoticeBanner(err, tone: .attention)
                    }
                }
                if let done = submittedOp {
                    submittedContent(done)
                } else if let prepared = store.preparedOp {
                    reviewContent(prepared)
                } else {
                    composeContent
                }
            }
            .formStyle(.grouped)
            .scrollContentBackground(.hidden)
            .textSelection(.enabled)
        } footer: {
            footerContent
        }
        .modalEditingGuard(busy || store.preparedOp != nil)
        .onAppear {
            store.clearPreparedTransaction()
            submittedOp = nil
            draftSavedMessage = nil
            if case .createBounty(let draft) = mode, let draft {
                editingDraftID = draft.draftId
                bountyNetwork = PoidhID.Network.allCases.first { $0.rpcKey == draft.network.lowercased() } ?? .base
                isOpenBounty = draft.isOpen
                bountyTitle = draft.name
                bountyDescription = draft.description
                bountyRewardEth = Ether.exact(wei: draft.amountWei) ?? ""
            }
        }
        .onDisappear {
            store.clearPreparedTransaction()
        }
    }

    @ViewBuilder
    private var composeContent: some View {
        if !hasWallet {
            Section("POIDH Work Wallet") {
                Text("Create an isolated EOA wallet on this Mac before preparing POIDH v3 transactions. It backs up inside your encrypted .cloakvault recovery file.")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                HStack {
                    Spacer()
                    Button(store.loadingWallet ? "Creating…" : "Create POIDH Wallet") {
                        Task { await store.createWallet(policy: policy) }
                    }
                    .buttonStyle(.cloakProminent)
                    .disabled(busy)
                    .fixedSize()
                }
            }
        } else {
            if let addr = store.walletStatus?.walletAddress {
                Section("Signing Wallet") {
                    HStack(spacing: 8) {
                        Text(addr)
                            .font(.caption.monospaced())
                            .textSelection(.enabled)
                            .environment(\.layoutDirection, .leftToRight)
                        Spacer(minLength: 8)
                        CopyButton("Copy POIDH wallet address", side: 20, text: addr)
                    }
                }
            }
            switch mode {
            case .createClaim:
                Section("Claim Details") {
                    TextField("Claim title", text: $claimTitle, prompt: Text("Short summary of your proof"))
                        .textFieldStyle(.roundedBorder)
                    TextField("Description", text: $claimDescription, prompt: Text("Describe your proof clearly"), axis: .vertical)
                        .lineLimit(3...6)
                        .textFieldStyle(.roundedBorder)
                    TextField("Proof link (https:// or ipfs://)", text: $proofURL, prompt: Text("https://… or ipfs://<CID>"))
                        .textFieldStyle(.roundedBorder)
                        .environment(\.layoutDirection, .leftToRight)
                }
                Section {
                    InlineNoticeBanner(
                        "Cloak scans your claim text and link against private terms, PII, and secrets locally before simulating on chain. Scrub EXIF metadata on image files first.",
                        tone: .working
                    )
                }
            case .joinOpenBounty(_, _, let minWei):
                Section("ETH Contribution") {
                    TextField("Amount in ETH", text: $contributionEth, prompt: Text("e.g. 0.01"))
                        .textFieldStyle(.roundedBorder)
                        .environment(\.layoutDirection, .leftToRight)
                    if let minWei, let minEth = Ether.exact(wei: minWei) {
                        Text("On-chain minimum contribution: \(PoidhBounty.groupedETH(minEth)) ETH")
                            .font(.caption)
                            .monospacedDigit()
                            .foregroundStyle(.secondary)
                    }
                    if !contributionEth.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && parsedJoinWei == nil {
                        Text("Enter a positive ETH amount with up to 18 decimal places.")
                            .font(.caption)
                            .foregroundStyle(.orange)
                    }
                }
                Section {
                    InlineNoticeBanner(
                        "Your ETH joins the open bounty pool on POIDH v3. You can withdraw before a vote starts, or vote with your contribution weight.",
                        tone: .working
                    )
                }
            case .withdraw(let network, let amountEth):
                Section("Pull-Payment Withdrawal") {
                    LabeledContent("Network", value: network.name)
                    LabeledContent("Available", value: amountEth)
                        .monospacedDigit()
                }
                Section {
                    InlineNoticeBanner(
                        "Calls withdraw() on the POIDH v3 contract so your pending ETH returns to your POIDH Work Wallet.",
                        tone: .working
                    )
                }
            case .createBounty:
                Section("Bounty Details") {
                    Picker("Network", selection: $bountyNetwork) {
                        ForEach(PoidhID.Network.allCases) { Text($0.name).tag($0) }
                    }
                    Toggle("Open multiplayer funding (uses contributor voting)", isOn: $isOpenBounty)
                    TextField("Bounty title", text: $bountyTitle, prompt: Text("Clear one-line proof request"))
                        .textFieldStyle(.roundedBorder)
                    TextField("Requirements", text: $bountyDescription, prompt: Text("Describe exactly what counts as valid proof"), axis: .vertical)
                        .lineLimit(3...6)
                        .textFieldStyle(.roundedBorder)
                    TextField("Initial reward in ETH", text: $bountyRewardEth, prompt: Text("e.g. 0.05"))
                        .textFieldStyle(.roundedBorder)
                        .environment(\.layoutDirection, .leftToRight)
                    if !bountyRewardEth.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && parsedBountyWei == nil {
                        Text("Enter a positive ETH amount with up to 18 decimal places.")
                            .font(.caption)
                            .foregroundStyle(.orange)
                    }
                }
                if let draftSavedMessage {
                    Section { InlineNoticeBanner(draftSavedMessage, tone: .ready) }
                }
                Section {
                    InlineNoticeBanner(
                        "Save privately on this Mac (0600, zero network traffic) or prepare to simulate and publish on chain after disclosure scanning and Touch ID.",
                        tone: .working
                    )
                }
            case .governanceAction(_, _, _, let summary, _):
                Section("Action Overview") {
                    Text(verbatim: summary)
                        .font(.callout)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Section {
                    InlineNoticeBanner(
                        "Cloak verifies live on-chain preconditions and simulates this transaction before asking for Touch ID.",
                        tone: .working
                    )
                }
            }
        }
    }

    @ViewBuilder
    private func reviewContent(_ op: PoidhOpRecordDTO) -> some View {
        Section {
            VStack(alignment: .leading, spacing: 8) {
                TMFlowLayout(spacing: 6) {
                    StatusPill("Simulated · Passed", .ready, symbol: "checkmark.shield").fixedSize()
                    StatusPill(op.verifiedViaTor ? "Tor" : "Direct HTTPS", .working).fixedSize()
                    StatusPill(op.network.capitalized, .working).fixedSize()
                }
                ForEach(Array(op.summaryLines.enumerated()), id: \.offset) { _, line in
                    Text(verbatim: line)
                        .font(.callout)
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                }
            }
        } header: {
            Text("Summary")
        }

        Section("Transaction Details") {
            LabeledContent("Action", value: op.actionLabel)
            LabeledContent("Network", value: "\(op.network.capitalized) (chain \(op.chainId))").monospacedDigit()
            LabeledContent("ETH Value", value: op.valueEth).monospacedDigit()
            LabeledContent("Estimated Max Fee", value: op.estimatedMaxFeeEth).monospacedDigit()
            LabeledContent("Gas Limit / Nonce", value: "\(op.gasLimit.formatted()) · #\(op.nonce.formatted())").monospacedDigit()
            copyableRow("POIDH v3 Contract", value: op.contractAddress, secondary: false)
            copyableRow("Reviewed Intent Hash", value: op.reviewedIntentHash, secondary: true)
        }

        Section {
            InlineNoticeBanner(
                "Touch ID or your Mac password is required to sign. Once broadcast, on-chain transactions cannot be reversed.",
                tone: .attention
            )
        }
    }

    @ViewBuilder
    private func submittedContent(_ op: PoidhOpRecordDTO) -> some View {
        let liveOp = store.ops.first(where: { $0.opId == op.opId }) ?? op
        Section("Transaction Broadcast") {
            TMFlowLayout(spacing: 6) {
                StatusPill(liveOp.status.label, statusTone(liveOp.status)).fixedSize()
                Text(liveOp.network.capitalized)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            if let txHash = liveOp.txHash {
                copyableRow("Transaction Hash", value: txHash, secondary: false)
            }
            if let block = liveOp.blockNumber {
                LabeledContent("Confirmed Block", value: block.formatted())
                    .monospacedDigit()
            }
            if let err = liveOp.lastError {
                Text(verbatim: err)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
            }
            if liveOp.status.needsReconciliation {
                HStack {
                    Spacer()
                    Button(store.reconcilingOpIDs.contains(liveOp.opId) ? "Checking…" : "Refresh Status") {
                        Task { await store.reconcileOp(liveOp.opId, policy: readLiveContext().policy) }
                    }
                    .disabled(store.reconcilingOpIDs.contains(liveOp.opId))
                    .fixedSize()
                }
            }
        }
    }

    @ViewBuilder
    private var footerContent: some View {
        if busy {
            ProgressView().controlSize(.small)
        }
        Spacer(minLength: 8)
        if submittedOp != nil {
            Button("Done") { closeSheet() }
                .buttonStyle(.cloakProminent)
                .keyboardShortcut(.defaultAction)
                .fixedSize()
        } else if let prepared = store.preparedOp {
            Button("Back") { store.clearPreparedTransaction() }
                .disabled(busy)
                .fixedSize()
            Button("Cancel") { closeSheet() }
                .keyboardShortcut(.cancelAction)
                .disabled(busy)
                .fixedSize()
            Button(store.executingTx ? "Signing…" : "Approve & Sign") {
                Task {
                    let live = readLiveContext()
                    if let result = await store.executePreparedTransaction(
                        prepared,
                        policy: live.policy,
                        policyProvider: readLiveContext
                    ) {
                        submittedOp = result
                    }
                }
            }
            .buttonStyle(.cloakProminent)
            .keyboardShortcut(.defaultAction)
            .disabled(busy)
            .fixedSize()
        } else {
            if case .createBounty = mode {
                Button("Save Private Draft") {
                    guard let wei = parsedBountyWei else { return }
                    Task {
                        if let saved = await store.saveDraft(
                            draftID: editingDraftID,
                            network: bountyNetwork,
                            isOpen: isOpenBounty,
                            name: bountyTitle,
                            description: bountyDescription,
                            amountWei: wei,
                            policy: policy
                        ) {
                            editingDraftID = saved.draftId
                            draftSavedMessage = "Saved private local draft on this Mac."
                        }
                    }
                }
                .disabled(!canSaveDraft)
                .fixedSize()
            }
            Button("Cancel") { closeSheet() }
                .keyboardShortcut(.cancelAction)
                .disabled(busy)
                .fixedSize()
            Button(store.preparingTx ? "Simulating…" : "Prepare & Simulate") {
                prepareCurrentAction()
            }
            .buttonStyle(.cloakProminent)
            .keyboardShortcut(.defaultAction)
            .disabled(!canPrepare)
            .fixedSize()
        }
    }

    private func prepareCurrentAction() {
        let action: PoidhTxActionRequest
        switch mode {
        case .createClaim(let id, _):
            action = .createClaim(
                bountyUrl: id.url.absoluteString,
                name: claimTitle,
                description: claimDescription,
                proofUrl: proofURL
            )
        case .joinOpenBounty(let id, _, _):
            guard let wei = parsedJoinWei else { return }
            action = .joinOpenBounty(bountyUrl: id.url.absoluteString, amountWei: wei)
        case .withdraw(let network, _):
            action = .withdraw(network: network)
        case .createBounty:
            guard let wei = parsedBountyWei else { return }
            action = isOpenBounty
                ? .createOpenBounty(network: bountyNetwork, name: bountyTitle, description: bountyDescription, amountWei: wei)
                : .createSoloBounty(network: bountyNetwork, name: bountyTitle, description: bountyDescription, amountWei: wei)
        case .governanceAction(_, _, _, _, let govAction):
            action = govAction
        }
        Task {
            let live = readLiveContext()
            _ = await store.prepareTransaction(action, policy: live.policy, policyProvider: readLiveContext)
        }
    }

    private func copyableRow(_ title: String, value: String, secondary: Bool) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack {
                Text(title).font(.caption).foregroundStyle(.secondary)
                Spacer()
                CopyButton("Copy \(title.lowercased())", side: 18, text: value)
            }
            Text(value)
                .font((secondary ? Font.caption2 : Font.caption).monospaced())
                .foregroundStyle(secondary ? .secondary : .primary)
                .textSelection(.enabled)
                .environment(\.layoutDirection, .leftToRight)
        }
    }

    private func closeSheet() {
        store.clearPreparedTransaction()
        dismiss()
    }

    private func statusTone(_ status: PoidhOpStatusDTO) -> Tone {
        switch status {
        case .confirmed: .ready
        case .reverted, .failedPreSend: .blocked
        case .dispatching, .submitted: .working
        case .prepared: .attention
        }
    }
}
