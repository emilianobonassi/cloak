import AppKit
import CloakChat
import CloakSupervisor
import SwiftUI

private enum ZamaWorkspaceSheet: Identifiable {
    case send(ZamaCuratedAssetDTO)
    case receive
    case makeConfidential(ZamaCuratedAssetDTO)
    case convertToPublic(ZamaCuratedAssetDTO)
    case grantAgentBalance
    case relayerKey
    case accountSetup
    case reviewAndApprove
    case externalURL(URL)

    var id: String {
        switch self {
        case .send(let a): "send:\(a.id)"
        case .receive: "receive"
        case .makeConfidential(let a): "wrap:\(a.id)"
        case .convertToPublic(let a): "unwrap:\(a.id)"
        case .grantAgentBalance: "grantAgentBalance"
        case .relayerKey: "relayerKey"
        case .accountSetup: "accountSetup"
        case .reviewAndApprove: "reviewAndApprove"
        case .externalURL(let url): "external:\(url.absoluteString)"
        }
    }
}

struct ZamaWorkspaceView: View {
    private static let releasesURL = URL(string: "https://github.com/regents-ai/cloak/releases")!
    private static let docsURL = URL(string: "https://docs.zama.org/protocol/protocol-apps/confidential-tokens/confidential-wrapper")!

    @Bindable var wallet: ZamaWallet = .shared
    @State private var selectedTab: ZamaWorkspaceTab = .assets
    @State private var activeSheet: ZamaWorkspaceSheet?

    @State private var recipientInput = ""
    @State private var amountInput = ""
    @State private var labelInput = ""
    @State private var wrapperInput = ""
    @State private var relayerKeyInput = ""
    @State private var accountAddressInput = ""
    @State private var expandedTechnicalAssetIDs: Set<String> = []

    private static func isValidNonZeroAddress(_ raw: String) -> Bool {
        let s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return s.hasPrefix("0x")
            && s.count == 42
            && s.dropFirst(2).allSatisfy { $0.isASCII && $0.isHexDigit }
            && s.dropFirst(2).contains(where: { $0 != "0" })
    }

    private static func formatUnixExpiry(_ unix: Int64) -> String {
        Date(timeIntervalSince1970: TimeInterval(unix)).formatted(date: .abbreviated, time: .shortened)
    }

    private static func formatISOExpiry(_ iso: String) -> String {
        if let date = ISO8601DateFormatter().date(from: iso) {
            return date.formatted(date: .abbreviated, time: .shortened)
        }
        return iso
    }

