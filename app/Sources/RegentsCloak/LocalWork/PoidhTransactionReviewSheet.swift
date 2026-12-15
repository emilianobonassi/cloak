import AppKit
import CloakChat
import SwiftUI
import UniformTypeIdentifiers

enum PoidhActionSheetMode: Identifiable, Equatable {
    case createClaim(id: PoidhID, title: String, initialProofURL: String? = nil, initialFilePath: String? = nil)
    case joinOpenBounty(id: PoidhID, title: String, minContributionWei: String?)
    case withdraw(network: PoidhID.Network, amountEth: String)
    case createBounty(draft: PoidhLocalDraftDTO?)
    case governanceAction(id: PoidhID, title: String, actionTitle: String, summary: String, action: PoidhTxActionRequest)
    case reviewProposal(op: PoidhOpRecordDTO)

    var id: String {
        switch self {
        case .createClaim(let bid, _, _, _): "claim:\(bid.network.slug):\(bid.number)"
        case .joinOpenBounty(let bid, _, _): "join:\(bid.network.slug):\(bid.number)"
        case .withdraw(let net, _): "withdraw:\(net.slug)"
        case .createBounty(let draft): "create:\(draft?.draftId ?? "new")"
        case .governanceAction(let bid, _, let actionTitle, _, _): "gov:\(bid.network.slug):\(bid.number):\(actionTitle)"
        case .reviewProposal(let op): "proposal:\(op.opId)"
        }
    }

    var sheetTitle: String {
        switch self {
        case .createClaim: "Submit Proof Claim"
        case .joinOpenBounty: "Add ETH to Open Pool"
        case .withdraw: "Withdraw Pending ETH"
        case .createBounty: "Create POIDH Bounty"
        case .governanceAction(_, _, let actionTitle, _, _): actionTitle
        case .reviewProposal(let op): "Review Agent Proposal · \(op.actionLabel)"
        }
    }

    var sheetSubtitle: String {
        switch self {
        case .createClaim(let bid, let title, _, _): "\(bid.label) · \(title)"
        case .joinOpenBounty(let bid, let title, _): "\(bid.label) · \(title)"
        case .withdraw(let net, let amount): "\(net.name) · \(amount) available"
        case .createBounty(let draft): draft == nil ? "Private local draft or on-chain publish" : "Editing private local draft"
        case .governanceAction(let bid, let title, _, _, _): "\(bid.label) · \(title)"
        case .reviewProposal(let op): "Proposed by \(op.proposedBy ?? "Connected Agent") · \(op.network.capitalized)"
        }
    }

    var targetNetwork: PoidhID.Network? {
        switch self {
        case .createClaim(let bid, _, _, _), .joinOpenBounty(let bid, _, _), .governanceAction(let bid, _, _, _, _):
            bid.network
        case .withdraw(let net, _):
            net
        case .createBounty:
            nil
        case .reviewProposal(let op):
            PoidhID.Network.allCases.first { $0.rpcKey == op.network.lowercased() }
        }
    }
}

struct PoidhTransactionReviewSheet: View {
    @Bindable var store: PoidhStore
    let mode: PoidhActionSheetMode
    let projectID: UUID?
    let policy: PoidhPolicyContext
    let connection: WorkReadConnection
    let readLiveContext: @MainActor () -> PoidhLiveAuthContext
    var onOpenPinningSetup: (() -> Void)? = nil
    @Environment(\.dismiss) private var dismiss