    var body: some View {
        let pack = Launch.supervisor.manifest.pack(.zama)
        let packState = Launch.supervisor.runtimePacks.state(for: .zama)
        let busyNote = wallet.torBootstrapping ? "Starting isolated Tor circuit…" : nil

        Form {
            headerSection

            if !wallet.liveAllowed, let reason = wallet.transportDecision.reasonMessage {
                Section {
                    InlineNoticeBanner(
                        text: reason,
                        title: bannerTitle(for: wallet.transportDecision),
                        tone: wallet.transportDecision == .blockedTorUnavailable ? .attention : .off,
                        symbol: wallet.transportDecision == .blockedAnonLinkable ? "theatermasks" : "lock.fill"
                    ) {
                        if wallet.transportDecision == .blockedTorUnavailable {
                            Button(wallet.torBootstrapping ? "Starting…" : "Start Tor") {
                                Task { await wallet.startTorIfNeeded() }
                            }
                            .controlSize(.small)
                            .disabled(wallet.busy || wallet.torBootstrapping)
                        } else if wallet.transportDecision == .blockedMainnetRelayerKeyRequired {
                            Button("Set Key…") {
                                relayerKeyInput = ""
                                activeSheet = .relayerKey
                            }
                            .controlSize(.small)
                        } else if wallet.transportDecision == .blockedAnonLinkable
                            || wallet.transportDecision == .blockedLocalOnly
                            || wallet.transportDecision == .blockedOffline {
                            Button("Connection Settings") {
                                ArrivalCueStore.shared.pulse(.settingsConnections)
                                AppDelegate.current?.showSettings(on: .general)
                            }
                            .controlSize(.small)
                        }
                    }
                }
            }

            if !wallet.hasLocalWorkerRuntime || packState.isBusy {
                Section("Zama Runtime") {
                    RuntimePackInstallCard(
                        title: "Zama confidential tokens runtime",
                        pack: pack,
                        state: packState,
                        fallbackURL: Self.releasesURL,
                        summary: "Install the verified local runtime for encrypted token operations (telemetry off, memory-only balance cache, keys stay in Cloak).",
                        offlineNotice: wallet.transportDecision.reasonMessage
                            ?? "Switch Connections to All modes with Offline Session off to download.",
                        online: wallet.securityProfile == .privateCloud && !wallet.offlineSessionEnforced,
                        busyNote: busyNote,
                        routeLabel: wallet.preferTor ? "over Tor" : "direct HTTPS",
                        errorDetail: wallet.lastError,
                        onStart: { Task { await wallet.installRuntimePack() } },
                        onCancel: { Launch.supervisor.runtimePacks.cancel(.zama) }
                    )
                }
            }

            if let err = wallet.lastError {
                Section { ShieldedWalletProblemText(message: err) }
            }

            if let note = wallet.lastAttentionNotice {
                Section {
                    InlineNoticeBanner(text: note, tone: .attention, symbol: "info.circle.fill") {
                        Button("Dismiss") { wallet.lastAttentionNotice = nil }
                            .controlSize(.small)
                    }
                }
            }

            switch selectedTab {
            case .assets: assetsSections
            case .access: accessSections
            case .activity: activitySections
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .textSelection(.enabled)
        .contentMargins(.top, 8, for: .scrollContent)
        .task { await wallet.refreshStatus() }
        .onChange(of: wallet.network) { _, _ in
            resetDrafts()
            activeSheet = nil
        }
        .onChange(of: wallet.lockGeneration) { _, _ in
            resetDrafts()
            activeSheet = nil
        }
        .onChange(of: wallet.pendingReview != nil) { _, hasReview in
            if hasReview { activeSheet = .reviewAndApprove }
        }
        .sheet(item: $activeSheet, onDismiss: handleSheetDismiss) { sheet in
            sheetBody(for: sheet)
        }
    }

    private func bannerTitle(for decision: ZamaTransportDecision) -> String {
        switch decision {
        case .blockedAnonLinkable: "Off under Anon only"
        case .blockedTorUnavailable: "Tor circuit not running"
        case .blockedMainnetNotAudited: "Sepolia preview only"
        case .blockedMainnetRelayerKeyRequired: "Relayer API key required"
        default: "Network paused"
        }
    }

    private var headerSection: some View {
        Section {
            HStack(alignment: .center, spacing: 10) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Zama").font(.headline)
                    Text("Confidential tokens · Sepolia preview")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                Spacer(minLength: 8)
                if ZamaNetwork.availableNetworks.count > 1 {
                    Picker(
                        "Zama Network",
                        selection: Binding(get: { wallet.network }, set: { wallet.selectNetwork($0) })
                    ) {
                        ForEach(ZamaNetwork.availableNetworks) { net in
                            Text(net.title).tag(net)
                        }
                    }
                    .pickerStyle(.menu)
                    .labelsHidden()
                    .fixedSize()
                    .disabled(wallet.busy || wallet.signing)
                }

                Toggle("Tor", isOn: Binding(get: { wallet.preferTor }, set: { wallet.setPreferTor($0) }))
                    .toggleStyle(.checkbox)
                    .controlSize(.small)
                    .help("Route Zama chain RPC, FHE RPC, and relayer requests over Tor")
                    .disabled(wallet.busy || wallet.signing)

                Button {
                    activeSheet = .externalURL(Self.docsURL)
                } label: {
                    HStack(spacing: 3) {
                        Text("Zama Docs")
                        Image(systemName: "arrow.up.right")
                            .font(.caption2)
                            .accessibilityHidden(true)
                    }
                }
                .controlSize(.small)

                Button("Lock") { wallet.lock() }
                    .controlSize(.small)
            }

            Picker("Zama Section", selection: $selectedTab) {
                ForEach(ZamaWorkspaceTab.allCases) { tab in
                    Text(tabLabel(for: tab)).tag(tab)
                }
            }
            .pickerStyle(.segmented)
            .labelsHidden()

            CaptionNote(
                "Balances and transfer amounts stay encrypted onchain; addresses and transaction activity "
                    + "remain public. Usage telemetry is off."
            )
        }
    }

    @ViewBuilder
    private func smallActionButton(
        _ title: String,
        prominent: Bool = false,
        disabled: Bool = false,
        action: @escaping () -> Void
    ) -> some View {
        if prominent {
            Button(title, action: action)
                .buttonStyle(.cloakProminent)
                .controlSize(.small)
                .disabled(disabled)
        } else {
            Button(title, action: action)
                .controlSize(.small)
                .disabled(disabled)
        }
    }

    private func tabLabel(for tab: ZamaWorkspaceTab) -> String {
        switch tab {
        case .assets:
            let count = wallet.pendingProposals.count
            return count > 0 ? "Assets (\(count) proposed)" : "Assets"
        case .access:
            return "Access"
        case .activity:
            let count = wallet.operations.filter { $0.phase != "complete" && $0.phase != "cancelled" }.count
            return count > 0 ? "Activity (\(count))" : "Activity"
        }
    }

    @ViewBuilder
    private var assetsSections: some View {
        Section("Account") {
            if let addr = wallet.accountAddress {
                LabeledContent("Cloak EVM Account") {
                    HStack(spacing: 8) {
                        ShieldedWalletAddress(address: addr, sensitive: false, copyLabel: "Copy account address")
                        Button("Change…") {
                            accountAddressInput = addr
                            activeSheet = .accountSetup
                        }
                        .controlSize(.small)
                        .disabled(wallet.busy || wallet.signing)
                    }
                }
            } else {
                HStack {
                    Text("No Zama EVM account configured yet.")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                    Spacer()
                    Button("Set Account…") {
                        accountAddressInput = ""
                        activeSheet = .accountSetup
                    }
                    .buttonStyle(.cloakProminent)
                    .controlSize(.small)
                }
            }
        }

        if !wallet.pendingProposals.isEmpty {
            Section("Agent Payment Proposals") {
                ForEach(wallet.pendingProposals) { prop in
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text(verbatim: "Send \(ZamaAmountFormatter.format(atomic: prop.amountAtomic, decimals: 6, symbol: prop.assetSymbol))")
                                .font(.callout.weight(.semibold))
                                .monospacedDigit()
                            Spacer()
                            Text(verbatim: "Prepared by \(prop.proposedBy)")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                        LabeledContent("Recipient") {
                            ShieldedWalletAddress(address: prop.recipient, sensitive: false)
                        }
                        if !prop.rationale.isEmpty {
                            Text(verbatim: prop.rationale)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                        HStack(spacing: 8) {
                            smallActionButton(
                                "Review…",
                                prominent: prop.id == wallet.pendingProposals.first?.id,
                                disabled: !wallet.liveAllowed || !wallet.hasLocalWorkerRuntime || wallet.busy || wallet.signing
                            ) {
                                Task { await wallet.reviewAgentProposal(prop) }
                            }
                            smallActionButton("Dismiss", disabled: wallet.busy || wallet.signing) {
                                Task { await wallet.dismissAgentProposal(prop) }
                            }
                        }
                    }
                    .padding(.vertical, 4)
                }
            }
        }

        Section("Confidential Tokens") {
            let assets = wallet.status?.deployment.curatedAssets ?? []
            if assets.isEmpty {
                Text("No curated confidential tokens are enabled on \(wallet.network.title) yet.")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            } else {
                ForEach(assets) { asset in
                    assetRow(asset)
                }
            }
        }
    }

    @ViewBuilder
    private func assetRow(_ asset: ZamaCuratedAssetDTO) -> some View {
        let verified = wallet.verifiedWrapper(for: asset.underlyingAddress)
        let isValid = verified?.verificationStatus == "verifiedValid"
        let isRevoked = verified?.verificationStatus == "revoked"
        let revealed = verified.flatMap { wallet.revealedBalances[$0.wrapperAddress.lowercased()] }
        let canTransact = wallet.liveAllowed && wallet.hasLocalWorkerRuntime && wallet.accountAddress != nil && isValid && !wallet.busy && !wallet.signing

        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: asset.displayName).font(.callout.weight(.semibold))
                    Text(verbatim: "\(asset.confidentialSymbol) · wraps \(asset.underlyingSymbol) on \(wallet.network.title)")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                Spacer()
                if isRevoked {
                    ShieldedWalletPill(words: "Revoked · Blocked", color: .red)
                } else {
                    Text(isValid ? "Registry verified" : "Not checked yet")
                        .font(.caption)
                        .foregroundStyle(isValid ? .green : .secondary)
                }
            }