    @State private var claimTitle = ""
    @State private var claimDescription = ""
    @State private var proofURL = ""
    @State private var droppedFilePath: String?
    @State private var droppedPreviewImage: NSImage?
    @State private var dropTargeted = false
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
        store.preparingTx || store.executingTx || store.loadingWallet || store.pinningProof || store.checkingProof
    }

    private var hasWallet: Bool {
        store.walletStatus?.configured == true
    }

    private var livePolicyEpoch: UInt64? {
        AgentHomeStore.shared.livePolicy?.policyEpoch ?? store.walletStatus?.livePolicyEpoch
    }

    private var parsedJoinWei: String? {
        Ether.wei(eth: contributionEth.trimmingCharacters(in: .whitespacesAndNewlines))
    }

    private var parsedBountyWei: String? {
        Ether.wei(eth: bountyRewardEth.trimmingCharacters(in: .whitespacesAndNewlines))
    }

    private var activeEthUsdRate: Double? {
        let net = mode.targetNetwork ?? bountyNetwork
        return store.ethUsdRates[net]?.priceUsd ?? store.primaryEthUsdRate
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
        case .withdraw, .governanceAction, .reviewProposal:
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
            width: 580,
            minWidth: 320,
            height: 560,
            onDismissRequest: { if !busy { closeSheet() } }
        ) {
            Form {
                if let err = store.txError {
                    Section { InlineNoticeBanner(err, tone: .attention) }
                }
                if let err = store.walletError {
                    Section { InlineNoticeBanner(err, tone: .attention) }
                }
                if let err = store.pinningError {
                    Section { InlineNoticeBanner(err, tone: .attention) }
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
            submittedOp = nil
            draftSavedMessage = nil
            store.pinningError = nil
            switch mode {
            case .reviewProposal(let op):
                store.stageExistingPreparedOp(op)
            case .createClaim(_, _, let initialURL, let initialFile):
                store.clearPreparedTransaction()
                if let initialURL, !initialURL.isEmpty { proofURL = initialURL }
                if let initialFile, !initialFile.isEmpty {
                    droppedFilePath = initialFile
                    loadSafePreviewThumbnail(path: initialFile)
                }
            case .createBounty(let draft):
                store.clearPreparedTransaction()
                if let draft {
                    editingDraftID = draft.draftId
                    bountyNetwork = PoidhID.Network.allCases.first { $0.rpcKey == draft.network.lowercased() } ?? .base
                    isOpenBounty = draft.isOpen
                    bountyTitle = draft.name
                    bountyDescription = draft.description
                    bountyRewardEth = Ether.exact(wei: draft.amountWei) ?? ""
                }
            default:
                store.clearPreparedTransaction()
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
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .textSelection(.enabled)
                            .environment(\.layoutDirection, .leftToRight)
                        Spacer(minLength: 8)
                        CopyButton("Copy POIDH wallet address", side: 20, text: addr)
                    }
                }
            }
            switch mode {
            case .createClaim(let bountyID, _, _, _):
                claimProofUploadSection(bountyID: bountyID)
                Section("Claim Details") {
                    TextField("Claim title", text: $claimTitle, prompt: Text("Short summary of your proof"))
                        .textFieldStyle(.roundedBorder)
                    TextField("Description", text: $claimDescription, prompt: Text("Describe how your proof meets every requirement"), axis: .vertical)
                        .lineLimit(3...6)
                        .textFieldStyle(.roundedBorder)
                    TextField("Claim metadata or image link (ipfs:// or https://)", text: $proofURL, prompt: Text("ipfs://<CID> or https://…"))
                        .textFieldStyle(.roundedBorder)
                        .environment(\.layoutDirection, .leftToRight)
                }
                Section {
                    InlineNoticeBanner(
                        "Location and camera EXIF metadata are removed automatically before pinning. Your claim text and link are scanned locally against private terms, PII, and secrets.",
                        tone: .working
                    )
                }
            case .joinOpenBounty(_, _, let minWei):
                Section("ETH Contribution") {
                    TextField("Amount in ETH", text: $contributionEth, prompt: Text("e.g. 0.01"))
                        .textFieldStyle(.roundedBorder)
                        .monospacedDigit()
                        .environment(\.layoutDirection, .leftToRight)
                    if let wei = parsedJoinWei,
                       let usd = PoidhMoney.usdLabel(amountWei: wei, indexedPriceUsd: nil, ethUsdRate: activeEthUsdRate)
                    {
                        Text("≈ \(usd) at live Chainlink ETH/USD")
                            .font(.caption)
                            .monospacedDigit()
                            .foregroundStyle(.secondary)
                    }
                    if let minWei, let minEth = Ether.exact(wei: minWei) {
                        Text("Minimum contribution: \(PoidhBounty.groupedETH(minEth)) ETH")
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
                        "Your ETH joins the open pool on POIDH v3. You can withdraw before voting starts, or vote with your stake weight.",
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
                        "Calls withdraw() on POIDH v3 so your earned ETH transfers to your POIDH Work Wallet.",
                        tone: .working
                    )
                }
            case .createBounty:
                Section("Bounty Details") {
                    Picker("Network", selection: $bountyNetwork) {
                        ForEach(PoidhID.Network.allCases) { Text($0.name).tag($0) }
                    }
                    if bountyNetwork == .base || bountyNetwork == .arbitrum {
                        Text("Low-fee L2 · typically under $0.01 gas.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    } else {
                        Text("Ethereum mainnet gas is higher — Base or Arbitrum is recommended for smaller bounties.")
                            .font(.caption)
                            .foregroundStyle(.orange)
                    }
                    Toggle("Open pool (others can add ETH and vote)", isOn: $isOpenBounty)
                    TextField("Bounty title", text: $bountyTitle, prompt: Text("Clear one-line proof request"))
                        .textFieldStyle(.roundedBorder)
                    TextField("Requirements", text: $bountyDescription, prompt: Text("Describe exactly what counts as valid proof"), axis: .vertical)
                        .lineLimit(3...6)
                        .textFieldStyle(.roundedBorder)
                    TextField("Initial reward in ETH", text: $bountyRewardEth, prompt: Text("e.g. 0.05"))
                        .textFieldStyle(.roundedBorder)
                        .monospacedDigit()
                        .environment(\.layoutDirection, .leftToRight)
                    if let wei = parsedBountyWei,
                       let usd = PoidhMoney.usdLabel(amountWei: wei, indexedPriceUsd: nil, ethUsdRate: activeEthUsdRate)
                    {
                        Text("≈ \(usd) escrowed on \(bountyNetwork.name)")
                            .font(.caption)
                            .monospacedDigit()
                            .foregroundStyle(.secondary)
                    }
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
                        "Save privately on this Mac (0600, zero network traffic) or simulate and publish on chain with Touch ID.",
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
                        "Simulated on chain against live POIDH v3 state before requesting Touch ID.",
                        tone: .working
                    )
                }
            case .reviewProposal:
                EmptyView()
            }
        }
    }

    @ViewBuilder
    private func claimProofUploadSection(bountyID: PoidhID) -> some View {
        Section("Proof Photo or File (Scrub & Pin to IPFS)") {
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 12) {
                    if let img = droppedPreviewImage {
                        Image(nsImage: img)
                            .resizable()
                            .scaledToFill()
                            .frame(width: 64, height: 48)
                            .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
                    } else {
                        ZStack {
                            RoundedRectangle(cornerRadius: 6, style: .continuous)
                                .fill(Color.primary.opacity(0.05))
                            Image(systemName: "photo.badge.plus")
                                .font(.title3)
                                .foregroundStyle(.secondary)
                        }
                        .frame(width: 64, height: 48)
                    }
                    VStack(alignment: .leading, spacing: 3) {
                        Text(droppedFilePath.map { URL(fileURLWithPath: $0).lastPathComponent } ?? "Drop a photo or choose a proof file")
                            .font(.callout.weight(.medium))
                            .lineLimit(1)
                            .truncationMode(.middle)
                        Text(store.pinningStatus?.configured == true
                             ? "EXIF stripped locally · pins image + NFT metadata via \(store.pinningStatus?.endpointDisplay ?? "IPFS")"
                             : "EXIF stripped locally · configure Pinata or local IPFS in Wallet for 1-click pinning")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    Spacer(minLength: 4)
                    Button("Choose…") { pickLocalProofFile(bountyID: bountyID) }
                        .controlSize(.small)
                        .disabled(busy)
                        .fixedSize()
                }
                .padding(10)
                .background(
                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .strokeBorder(
                            dropTargeted ? Color.accentColor : Color.primary.opacity(0.12),
                            style: StrokeStyle(lineWidth: dropTargeted ? 1.5 : 1, dash: [5, 3])
                        )
                )
                .onDrop(of: [.fileURL], isTargeted: $dropTargeted) { providers in
                    handleProofDrop(providers: providers, bountyID: bountyID)
                }

                if let filePath = droppedFilePath {
                    let reviewMatchesFile = store.proofReview?.sourcePath == filePath
                    let reviewedSha: String? = (reviewMatchesFile && store.proofReview?.report.ready == true)
                        ? store.proofReview?.report.originalSha256
                        : nil
                    if reviewMatchesFile, let rep = store.proofReview?.report {
                        TMFlowLayout(spacing: 6) {
                            StatusPill(rep.ready ? "Clean · EXIF stripped" : "Blocked", rep.ready ? .ready : .blocked).fixedSize()
                            if !rep.metadataReport.removedFields.isEmpty {
                                let n = rep.metadataReport.removedFields.count
                                Text(n == 1 ? "1 metadata field removed" : "\(n.formatted()) metadata fields removed")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                        ForEach(Array(rep.blockers.enumerated()), id: \.offset) { _, blocker in
                            Text(verbatim: blocker).font(.caption).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
                        }
                    } else if store.checkingProof {
                        HStack(spacing: 6) {
                            ProgressView().controlSize(.mini)
                            Text("Inspecting file for EXIF/GPS & private data…")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    } else {
                        if let err = store.proofError {
                            Text(verbatim: err)
                                .font(.caption)
                                .foregroundStyle(.red)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        Button("Inspect Proof File Before Pinning") {
                            Task {
                                await store.preflightProofFile(
                                    forID: bountyID,
                                    projectID: projectID,
                                    sourcePath: filePath,
                                    policy: readLiveContext().policy
                                )
                            }
                        }
                        .controlSize(.small)
                        .disabled(busy)
                    }

                    AdaptiveSplitRow(spacing: 8) {
                        if let pinned = store.pinnedArtifact {
                            Label("Pinned ERC-721 metadata: \(pinned.metadataUri)", systemImage: "checkmark.circle.fill")
                                .font(.caption)
                                .foregroundStyle(.green)
                                .lineLimit(1)
                                .truncationMode(.middle)
                        } else if store.pinningStatus?.configured != true {
                            Button("Set up Pinata / Local IPFS…") {
                                closeSheet()
                                onOpenPinningSetup?()
                            }
                            .buttonStyle(.link)
                            .font(.caption)
                        } else if reviewedSha == nil {
                            Text("Pass local privacy & metadata inspection before pinning.")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        } else {
                            Text("Enter title & description below, then pin.")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    } trailing: {
                        if store.pinningStatus?.configured == true {
                            Button(store.pinningProof ? "Pinning…" : "Pin to IPFS & Fill Link") {
                                guard let sha = reviewedSha else { return }
                                Task {
                                    let live = readLiveContext()
                                    if let art = await store.pinReviewedProof(
                                        sourcePath: filePath,
                                        reviewedSha256: sha,
                                        claimName: claimTitle,
                                        claimDescription: claimDescription,
                                        policy: live.policy
                                    ) {
                                        proofURL = art.metadataUri
                                    }
                                }
                            }
                            .buttonStyle(.cloakProminent)
                            .controlSize(.small)
                            .disabled(busy || reviewedSha == nil || claimTitle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || claimDescription.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                            .fixedSize()
                        }
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func reviewContent(_ op: PoidhOpRecordDTO) -> some View {
        let rate = store.ethUsdRates.values.first(where: { $0.network.lowercased() == op.network.lowercased() })?.priceUsd ?? store.primaryEthUsdRate
        let valueUSD = PoidhMoney.usdLabel(amountWei: op.valueWei, indexedPriceUsd: nil, ethUsdRate: rate)
        let feeUSD = PoidhMoney.usdLabel(amountWei: op.estimatedMaxFeeWei, indexedPriceUsd: nil, ethUsdRate: rate)
        let gasWarn = PoidhMoney.gasSanityWarning(valueWei: op.valueWei, estimatedFeeWei: op.estimatedMaxFeeWei, ethUsdRate: rate)

        let liveEpoch = livePolicyEpoch
        let epochDrifted = op.isPolicyEpochDrifted(livePolicyEpoch: liveEpoch)

        if let proposer = op.proposedBy, !proposer.isEmpty {
            Section("Agent Proposal") {
                VStack(alignment: .leading, spacing: 4) {
                    TMFlowLayout(spacing: 6) {
                        StatusPill("Proposed by \(proposer)", .attention, symbol: "sparkles").fixedSize()
                        StatusPill("Unsigned", .off).fixedSize()
                        if let recorded = op.policyEpoch, recorded > 0 {
                            StatusPill("Epoch #\(recorded)", .off).fixedSize()
                        }
                        if let live = liveEpoch, live > 0 {
                            StatusPill("Live #\(live)", epochDrifted ? .blocked : .ready).fixedSize()
                        }
                    }
                    if let rationale = op.proposalRationale, !rationale.isEmpty {
                        Text(verbatim: rationale)
                            .font(.callout)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
        }

        if epochDrifted {
            Section {
                InlineNoticeBanner(
                    "Security posture changed since this proposal was prepared (epoch #\(op.policyEpoch ?? 0) vs live epoch #\(liveEpoch ?? 0)). Dismiss it and ask the agent to prepare a fresh proposal.",
                    tone: .blocked
                )
            }
        }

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

        if op.isExpired {
            Section {
                InlineNoticeBanner(
                    "This prepared quote expired. Dismiss or go back to prepare a fresh quote before signing.",
                    tone: .attention
                )
            }
        }

        if let gasWarn {
            Section {
                InlineNoticeBanner(gasWarn, tone: .attention)
            }
        }

        Section("Transaction Details") {
            LabeledContent("Action", value: op.actionLabel)
            LabeledContent("Network", value: "\(op.network.capitalized) (chain \(op.chainId))").monospacedDigit()
            LabeledContent("ETH Value", value: valueUSD.map { "\(op.valueEth) (\($0))" } ?? op.valueEth).monospacedDigit()
            LabeledContent("Estimated Max Fee", value: feeUSD.map { "\(op.estimatedMaxFeeEth) (\($0))" } ?? op.estimatedMaxFeeEth).monospacedDigit()
            LabeledContent("Gas Limit / Nonce", value: "\(op.gasLimit.formatted()) · #\(op.nonce.formatted())").monospacedDigit()
            copyableRow("POIDH v3 Contract", value: op.contractAddress, secondary: false)
            copyableRow("Reviewed Intent Hash", value: op.reviewedIntentHash, secondary: true)
        }

        Section {
            InlineNoticeBanner(
                "Touch ID or your Mac password is required to sign. On-chain transactions are final once broadcast.",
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
                    Text("Cloak automatically tracks confirmation in the background.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    Spacer()
                    Button(store.reconcilingOpIDs.contains(liveOp.opId) ? "Checking…" : "Check Now") {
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
            if case .reviewProposal = mode {
                Button("Dismiss Proposal", role: .destructive) {
                    Task {
                        await store.dismissPreparedOp(prepared.opId, policy: readLiveContext().policy)
                        closeSheet()
                    }
                }
                .disabled(busy)
                .fixedSize()
            } else {
                Button("Back") { store.clearPreparedTransaction() }
                    .disabled(busy)
                    .fixedSize()
            }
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
            .disabled(busy || prepared.isExpired || prepared.isPolicyEpochDrifted(livePolicyEpoch: livePolicyEpoch))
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

    private func pickLocalProofFile(bountyID: PoidhID) {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        if panel.runModal() == .OK, let url = panel.url {
            attachDroppedProofURL(url, bountyID: bountyID)
        }
    }

    private func handleProofDrop(providers: [NSItemProvider], bountyID: PoidhID) -> Bool {
        guard let provider = providers.first(where: { $0.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) }) else {
            return false
        }
        provider.loadItem(forTypeIdentifier: UTType.fileURL.identifier, options: nil) { item, _ in
            let url: URL? = if let data = item as? Data {
                URL(dataRepresentation: data, relativeTo: nil)
            } else {
                item as? URL
            }
            guard let url, url.isFileURL else { return }
            Task { @MainActor in
                attachDroppedProofURL(url, bountyID: bountyID)
            }
        }
        return true
    }

    private func attachDroppedProofURL(_ url: URL, bountyID: PoidhID) {
        droppedFilePath = url.path
        droppedPreviewImage = nil
        loadSafePreviewThumbnail(path: url.path)
        Task {
            await store.preflightProofFile(forID: bountyID, projectID: projectID, sourcePath: url.path, policy: readLiveContext().policy)
        }
    }

    private func loadSafePreviewThumbnail(path: String) {
        let expectedPath = path
        Task { @MainActor in
            let data: Data? = await Task.detached(priority: .utility) {
                let fm = FileManager.default
                guard let attrs = try? fm.attributesOfItem(atPath: expectedPath),
                      let ftype = attrs[.type] as? FileAttributeType,
                      ftype == .typeRegular,
                      let size = attrs[.size] as? NSNumber,
                      size.intValue > 0, size.intValue <= 25 * 1024 * 1024 else {
                    return nil
                }
                return try? Data(contentsOf: URL(fileURLWithPath: expectedPath), options: .mappedIfSafe)
            }.value
            if droppedFilePath == expectedPath, let data {
                droppedPreviewImage = NSImage(data: data)
            }
        }
    }

    private func prepareCurrentAction() {
        let action: PoidhTxActionRequest
        switch mode {
        case .createClaim(let id, _, _, _):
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
        case .reviewProposal:
            return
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
                .lineLimit(3)
                .truncationMode(.middle)
                .fixedSize(horizontal: false, vertical: true)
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