            LabeledContent("Confidential Balance") {
                if let revealed {
                    HStack(spacing: 8) {
                        Text(verbatim: ZamaAmountFormatter.format(
                            atomic: revealed.clearAmountAtomic,
                            decimals: asset.decimals,
                            symbol: asset.confidentialSymbol
                        ))
                        .monospacedDigit()
                        .privacySensitive()
                        Button("Hide") { wallet.hideRevealedBalances() }
                            .controlSize(.small)
                    }
                } else {
                    Button("Reveal Balance") {
                        Task { await wallet.revealBalance(for: asset) }
                    }
                    .controlSize(.small)
                    .disabled(!canTransact)
                }
            }

            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: "Amount visibility: You and \(wallet.activeDecryptionGrants().count) authorized viewer(s) can see confidential amounts.")
                Text(verbatim: "Token observers: \(verified?.observerPolicy.summaryText ?? "Unknown (check token onchain)")")
                Text("Public information: addresses and transaction activity")
            }
            .font(.caption)
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)

            HStack(spacing: 8) {
                smallActionButton(
                    "Send",
                    prominent: wallet.accountAddress != nil && wallet.pendingProposals.isEmpty,
                    disabled: !canTransact
                ) {
                    resetDrafts()
                    activeSheet = .send(asset)
                }
                smallActionButton("Receive", disabled: wallet.accountAddress == nil) {
                    activeSheet = .receive
                }
                smallActionButton("Make confidential", disabled: !canTransact) {
                    resetDrafts()
                    activeSheet = .makeConfidential(asset)
                }
                smallActionButton("Convert to public", disabled: !canTransact) {
                    resetDrafts()
                    activeSheet = .convertToPublic(asset)
                }
                Spacer()
                smallActionButton(
                    wallet.busy ? "Checking…" : "Check Token",
                    disabled: !wallet.liveAllowed || !wallet.hasLocalWorkerRuntime || wallet.busy || wallet.signing
                ) {
                    Task { await wallet.verifyWrapper(for: asset) }
                }
            }

            let techExpanded = Binding(
                get: { expandedTechnicalAssetIDs.contains(asset.id) },
                set: { on in
                    if on { expandedTechnicalAssetIDs.insert(asset.id) }
                    else { expandedTechnicalAssetIDs.remove(asset.id) }
                }
            )
            VStack(alignment: .leading, spacing: 6) {
                DisclosureHeader("Technical details", isExpanded: techExpanded, secondaryTitle: true)
                if techExpanded.wrappedValue {
                    LabeledContent("Underlying ERC-20") {
                        ShieldedWalletAddress(address: asset.underlyingAddress, sensitive: false)
                    }
                    if let reg = wallet.status?.deployment.wrapperRegistryAddress {
                        LabeledContent("Official Registry") {
                            ShieldedWalletAddress(address: reg, sensitive: false)
                        }
                    }
                    if let w = verified?.wrapperAddress {
                        LabeledContent("Verified Wrapper") {
                            ShieldedWalletAddress(address: w, sensitive: false)
                        }
                    }
                    if let handle = revealed?.ciphertextHandle {
                        LabeledContent("Ciphertext Handle") {
                            Text(verbatim: handle)
                                .font(.caption2.monospaced())
                                .lineLimit(1)
                                .truncationMode(.middle)
                        }
                    }
                    LabeledContent("Runtime Pack") {
                        Text(verbatim: "anon_funds_zama · telemetry \(wallet.status?.deployment.telemetryMode ?? "off")")
                            .font(.caption.monospaced())
                            .foregroundStyle(.secondary)
                    }
                }
            }
            .font(.caption)
        }
        .padding(.vertical, 4)
    }

    @ViewBuilder
    private var accessSections: some View {
        Section {
            CaptionNote(
                "Who can see or spend? Viewing permissions, spending operators, and token-level observers "
                    + "are shown separately. Onchain grant/revoke transactions require a linked Cloak EVM "
                    + "signer and are never simulated locally."
            )
        }

        Section("People or services I allow to read") {
            let viewers = wallet.activeDecryptionGrants()
            if viewers.isEmpty {
                CaptionNote("Only you can decrypt your confidential balances.")
            } else {
                ForEach(viewers) { grant in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(verbatim: grant.label).font(.callout.weight(.medium))
                        ShieldedWalletAddress(address: grant.delegateAddress, sensitive: false)
                        CaptionNote("Scope: \(grant.scope.displayLabel)")
                    }
                }
            }
            CaptionNote("Onchain delegated-decryption grants and revocations require linking a live Cloak EVM signer.")
        }

        Section("Apps allowed to spend") {
            CaptionNote(
                "Spending authority is separate from viewing authority. A time-limited ERC-7984 operator "
                    + "grant does not enforce an onchain spending cap."
            )
            let spenders = wallet.activeOperatorGrants()
            if spenders.isEmpty {
                CaptionNote("No external apps are authorized to move your confidential tokens.")
            } else {
                ForEach(spenders) { grant in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(verbatim: grant.label).font(.callout.weight(.medium))
                        ShieldedWalletAddress(address: grant.operatorAddress, sensitive: false)
                        CaptionNote("Expires \(Self.formatUnixExpiry(grant.validUntilUnix))")
                    }
                }
            }
            CaptionNote(
                "Granting or revoking an onchain spender requires broadcasting an ERC-7984 setOperator "
                    + "transaction via a linked Cloak EVM signer."
            )
        }

        Section("Token-level observers") {
            CaptionNote(
                "Some wrappers let the wrapper owner appoint observers. Token holders cannot revoke "
                    + "wrapper-owner observers; Cloak reports Unknown whenever an onchain check is unavailable."
            )
            let wrappers = (wallet.status?.journal.verifiedWrappers ?? []).filter { $0.network == wallet.network.rawValue }
            if wrappers.isEmpty {
                LabeledContent("Observer Policy") {
                    CaptionNote("Unknown — check a token wrapper in Assets first.")
                }
            } else {
                ForEach(wrappers) { item in
                    VStack(alignment: .leading, spacing: 2) {
                        ShieldedWalletAddress(address: item.wrapperAddress, sensitive: false)
                        CaptionNote(item.observerPolicy.summaryText)
                        CaptionNote("Managed by wrapper owner (not holder-revocable)", font: .caption2)
                    }
                }
            }
        }

        Section("Connected Agent balance access") {
            CaptionNote(
                "By default, local agents can inspect public policies and prepare payment proposals, but "
                    + "cannot read decrypted balances. Grant temporary per-token disclosure only if needed."
            )
            let grants = wallet.activeAgentBalanceGrants()
            if grants.isEmpty {
                CaptionNote("No agents are authorized to read decrypted Zama balances.")
            } else {
                ForEach(grants) { grant in
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(verbatim: grant.callerLabel).font(.callout.weight(.medium))
                            CaptionNote("Expires \(Self.formatISOExpiry(grant.expiresAt))")
                        }
                        Spacer()
                        smallActionButton("Revoke", disabled: wallet.busy || wallet.signing) {
                            Task {
                                await wallet.manageAgentBalanceGrant(
                                    action: "revoke_agent_balance",
                                    grantId: grant.grantId
                                )
                            }
                        }
                    }
                }
            }
            smallActionButton("Grant agent read access…", disabled: wallet.busy || wallet.signing) {
                resetDrafts()
                activeSheet = .grantAgentBalance
            }
        }
    }

    @ViewBuilder
    private var activitySections: some View {
        Section("Operations & Recovery") {
            HStack {
                CaptionNote(
                    "Recorded onchain operations survive restarts and privacy-mode changes. "
                        + "Reconcile before starting duplicate conversions."
                )
                Spacer()
                smallActionButton("Reconcile", disabled: wallet.busy || wallet.signing) {
                    Task { await wallet.reconcileInterruptedOperations() }
                }
            }

            if wallet.operations.isEmpty {
                Text("No broadcast Zama transactions on \(wallet.network.title) yet.")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            } else {
                ForEach(wallet.operations) { op in
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text(verbatim: "\(op.kindTitle) · \(op.assetSymbol)")
                                .font(.callout.weight(.medium))
                            Spacer()
                            if op.needsReconcileOnReopen {
                                ShieldedWalletPill(words: "Needs reconcile", color: .orange)
                            } else {
                                Text(verbatim: op.phaseTitle)
                                    .font(.caption)
                                    .foregroundStyle(op.phase == "complete" ? .green : .secondary)
                            }
                        }
                        if let hash = op.txHash, !hash.isEmpty {
                            LabeledContent("Transaction") {
                                ShieldedWalletAddress(address: hash, sensitive: false)
                            }
                            .font(.caption)
                        }
                        if let note = op.note, !note.isEmpty {
                            Text(verbatim: note)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                        if op.kind == "convertToPublic",
                           op.phase == "waitingForFinalization" || op.phase == "readyToFinish" {
                            Button(op.phase == "readyToFinish" ? "Finish conversion…" : "Check finalization…") {
                                Task { await wallet.checkAndPrepareFinishConversion(op) }
                            }
                            .buttonStyle(.cloakProminent)
                            .controlSize(.small)
                            .disabled(!wallet.liveAllowed || !wallet.hasLocalWorkerRuntime || wallet.busy || wallet.signing)
                        }
                    }
                    .padding(.vertical, 4)
                }
            }
        }
    }

    @ViewBuilder
    private func sheetBody(for sheet: ZamaWorkspaceSheet) -> some View {
        switch sheet {
        case .externalURL(let url):
            ExternalBrowserConfirmSheet(
                url: url,
                onConfirm: {
                    guard url.scheme?.lowercased() == "https" else { return }
                    NSWorkspace.shared.open(url)
                },
                onClose: { activeSheet = nil }
            )
        case .accountSetup:
            FundActionSheet(
                title: "Cloak Zama Account",
                subtitle: "Choose the EVM address used to inspect balances and prepare confidential token actions on \(wallet.network.title).",
                primaryTitle: "Save Account",
                primaryDisabled: !Self.isValidNonZeroAddress(accountAddressInput),
                onCancel: { activeSheet = nil },
                onPrimary: {
                    wallet.setAccountAddress(accountAddressInput)
                    if wallet.lastError == nil { activeSheet = nil }
                }
            ) {
                TextField("Account Address", text: $accountAddressInput, prompt: Text("0x… (40 hex chars)"))
                    .monospaced()
            }
        case .relayerKey:
            FundActionSheet(
                title: "Relayer API Key",
                subtitle: "Stored in macOS Keychain and injected only by Cloak's host broker for verified relayer origins.",
                primaryTitle: "Save Key",
                onCancel: { activeSheet = nil },
                onPrimary: {
                    let key = relayerKeyInput
                    relayerKeyInput = ""
                    wallet.saveRelayerApiKey(key)
                    activeSheet = nil
                }
            ) {
                SecureField("Relayer API Key (leave empty to clear)", text: $relayerKeyInput)
            }
        case .receive:
            ActionSheetChrome(
                title: "Receive Confidential Tokens",
                subtitle: "Share your EVM address on \(wallet.network.title). Addresses remain public onchain while amounts stay confidential.",
                symbol: "arrow.down.left.circle",
                width: 480,
                onDismissRequest: { activeSheet = nil }
            ) {
                Form {
                    if let addr = wallet.accountAddress {
                        LabeledContent("Your Address") {
                            ShieldedWalletAddress(address: addr, sensitive: false, wrappedFull: true, copyLabel: "Copy address")
                        }
                    }
                }
                .formStyle(.grouped)
            } footer: {
                Spacer()
                Button("Done") { activeSheet = nil }
                    .keyboardShortcut(.defaultAction)
            }
        case .send(let asset):
            let parsedAtomic = ZamaAmountFormatter.parseDecimalToAtomic(amountInput, decimals: asset.decimals)
            FundActionSheet(
                title: "Send \(asset.confidentialSymbol)",
                subtitle: "Transfer amount stays encrypted onchain; addresses and transaction activity remain public.",
                primaryTitle: "Review Transfer…",
                primaryDisabled: !Self.isValidNonZeroAddress(recipientInput) || parsedAtomic == nil,
                busy: wallet.busy,
                onCancel: { activeSheet = nil },
                onPrimary: {
                    guard let atomic = parsedAtomic else { return }
                    let rec = recipientInput.trimmingCharacters(in: .whitespacesAndNewlines)
                    Task { await wallet.prepareSend(asset: asset, recipient: rec, amountAtomic: atomic, maxFeeWei: "500000000000000") }
                }
            ) {
                TextField("Recipient", text: $recipientInput, prompt: Text("0x… (40 hex chars)"))
                    .monospaced()
                TextField("Amount (\(asset.confidentialSymbol))", text: $amountInput, prompt: Text("e.g. 40.00"))
                    .monospacedDigit()
            }
        case .makeConfidential(let asset):
            conversionSheet(asset: asset, toPublic: false)
        case .convertToPublic(let asset):
            conversionSheet(asset: asset, toPublic: true)
        case .grantAgentBalance:
            FundActionSheet(
                title: "Grant Agent Balance Read Access",
                subtitle: "Allows one named local Connected Agent to read decrypted balance disclosure for one token for 30 minutes.",
                primaryTitle: "Grant Read Access",
                primaryDisabled: labelInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                    || !Self.isValidNonZeroAddress(wrapperInput),
                busy: wallet.busy,
                onCancel: { activeSheet = nil },
                onPrimary: {
                    let exp = Int64(Date().timeIntervalSince1970) + 1_800
                    Task {
                        await wallet.manageAgentBalanceGrant(
                            action: "grant_agent_balance",
                            wrapperAddress: wrapperInput.trimmingCharacters(in: .whitespacesAndNewlines),
                            label: labelInput.trimmingCharacters(in: .whitespacesAndNewlines),
                            expiresAtUnix: exp
                        )
                        if wallet.lastError == nil { activeSheet = nil }
                    }
                }
            ) {
                TextField("Agent Name", text: $labelInput, prompt: Text("Claude Code"))
                TextField("Token Wrapper Address", text: $wrapperInput, prompt: Text("0x…"))
                    .monospaced()
            }
        case .reviewAndApprove:
            if let review = wallet.pendingReview {
                ActionSheetChrome(
                    title: review.title,
                    subtitle: "Review who can see or spend before Touch ID verification (local review — live broadcast awaits linked EVM signer).",
                    symbol: "checkmark.shield",
                    width: 540,
                    onDismissRequest: {
                        if !wallet.signing {
                            wallet.clearPendingReview()
                            activeSheet = nil
                        }
                    }
                ) {
                    Form {
                        if let err = wallet.lastError {
                            Section { ShieldedWalletProblemText(message: err) }
                        }
                        Section("Action Summary") {
                            LabeledContent("Amount") {
                                Text(verbatim: ZamaAmountFormatter.format(
                                    atomic: review.amountAtomic,
                                    decimals: review.decimals,
                                    symbol: review.assetSymbol
                                ))
                                .monospacedDigit()
                            }
                            LabeledContent("Recipient") {
                                ShieldedWalletAddress(address: review.recipient, sensitive: false)
                            }
                            LabeledContent("Policy Epoch") {
                                Text(verbatim: "Epoch \(review.binding.policyEpoch)")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                            LabeledContent("Approval Binding") {
                                Text(verbatim: review.binding.artifactOrArgsSha256)
                                    .font(.caption2.monospaced())
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                            }
                        }
                        Section("Who can see or spend?") {
                            Text(verbatim: review.disclosure.amountVisibility)
                            Text(verbatim: review.disclosure.tokenObservers)
                            Text(verbatim: review.disclosure.publicInformation)
                            Text(verbatim: review.disclosure.encryptedAmountSigningCaveat)
                                .foregroundStyle(.secondary)
                        }
                        .font(.caption)
                    }
                    .formStyle(.grouped)
                    .frame(maxHeight: 400)
                } footer: {
                    Button("Cancel") {
                        wallet.clearPendingReview()
                        activeSheet = nil
                    }
                    .keyboardShortcut(.cancelAction)
                    .disabled(wallet.signing)
                    Spacer()
                    Button(wallet.signing ? "Verifying…" : "Verify with Touch ID") {
                        Task {
                            await wallet.approvePendingReview()
                            if wallet.pendingReview == nil { activeSheet = nil }
                        }
                    }
                    .buttonStyle(.cloakProminent)
                    .disabled(wallet.signing || !wallet.liveAllowed)
                }
                .modalEditingGuard(wallet.signing)
            }
        }
    }

    private func conversionSheet(asset: ZamaCuratedAssetDTO, toPublic: Bool) -> some View {
        let parsedAtomic = ZamaAmountFormatter.parseDecimalToAtomic(amountInput, decimals: asset.decimals)
        let title = toPublic
            ? "Convert \(asset.confidentialSymbol) to Public \(asset.underlyingSymbol)"
            : "Make \(asset.underlyingSymbol) Confidential"
        let subtitle = toPublic
            ? "Two-step Unshield flow (request + finalization). The resulting public transfer will be visible onchain."
            : "Shield \(asset.underlyingSymbol) into \(asset.confidentialSymbol) on \(wallet.network.title). "
                + "The initial converted amount is public onchain."
        return FundActionSheet(
            title: title,
            subtitle: subtitle,
            primaryTitle: "Review Conversion…",
            primaryDisabled: parsedAtomic == nil,
            busy: wallet.busy,
            onCancel: { activeSheet = nil },
            onPrimary: {
                guard let atomic = parsedAtomic else { return }
                Task {
                    if toPublic { await wallet.prepareConvertToPublic(asset: asset, amountAtomic: atomic) }
                    else { await wallet.prepareMakeConfidential(asset: asset, amountAtomic: atomic) }
                }
            }
        ) {
            TextField(
                "Amount (\(toPublic ? asset.confidentialSymbol : asset.underlyingSymbol))",
                text: $amountInput,
                prompt: Text(toPublic ? "e.g. 25.00" : "e.g. 40.00")
            )
            .monospacedDigit()
        }
    }

    private func handleSheetDismiss() {
        resetDrafts()
        if !wallet.signing { wallet.clearPendingReview() }
    }

    private func resetDrafts() {
        recipientInput = ""
        amountInput = ""
        labelInput = ""
        wrapperInput = ""
        relayerKeyInput = ""
        accountAddressInput = ""
    }
}
