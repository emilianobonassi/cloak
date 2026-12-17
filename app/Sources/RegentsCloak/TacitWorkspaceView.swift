import CloakChat
import SwiftUI

struct TacitWorkspaceView: View {
    var isVisible = true
    @State private var session = TacitPreviewSession.shared
    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    @State private var breakUI = BreakUIStore.shared
    private var activeFixture: TacitBreakUIFixture? { breakUI.tacitFixture }
    private var effectiveLiveState: TacitPreviewSession.LiveStatusState { activeFixture?.liveState ?? session.liveState }
    private var effectivePQCoverageState: TacitPreviewSession.PQCoverageState { activeFixture?.pqCoverageState ?? session.pqCoverageState }
    private var effectiveVanityState: TacitPreviewSession.VanityMinerState { activeFixture?.vanityState ?? session.vanityState }
    private var effectiveArchiveState: TacitPreviewSession.ArchiveState { activeFixture?.archiveState ?? session.archiveState }
    private var effectiveProverState: TacitPreviewSession.ProverState { activeFixture?.proverState ?? session.proverState }
    private var effectivePreFlight: TacitCeremonyPreFlight { activeFixture?.preFlight ?? session.preFlight }
    private var effectiveRegistry: TacitRegistrySnapshotDTO? { activeFixture != nil ? activeFixture?.registry : session.registry }
    private var effectivePayDraft: TacitPayDraft? { activeFixture != nil ? activeFixture?.payDraft : session.payDraft }
    private var effectivePayError: String? { activeFixture != nil ? activeFixture?.payError : session.payError }
    private var effectiveManagedWorkerState: TacitPreviewSession.ManagedWorkerState {
        activeFixture?.managedWorkerState ?? session.managedWorkerState
    }
    private var effectiveWorkerLogLines: [String] { activeFixture.map { $0.workerLogLines ?? [] } ?? session.workerLogRing.lines }
    #else
    private var effectiveLiveState: TacitPreviewSession.LiveStatusState { session.liveState }
    private var effectivePQCoverageState: TacitPreviewSession.PQCoverageState { session.pqCoverageState }
    private var effectiveVanityState: TacitPreviewSession.VanityMinerState { session.vanityState }
    private var effectiveArchiveState: TacitPreviewSession.ArchiveState { session.archiveState }
    private var effectiveProverState: TacitPreviewSession.ProverState { session.proverState }
    private var effectivePreFlight: TacitCeremonyPreFlight { session.preFlight }
    private var effectiveRegistry: TacitRegistrySnapshotDTO? { session.registry }
    private var effectivePayDraft: TacitPayDraft? { session.payDraft }
    private var effectivePayError: String? { session.payError }
    private var effectiveManagedWorkerState: TacitPreviewSession.ManagedWorkerState { session.managedWorkerState }
    private var effectiveWorkerLogLines: [String] { session.workerLogRing.lines }
    #endif
    @State private var showContracts = false
    @State private var opTxDrafts: [String: String] = [:]

    var body: some View {
        VStack(spacing: 0) {
            SettingsSubTabBar(
                tabs: TacitPreviewSession.Tab.allCases,
                selection: $session.selectedTab,
                title: \.rawValue,
                showsTrafficSigil: false
            )
            Form {
                switch session.selectedTab {
                case .starfish: starfishSections
                case .swarm: swarmSections
                case .payPQ: payAndPQSections
                }
            }
            .id(session.selectedTab)
            .formStyle(.grouped)
            .scrollContentBackground(.hidden)
            .contentMargins(.top, 8, for: .scrollContent)
        }
        .textSelection(.enabled)
        .applyBreakUILayoutDirection()
        .onAppear {
            session.setPaneVisible(isVisible)
        }
        .onChange(of: isVisible) { _, next in
            session.setPaneVisible(next)
        }
        .onDisappear {
            session.setPaneVisible(false)
        }
        .onChange(of: session.selectedTab) { _, next in
            if next == .swarm { session.refreshPreFlight() }
            if next == .payPQ { session.loadJournal(reconcile: false) }
        }
        .onChange(of: session.ceremonyTransportOptIn) { _, _ in
            session.refreshPreFlight()
        }
        .onChange(of: PrivateFundsLifecycle.shared.sessionGeneration) { _, _ in
            showContracts = false
            opTxDrafts = [:]
        }
    }

    private func sectionHeaderWithPosture(_ title: String) -> some View {
        AdaptiveSplitRow(alignment: .center, verticalSpacing: 4, minSpacer: 8) {
            Text(title)
        } trailing: {
            headerPosturePill
        }
    }

    private var proverPayoutValid: Bool {
        EthereumAddressValidator.isValidAddress(
            session.proverPayoutAddress.trimmingCharacters(in: .whitespacesAndNewlines),
            allowZero: false
        )
    }

    private func actionButton(
        _ title: String,
        prominent: Bool = false,
        disabled: Bool = false,
        action: @escaping () -> Void
    ) -> some View {
        Button(title, action: action)
            .buttonStyle(prominent ? .cloakProminent : .cloakPush)
            .controlSize(.small)
            .disabled(disabled)
            .fixedSize()
    }

    @ViewBuilder
    private var stopWorkerButton: some View {
        if effectiveManagedWorkerState.isBusy {
            actionButton(effectiveManagedWorkerState.isRunning ? "Stop Worker" : "Cancel") {
                session.stopManagedWorker(resetState: true)
            }
        }
    }

    private static func shortHex(_ raw: String, lead: Int = 8, tail: Int = 8) -> String {
        raw.count > lead + tail + 1 ? "\(raw.prefix(lead))…\(raw.suffix(tail))" : raw
    }

    private func copyablePinRow(_ title: String, sha: String) -> some View {
        AdaptiveSplitRow(alignment: .center, verticalSpacing: 4, minSpacer: 8) {
            Text(title)
                .foregroundStyle(.primary)
                .fixedSize(horizontal: false, vertical: true)
        } trailing: {
            HStack(spacing: 4) {
                Text(verbatim: Self.shortHex(sha))
                    .font(.caption.monospaced())
                    .help(sha)
                ShieldedCopyButton(text: sha, sensitive: false)
                    .buttonStyle(.borderless)
                    .fixedSize()
            }
        }
    }

    @ViewBuilder
    private func blockerChecklist(_ title: String, items: [String]) -> some View {
        if !items.isEmpty {
            VStack(alignment: .leading, spacing: 3) {
                Text(title)
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(.secondary)
                ForEach(Array(items.enumerated()), id: \.offset) { _, line in
                    Text(verbatim: "• \(line)")
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
    }

    private func pill(_ words: String, _ color: Color) -> some View {
        ShieldedWalletPill(words: words, color: color, flexible: true)
    }

    private func monoField(
        _ placeholder: String,
        text: Binding<String>,
        disabled: Bool = false,
        onChange: @escaping () -> Void
    ) -> some View {
        TextField(placeholder, text: text)
            .textFieldStyle(.roundedBorder)
            .font(.caption.monospaced())
            .privacySensitive()
            .disabled(disabled)
            .onChange(of: text.wrappedValue) { _, _ in onChange() }
    }

    private func progressNote(_ text: String) -> some View {
        HStack(spacing: 8) {
            ProgressView().controlSize(.small)
            CaptionNote(text)
        }
    }

    private var headerPosturePill: some View {
        let label = session.torIsRunning
            ? "Testnet Preview · Tor Active"
            : (session.isNetworkBlocked ? "Testnet Preview · Offline Locked" : "Testnet Preview · Tor On-Demand")
        return pill(label, session.torIsRunning ? .green : .orange)
    }

    // MARK: - Starfish Tab

    @ViewBuilder
    private var starfishSections: some View {
        Section {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, minSpacer: 8) {
                liveControlButtons
            } trailing: {
                liveStatusBadge
            }
            CaptionNote(
                "Reads TacitBlocksV2 and TacitSeatsV2 directly over Cloak's isolated Tor "
                    + "SOCKS5 transport on demand (zero background polling, zero clearnet fallback)."
            )

            if session.isNetworkBlocked {
                CaptionNote(
                    "Paused by Local only / Offline mode. Switch Security Profile to "
                        + "Anon only (Tor) or All modes in Cloak settings to fetch live state over Tor.",
                    font: .caption2,
                    color: .orange
                )
            }

            switch effectiveLiveState {
            case .idle:
                staticStarfishSummary
            case .bootstrappingTor:
                progressNote("Bootstrapping isolated Tor circuit for Ethereum RPC…")
            case .loading:
                progressNote("Querying TacitBlocksV2 & TacitSeatsV2 via Tor…")
            case .failed(let message):
                ShieldedWalletProblemText(message: message)
                staticStarfishSummary
            case .loaded(let snap):
                liveSnapshotView(snap)
            }

            let notice = effectiveRegistry?.quantumStatusNotice
                ?? TacitPreviewSession.fallbackQuantumNotice
            CaptionNote("PQAI Scope (docs/QUANTUM-STATUS.md): \(notice)")
        } header: {
            sectionHeaderWithPosture("Starfish V2 · Live On-Chain State (Tor-Only)")
        }

        Section("Offline Archive Verifier & Bookmark Recovery Vault") {
            CaptionNote(
                "Checks SHA-256 commitments, block chain continuity, and pool totals offline, "
                    + "then saves verified bookmarks to your recovery vault. Does not verify SP1 or Ziren ZK proofs."
            )

            TextEditor(text: $session.archiveInput)
                .font(.system(.caption, design: .monospaced))
                .frame(minHeight: 80, maxHeight: 130)
                .privacySensitive()
                .onChange(of: session.archiveInput) { _, _ in
                    session.didEditArchiveInput()
                }

            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, minSpacer: 8) {
                archiveActionButtons
            } trailing: {
                archiveSizeIndicator
            }

            if let statusMsg = session.archiveStatusMessage {
                CaptionNote(statusMsg)
            }

            switch effectiveArchiveState {
            case .idle: EmptyView()
            case .verifying:
                progressNote("Verifying archive SHA-256 commitments and state chain offline…")
            case .failed(let error): ShieldedWalletProblemText(message: error)
            case .verified(let report): archiveReportView(report)
            }

            recoveredBookmarkVaultSection
        }

        Section {
            let contracts = effectiveRegistry?.contracts ?? []
            if contracts.isEmpty {
                AdaptiveSplitRow(alignment: .center, verticalSpacing: 6, minSpacer: 8) {
                    CaptionNote("Contract registry unavailable in this snapshot.")
                } trailing: {
                    actionButton("Retry") { session.ensureRegistryLoaded(forceRetry: true) }
                }
            } else {
                DisclosureHeader(
                    "Verified Ethereum Mainnet \(Self.plural(contracts.count, "Contract"))",
                    isExpanded: $showContracts,
                    secondaryTitle: true
                )
                if showContracts {
                    ForEach(contracts) { contract in
                        VStack(alignment: .leading, spacing: 3) {
                            HStack(alignment: .top, spacing: 8) {
                                Text(verbatim: contract.label)
                                    .font(.callout.weight(.medium))
                                    .lineLimit(2)
                                    .fixedSize(horizontal: false, vertical: true)
                                    .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                                pill(contract.category, .secondary)
                            }
                            ShieldedWalletAddress(address: contract.address, sensitive: false)
                            CaptionNote(contract.note)
                        }
                        .padding(.vertical, 2)
                    }
                }
            }
        }
    }

    private var liveControlButtons: some View {
        TMFlowLayout(spacing: 8, lineSpacing: 6) {
            actionButton(
                effectiveLiveState.isBusy ? "Fetching…" : "Fetch Live via Tor",
                prominent: true,
                disabled: effectiveLiveState.isBusy || session.isNetworkBlocked
            ) {
                session.refreshLiveStatus()
            }
            if effectiveLiveState.isBusy {
                actionButton("Cancel") { session.cancelLiveRefresh() }
            }
        }
    }

    @ViewBuilder
    private var liveStatusBadge: some View {
        switch effectiveLiveState {
        case .loaded(let snap):
            pill(
                "Block #\(snap.height.formatted()) · \(snap.rpcHost)",
                snap.frozen ? .red : (snap.retired ? .orange : .green)
            )
        case .bootstrappingTor: pill("Bootstrapping Tor…", .blue)
        case .loading: pill("Tor Circuit Active", .blue)
        case .idle, .failed: pill("Not Fetched", .secondary)
        }
    }

    private var staticStarfishSummary: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Proof Legs & Alpha Caps (10 bps exit fee stays in pool)")
                .font(.callout.weight(.medium))
                .fixedSize(horizontal: false, vertical: true)
            TMFlowLayout(spacing: 6) {
                pill("Ziren (Hash / WHIR)", .green)
                pill("SP1 (Groth16 BN254)", .blue)
                ForEach(TacitAsset.allCases) { asset in
                    pill("\(asset.rawValue) \(asset.alphaCapLabel)", .secondary)
                }
            }
        }
    }

    @ViewBuilder
    private func liveSnapshotView(_ snap: StarfishLiveSnapshotDTO) -> some View {
        if snap.frozen {
            ShieldedWalletProblemText(
                message: "EXODUS ACTIVE: Chain is frozen. Notes exit trustlessly via commit/bind/exit."
            )
        }
        if snap.stuck {
            ShieldedWalletProblemText(
                message: "CHAIN STUCK: Forced spends are unserved; prepare for forced spend or trustless 30-day exodus."
            )
        }
        if snap.retired, let succ = snap.successor {
            ShieldedWalletProblemText(
                message: "RETIRED CHAIN: Deposits closed; successor chain is \(succ)."
            )
        }
        if let dropIdx = snap.droppingVerifier {
            let leg = switch dropIdx {
            case 0: "Ziren (Hash / WHIR)"
            case 1: "SP1 (Groth16 BN254)"
            default: "Verifier leg #\(dropIdx)"
            }
            let timing = snap.dropAtUnix > 0
                ? "eligible at \(CloakDateFormat.timestamp(Date(timeIntervalSince1970: TimeInterval(snap.dropAtUnix))))"
                : "timelock pending"
            ShieldedWalletProblemText(
                message: "Scheduled 7-day verifier drop: \(leg) \(timing)."
            )
        }

        TMFlowLayout(spacing: 6) {
            pill(snap.zirenActive ? "Ziren Active" : "Ziren Dropped", snap.zirenActive ? .green : .red)
            pill(snap.sp1Active ? "SP1 Active" : "SP1 Shed", snap.sp1Active ? .blue : .orange)
            pill("Queue \(snap.pendingQueue.formatted()) pending", snap.backlogged ? .orange : .secondary)
            pill(
                "Epoch \(snap.seatsEpoch.formatted()) · \(snap.stakedSeats.formatted())/\(snap.totalDrawSeats.formatted()) seats",
                .secondary
            )
            if snap.houseRetired { pill("House Seats Retired", .secondary) }
        }

        if snap.fetchedAtUnix > 0 {
            let fetched = CloakDateFormat.timestamp(Date(timeIntervalSince1970: TimeInterval(snap.fetchedAtUnix)))
            CaptionNote("Snapshot via Tor (\(snap.rpcHost)) · \(fetched)", font: .caption2)
        }

        AdaptiveSplitRow(alignment: .center, verticalSpacing: 4, minSpacer: 8) {
            Text("Current Turn Leader")
                .foregroundStyle(.primary)
                .fixedSize()
        } trailing: {
            if snap.currentLeader.hasPrefix("0x") {
                ShieldedWalletAddress(address: snap.currentLeader, sensitive: false)
            } else {
                CaptionNote(snap.currentLeader)
            }
        }

        VStack(alignment: .leading, spacing: 8) {
            Text("Live Pool Share Prices & Cap Utilization")
                .font(.callout.weight(.medium))
            ForEach(snap.pools) { pool in
                VStack(alignment: .leading, spacing: 4) {
                    AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, minSpacer: 8) {
                        HStack(spacing: 6) {
                            Text(verbatim: pool.symbol)
                                .font(.callout.weight(.semibold))
                                .fixedSize()
                            let poolDisplay = TacitActionBlockers.groupedDecimalString(pool.poolFormatted)
                            let capDisplay = TacitActionBlockers.groupedDecimalString(pool.capFormatted)
                            Text(verbatim: "\(poolDisplay) / \(capDisplay)")
                                .font(.caption.monospacedDigit())
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    } trailing: {
                        Text(verbatim: "Share \(pool.sharePriceFormatted) (\(pool.yieldFormatted))")
                            .font(.caption.monospacedDigit())
                            .foregroundStyle(pool.yieldFormatted.hasPrefix("+") ? .green : .secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    if let bps = pool.utilizationBps {
                        ProgressView(value: Double(min(bps, 10_000)), total: 10_000)
                            .tint(bps >= 9_500 ? .orange : .accentColor)
                    }
                }
                .padding(.vertical, 2)
            }
        }
    }

    private var archiveActionButtons: some View {
        TMFlowLayout(spacing: 8, lineSpacing: 6) {
            actionButton(
                "Verify & Save Offline",
                prominent: true,
                disabled: session.archiveInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                    || effectiveArchiveState.isVerifying
            ) {
                session.verifyArchive()
            }
            actionButton("Open File…", disabled: effectiveArchiveState.isVerifying) {
                session.openArchiveFromDisk()
            }
            if case .verified(let report) = effectiveArchiveState, !report.moves.isEmpty {
                let filteredCount = session.filteredMoves(from: report.moves).count
                let isFiltered = !session.archiveFilter.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                Menu("Export…") {
                    if isFiltered {
                        Button("Filtered Markdown (.md · \(filteredCount.formatted()))") {
                            session.exportVerifiedBookmarks(format: .markdown, filteredOnly: true)
                        }
                        .disabled(filteredCount == 0)
                        Button("Filtered JSON (.json · \(filteredCount.formatted()))") {
                            session.exportVerifiedBookmarks(format: .json, filteredOnly: true)
                        }
                        .disabled(filteredCount == 0)
                        Divider()
                    }
                    Button("All Markdown Bookmarks (.md · \(report.moves.count.formatted()))") {
                        session.exportVerifiedBookmarks(format: .markdown, filteredOnly: false)
                    }
                    Button("All JSON Bookmarks (.json · \(report.moves.count.formatted()))") {
                        session.exportVerifiedBookmarks(format: .json, filteredOnly: false)
                    }
                }
                .controlSize(.small)
                .fixedSize()
            }
            actionButton("Clear") {
                session.clearArchive()
            }
        }
    }

    private var archiveSizeIndicator: some View {
        HStack(spacing: 6) {
            if !session.archiveInput.isEmpty {
                let bytes = session.archiveInput.utf8.count
                Text("\(bytes.formatted()) B / 1 MiB")
                    .font(.caption2)
                    .monospacedDigit()
                    .foregroundStyle(bytes > 1_048_576 ? .red : .secondary)
            }
            if effectiveArchiveState.isVerifying { ProgressView().controlSize(.small) }
        }
    }

    @ViewBuilder
    private func archiveReportView(_ report: StarfishArchiveReportDTO) -> some View {
        let filtered = session.filteredMoves(from: report.moves)
        AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, minSpacer: 8) {
            ShieldedWalletPill(
                words: report.example ? "Example Archive" : "Mainnet Archive",
                color: report.example ? .orange : .green
            )
        } trailing: {
            Text(
                "\(Self.plural(report.blockCount, "block")) · "
                    + "\(Self.plural(report.moves.count, "move")) · chain \(report.chainId)"
            )
            .font(.caption)
            .foregroundStyle(.secondary)
            .monospacedDigit()
        }

        if report.moves.isEmpty {
            Text("No migration moves in this archive.")
                .font(.caption)
                .foregroundStyle(.secondary)
        } else {
            TextField("Filter bookmark, destination, or item…", text: $session.archiveFilter)
                .textFieldStyle(.roundedBorder)
                .privacySensitive()
            if filtered.isEmpty {
                Text(verbatim: "No moves match “\(session.archiveFilter)”.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            } else {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 8) {
                        ForEach(filtered) { move in
                            VStack(alignment: .leading, spacing: 3) {
                                HStack(alignment: .top, spacing: 8) {
                                    Text("Block \(move.block.formatted()) · #\(move.position.formatted())")
                                        .font(.caption.weight(.semibold))
                                        .monospacedDigit()
                                        .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                                    ShieldedCopyButton(
                                        text: move.bookmark,
                                        sensitive: false,
                                        label: "Copy bookmark"
                                    )
                                    .fixedSize()
                                }
                                ShieldedWalletAddress(address: move.destination, sensitive: false)
                                let totalsLine = move.totals.map { "\($0.key): \($0.value) units" }
                                    .sorted()
                                    .joined(separator: " · ")
                                Text(verbatim: totalsLine)
                                    .font(.caption2.monospaced())
                                    .foregroundStyle(.secondary)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                            .padding(.vertical, 2)
                            Divider()
                        }
                    }
                }
                .frame(maxHeight: 300)
            }
        }
    }

    @ViewBuilder
    private var recoveredBookmarkVaultSection: some View {
        if let view = session.journalView,
           view.recoveryAdvisory != nil || !view.journal.notes.isEmpty {
            Divider()
            if let adv = view.recoveryAdvisory {
                let advColor: Color = adv.severity == "critical"
                    ? .red
                    : (adv.severity == "warn" ? .orange : .green)
                VStack(alignment: .leading, spacing: 3) {
                    Text(verbatim: adv.headline)
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(advColor)
                        .fixedSize(horizontal: false, vertical: true)
                    CaptionNote(adv.nextStep, font: .caption2)
                }
            }
            if !view.journal.notes.isEmpty {
                let notes = session.filteredVaultNotes()
                AdaptiveSplitRow(alignment: .center, verticalSpacing: 4, minSpacer: 8) {
                    Text("Saved Recovery Bookmarks (\(view.journal.notes.count.formatted()))")
                        .font(.caption.weight(.semibold))
                } trailing: {
                    TextField("Search saved bookmarks…", text: $session.vaultNoteFilter)
                        .textFieldStyle(.roundedBorder)
                        .font(.caption)
                        .frame(maxWidth: 220)
                }
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 8) {
                        ForEach(notes) { note in
                            VStack(alignment: .leading, spacing: 3) {
                                AdaptiveSplitRow(alignment: .center, verticalSpacing: 4, minSpacer: 8) {
                                    Text("Block \(note.block.formatted()) · #\(note.position.formatted())")
                                        .font(.caption.weight(.semibold))
                                        .monospacedDigit()
                                } trailing: {
                                    HStack(spacing: 6) {
                                        ShieldedCopyButton(
                                            text: note.bookmark,
                                            sensitive: false,
                                            label: "Copy"
                                        )
                                        .fixedSize()
                                        Button("Remove") {
                                            session.removeRecoveredNote(note.bookmark)
                                        }
                                        .buttonStyle(.borderless)
                                        .font(.caption2)
                                        .foregroundStyle(.secondary)
                                    }
                                }
                                if let vals = view.valuationsByBookmark[note.bookmark], !vals.isEmpty {
                                    let valText = vals
                                        .map { "Est. \($0.estimatedAssetFormatted) (\($0.liveYieldFormatted))" }
                                        .joined(separator: " · ")
                                    CaptionNote(valText, font: .caption2.monospaced(), color: .green)
                                } else {
                                    let rawLine = note.totals
                                        .map { "\($0.key): \($0.value) units" }
                                        .sorted()
                                        .joined(separator: " · ")
                                    CaptionNote(rawLine, font: .caption2.monospaced())
                                }
                            }
                            .padding(.vertical, 2)
                            Divider()
                        }
                    }
                }
                .frame(maxHeight: 240)
            }
        }
    }

    // MARK: - Swarm Node Tab

    @ViewBuilder
    private var swarmSections: some View {
        let prover = effectiveProverState
        let pre = effectivePreFlight
        let vanity = effectiveVanityState
        Section {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, minSpacer: 8) {
                Text("Local Prover (127.0.0.1:47815)").font(.callout.weight(.medium))
            } trailing: {
                proverControls(prover)
            }
            CaptionNote(prover.statusText)

            Divider()

            copyablePinRow(
                "Pinned \(TacitBinaryPins.proverReleaseTag) tar.gz",
                sha: TacitBinaryPins.proverDarwinArm64TarballSha256
            )
            Toggle(
                "Enable remote proof-pool mining (opens direct HTTPS 443; requires All modes)",
                isOn: $session.proverPoolMiningOptIn
            )
            .toggleStyle(.checkbox)
            .font(.caption)
            .disabled(effectiveManagedWorkerState.isBusy || !session.isClearnetAllowed)
            .onChange(of: session.proverPoolMiningOptIn) { _, _ in session.didEditProverConfig() }

            if !session.isClearnetAllowed {
                CaptionNote(
                    session.isNetworkBlocked
                        ? "Managed prover is paused while Local only / Offline mode is active. "
                            + "Switch to Anon only (loopback proving) or All modes (remote pool mining)."
                        : "Direct pool mining is disabled in Anon only (Tor-only); "
                            + "local loopback proving on 127.0.0.1:47815 remains available.",
                    font: .caption2
                )
            }

            if session.proverPoolMiningOptIn && session.isClearnetAllowed {
                monoField(
                    "Payout address (0x… EIP-55)",
                    text: $session.proverPayoutAddress,
                    disabled: effectiveManagedWorkerState.isBusy
                ) { session.didEditProverConfig() }
            }

            managedProverButtons

            if !effectiveManagedWorkerState.isBusy {
                let proverBlockers = TacitActionBlockers.proverBlockers(
                    hasVerifiedBinary: session.verifiedProverBinary != nil,
                    networkBlocked: session.isNetworkBlocked,
                    clearnetAllowed: session.isClearnetAllowed,
                    poolMiningOptIn: session.proverPoolMiningOptIn,
                    payoutAddressValid: proverPayoutValid,
                    qosPauseReason: pre.qosPauseReason
                )
                blockerChecklist("To start sandboxed prover:", items: proverBlockers)
                if session.proverPoolMiningOptIn && !session.isClearnetAllowed {
                    actionButton("Use Loopback Only (Uncheck Pool Mining)") {
                        session.disablePoolMiningForLoopback()
                    }
                }
            }

            if let staged = session.verifiedProverBinary {
                let sizeLabel = ByteCountFormatter.string(fromByteCount: staged.sizeBytes, countStyle: .binary)
                CaptionNote(
                    "Staged binary SHA-256: \(staged.sha256Hex.prefix(16))… (\(sizeLabel) · 0700)",
                    font: .caption2.monospaced()
                )
            }
            managedWorkerStatusView
        } header: {
            sectionHeaderWithPosture("Local tacit-prover Health & Managed Sandbox")
        }

        Section("Gas-Saving Address Finder (Keccak-256 · QoS-Governed)") {
            Picker("Address Mode", selection: $session.vanityScheme) {
                ForEach(VanitySchemeKind.allCases) { Text($0.title).tag($0) }
            }
            .onChange(of: session.vanityScheme) { _, _ in session.didEditVanityConfig() }
            .disabled(vanity.isMining)

            CaptionNote(session.vanityScheme.plainSummary, font: .caption2)

            monoField(
                session.vanityScheme == .tacitCreate3
                    ? "Deployer wallet (optional; defaults to Tacit)"
                    : "Deployer wallet address (0x… checksummed)",
                text: $session.vanityDeployerInput,
                disabled: vanity.isMining
            ) { session.didEditVanityConfig() }

            if session.vanityScheme.requiresInitCodeHash {
                monoField(
                    "Contract code hash (32-byte hex: 0x + 64 hex)",
                    text: $session.vanityInitCodeHashInput,
                    disabled: vanity.isMining
                ) { session.didEditVanityConfig() }
            }

                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, minSpacer: 8) {
                    TMFlowLayout(spacing: 8, lineSpacing: 6) {
                        let startTitle: String = switch vanity {
                        case .mining: "Mining…"
                        case .pausedByQoS: "Resume Salt Mining"
                        case .idle, .stopped, .failed: "Start Salt Mining"
                        }
                        actionButton(startTitle, prominent: true, disabled: vanity.isMining) {
                            session.startVanityMining()
                        }
                        if vanity.isMining {
                            actionButton("Stop") { session.stopVanityMining(clearResult: false) }
                        } else if vanity.bestResult != nil {
                            actionButton("Clear") { session.stopVanityMining(clearResult: true) }
                        }
                    }
                } trailing: {
                    if vanity.totalIterations > 0 {
                        Text(Self.pluralU64(vanity.totalIterations, "hash", plural: "hashes"))
                            .font(.caption2.monospacedDigit())
                            .foregroundStyle(.secondary)
                    }
                }
                vanityResultView(vanity)
            }

        Section("BLS12-381 Phase-1 Ceremony Pre-Flight & Sandboxed Runner") {
            TMFlowLayout(spacing: 6) {
                pill(pre.diskReady ? "Disk ≥ 22 GB" : "Low Disk (< 22 GB)", pre.diskReady ? .green : .red)
                pill(
                    pre.cpuReady ? Self.plural(pre.cpuCores, "CPU Core") : "Low CPU (\(pre.cpuCores))",
                    pre.cpuReady ? .green : .orange
                )
                pill(pre.qosReady ? "QoS Ready (AC · Cool)" : "QoS Paused", pre.qosReady ? .green : .orange)
            }
            if let pause = pre.qosPauseReason {
                CaptionNote(pause, color: .orange)
            }
            copyablePinRow(
                "Pinned darwin-arm64 SHA-256",
                sha: TacitCeremonyPreFlight.pinnedDarwinArm64Sha256
            )
            if let disclosure = effectiveRegistry?.ceremonyTransportDisclosure {
                CaptionNote(disclosure)
            }
            Toggle(
                "I understand the ceremony streams ~20 GB over raw HTTP "
                    + "(136.36.139.116:18518) authenticated by the pinned Ed25519 coordinator key.",
                isOn: $session.ceremonyTransportOptIn
            )
            .toggleStyle(.checkbox)
            .font(.caption)

            if !session.isClearnetAllowed {
                CaptionNote(
                    "Phase-1 ceremony requires direct HTTP (136.36.139.116:18518) and is "
                        + "disabled in Anon only (Tor-only) and Local only / Offline modes.",
                    font: .caption2,
                    color: .orange
                )
            }

                TMFlowLayout(spacing: 8, lineSpacing: 6) {
                    actionButton("Verify Ceremony Binary…", disabled: effectiveManagedWorkerState.isBusy) {
                        session.chooseAndVerifyCeremonyBinary()
                    }
                    actionButton(
                        "Run Sandboxed Ceremony",
                        prominent: true,
                        disabled: !pre.readyToRun
                            || session.verifiedCeremonyBinary == nil
                            || effectiveManagedWorkerState.isBusy
                            || !session.isClearnetAllowed
                    ) {
                        session.startManagedCeremony()
                    }
                    actionButton("Re-check Host") { session.refreshPreFlight() }
                    stopWorkerButton
                }

                if !effectiveManagedWorkerState.isBusy {
                    let ceremonyBlockers = TacitActionBlockers.ceremonyBlockers(
                        preFlight: pre,
                        hasVerifiedBinary: session.verifiedCeremonyBinary != nil,
                        clearnetAllowed: session.isClearnetAllowed
                    )
                    blockerChecklist("To run sandboxed ceremony:", items: ceremonyBlockers)
                }
            }
    }

    private var managedProverButtons: some View {
        TMFlowLayout(spacing: 8, lineSpacing: 6) {
            actionButton("Verify & Stage tar.gz…", disabled: effectiveManagedWorkerState.isBusy) {
                session.chooseAndStageProverTarball()
            }
            actionButton(
                "Start Sandboxed Prover",
                prominent: true,
                disabled: session.verifiedProverBinary == nil
                    || effectiveManagedWorkerState.isBusy
                    || session.isNetworkBlocked
                    || (session.proverPoolMiningOptIn && (!session.isClearnetAllowed || !proverPayoutValid))
            ) {
                session.startManagedProver()
            }
            stopWorkerButton
        }
    }

    @ViewBuilder
    private var managedWorkerStatusView: some View {
        switch effectiveManagedWorkerState {
        case .stopped: EmptyView()
        case .verifyingBinary(let kind):
            progressNote("Streaming SHA-256 check for \(kind.displayTitle)…")
        case .starting(let kind):
            progressNote("Launching \(kind.displayTitle) inside sandbox-exec…")
        case .running(let kind, let pid, let summary):
            VStack(alignment: .leading, spacing: 4) {
                TMFlowLayout(spacing: 6, lineSpacing: 4) {
                    pill("\(kind.displayTitle) · PID \(pid.formatted())", .green)
                    pill("Sleep Guard On", .blue)
                }
                CaptionNote(summary, font: .caption2.monospaced())
            }
        case .pausedByQoS(let kind, let reason):
            ShieldedWalletProblemText(message: "\(kind.displayTitle) paused: \(reason)")
        case .exited(let kind, let code):
            CaptionNote(
                "\(kind.displayTitle) exited with status \(code).",
                color: code == 0 ? .secondary : .orange
            )
        case .failed(let message):
            ShieldedWalletProblemText(message: message)
        }

        let logLines = effectiveWorkerLogLines
        if !logLines.isEmpty {
            VStack(alignment: .leading, spacing: 2) {
                Text("Sandboxed Output (sanitized, last \(Self.plural(logLines.count, "line")))")
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(.secondary)
                    .monospacedDigit()
                ScrollView {
                    VStack(alignment: .leading, spacing: 2) {
                        ForEach(Array(logLines.enumerated()), id: \.offset) { _, line in
                            Text(verbatim: line)
                                .font(.caption2.monospaced())
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .fixedSize(horizontal: false, vertical: true)
                                .textSelection(.enabled)
                        }
                    }
                }
                .frame(minHeight: 48, maxHeight: 110)
            }
        }
    }

    @ViewBuilder
    private func vanityResultView(_ state: TacitPreviewSession.VanityMinerState) -> some View {
        switch state {
        case .idle: EmptyView()
        case .failed(let message): ShieldedWalletProblemText(message: message)
        case .pausedByQoS(let reason, let best, _):
            ShieldedWalletProblemText(message: reason)
            if let best { vanityBestCard(best) }
        case .mining(let best, _), .stopped(let best, _):
            if let best { vanityBestCard(best) }
        }
    }

    private func vanityBestCard(_ result: VanityBatchResultDTO) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            TMFlowLayout(spacing: 6) {
                pill(
                    Self.plural(Int(result.leadingZeroBits), "leading zero bit"),
                    result.leadingZeroBits >= 16 ? .green : .blue
                )
                pill("-\(result.calldataGasSaved.formatted()) calldata gas", .secondary)
                pill(Self.plural(Int(result.totalZeroBytes), "zero byte"), .secondary)
            }
            AdaptiveSplitRow(alignment: .center, verticalSpacing: 4, minSpacer: 8) {
                Text("Predicted Address")
                    .foregroundStyle(.primary)
                    .fixedSize()
            } trailing: {
                ShieldedWalletAddress(address: result.predictedAddress, sensitive: false)
            }
            AdaptiveSplitRow(alignment: .center, verticalSpacing: 4, minSpacer: 8) {
                Text("Salt \(Self.shortHex(result.salt, lead: 14, tail: 8))")
                    .font(.caption2.monospaced())
                    .foregroundStyle(.secondary)
                    .help(result.salt)
            } trailing: {
                ShieldedCopyButton(text: result.salt, sensitive: false, label: "Copy salt")
                    .fixedSize()
            }
        }
        .padding(.vertical, 2)
    }

    private func proverControls(_ prover: TacitPreviewSession.ProverState) -> some View {
        let label = prover.isHealthy ? "Healthy" : (prover.isProbing ? "Checking…" : "Not Detected")
        return TMFlowLayout(spacing: 8, lineSpacing: 6) {
            pill(label, prover.isHealthy ? .green : .secondary)
            actionButton("Check Health", disabled: prover.isProbing || session.isNetworkBlocked) {
                session.probeLocalProver()
            }
        }
    }

    // MARK: - Pay & PQ Tab

    @ViewBuilder
    private var payAndPQSections: some View {
        let pqState = effectivePQCoverageState
        Section {
            CaptionNote(
                "Formats a local review line offline via ShieldedAmount. Holds zero keys, "
                    + "makes zero network calls, and clears on sleep, hide, lock, or rail switch."
            )

                Picker("Asset", selection: $session.payAsset) {
                    ForEach(TacitAsset.allCases) { Text($0.rawValue).tag($0) }
                }
                .onChange(of: session.payAsset) { _, _ in session.rebuildPayDraft() }

                TextField("Amount (e.g. 0.25)", text: $session.payAmount)
                    .textFieldStyle(.roundedBorder)
                    .privacySensitive()
                    .onChange(of: session.payAmount) { _, _ in session.rebuildPayDraft() }

                HStack(spacing: 8) {
                    TextField("Optional local review note", text: $session.payMemo)
                        .textFieldStyle(.roundedBorder)
                        .privacySensitive()
                        .onChange(of: session.payMemo) { _, _ in session.rebuildPayDraft() }
                    let trimmedMemoLen = session.payMemo.trimmingCharacters(in: .whitespacesAndNewlines).count
                    if trimmedMemoLen > 0 {
                        Text("\(trimmedMemoLen)/120")
                            .font(.caption2)
                            .monospacedDigit()
                            .foregroundStyle(trimmedMemoLen > 120 ? .red : .secondary)
                            .fixedSize()
                    }
                }

                if let error = effectivePayError { ShieldedWalletProblemText(message: error) }

                if let draft = effectivePayDraft {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(verbatim: draft.previewLine)
                            .font(.callout.monospaced())
                            .privacySensitive()
                            .fixedSize(horizontal: false, vertical: true)
                        AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, minSpacer: 8) {
                            ShieldedCopyButton(
                                text: draft.previewLine,
                                sensitive: true,
                                label: "Copy draft (30s)"
                            )
                            .fixedSize()
                        } trailing: {
                            weiLabel(draft.baseUnits)
                        }
                    }
                }
            } header: {
                sectionHeaderWithPosture("Local Pay Draft (Offline Format Check Only)")
            }

        Section("Post-Quantum Wallet Backup Check (ERC-8810 · 4 Chains over Tor)") {
            LabeledContent("Registry Contract") {
                ShieldedWalletAddress(
                    address: TacitCeremonyPreFlight.erc8810RegistryAddress,
                    sensitive: false
                )
            }
            CaptionNote(
                "Checks whether your wallet has a post-quantum ML-DSA-44 backup across "
                    + "Ethereum, Base, Arbitrum One, and OP Mainnet over Tor. Never asks for a seed phrase."
            )

            monoField("Paste any 0x Ethereum wallet address…", text: $session.pqAddressInput) {
                session.didEditPQAddress()
            }

                let pqTrimmed = session.pqAddressInput.trimmingCharacters(in: .whitespacesAndNewlines)
                let pqValid = EthereumAddressValidator.isValidAddress(pqTrimmed, allowZero: false)
                TMFlowLayout(spacing: 8, lineSpacing: 6) {
                    actionButton(
                        pqState.isBusy ? "Checking…" : "Check 4 Chains via Tor",
                        prominent: true,
                        disabled: pqState.isBusy || session.isNetworkBlocked || !pqValid
                    ) {
                        session.checkPQCoverage()
                    }
                    if pqState.isBusy {
                        actionButton("Cancel") { session.cancelPQCoverageCheck() }
                    }
                }

                if !pqState.isBusy {
                    let pqBlockers = TacitActionBlockers.pqCheckBlockers(
                        networkBlocked: session.isNetworkBlocked,
                        addressTrimmed: pqTrimmed,
                        addressValid: pqValid
                    )
                    blockerChecklist("To run 4-chain audit:", items: pqBlockers)
                }

                switch pqState {
                case .idle: EmptyView()
                case .bootstrappingTor:
                    progressNote("Bootstrapping Tor for 4-chain ERC-8810 audit…")
                case .checking:
                    progressNote("Querying Ethereum, Base, Arbitrum, and OP Mainnet via Tor…")
                case .failed(let message): ShieldedWalletProblemText(message: message)
                case .checked(let report): pqCoverageReportView(report)
                }
            }

        operationJournalSection
    }

    @ViewBuilder
    private var operationJournalSection: some View {
        Section {
            if let view = session.journalView, view.needsReconcileCount > 0 {
                ShieldedWalletProblemText(
                    message: "\(Self.plural(view.needsReconcileCount, "interrupted operation")) "
                        + "need reconciliation before retrying."
                )
            }
            Picker("Operation", selection: $session.stageOpKind) {
                ForEach(StarfishOpKindDTO.allCases) { Text($0.title).tag($0) }
            }
            Picker("Asset", selection: $session.stageOpAsset) {
                ForEach(TacitAsset.allCases) { Text($0.rawValue).tag($0) }
            }
            .pickerStyle(.segmented)
            monoField("Amount (e.g. 0.50)", text: $session.stageOpAmount) {}
            monoField("Destination 0x address (required for exit/backup/pool)", text: $session.stageOpDestination) {}
            monoField("Optional note (max 120 chars)", text: $session.stageOpMemo) {}

            TMFlowLayout(spacing: 8, lineSpacing: 6) {
                actionButton(
                    "Stage Pre-Broadcast Plan",
                    prominent: true,
                    disabled: session.journalBusy || session.isNetworkBlocked
                ) {
                    session.stageOperation()
                }
                actionButton("Reconcile Posture", disabled: session.journalBusy) {
                    session.loadJournal(reconcile: true)
                }
            }
            if let jErr = session.journalError {
                ShieldedWalletProblemText(message: jErr)
            }
            if let ops = session.journalView?.journal.operations, !ops.isEmpty {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 8) {
                        ForEach(ops) { op in
                            journalOpRow(op)
                            Divider()
                        }
                    }
                }
                .frame(maxHeight: 280)
            }
        } header: {
            AdaptiveSplitRow(alignment: .center, verticalSpacing: 4, minSpacer: 8) {
                Text("Pre-Broadcast Operations & Interruption Recovery")
            } trailing: {
                if let epoch = session.journalView?.livePolicyEpoch {
                    pill("Policy Epoch #\(epoch.formatted())", .secondary)
                }
            }
        }
    }

    @ViewBuilder
    private func journalOpRow(_ op: StarfishOpRecordDTO) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            AdaptiveSplitRow(alignment: .center, verticalSpacing: 4, minSpacer: 6) {
                Text(verbatim: "\(op.kind.title) · \(op.amountHuman.isEmpty ? "0" : op.amountHuman) \(op.asset)")
                    .font(.caption.weight(.semibold))
                    .fixedSize(horizontal: false, vertical: true)
            } trailing: {
                HStack(spacing: 4) {
                    if op.needsReconcileOnReopen {
                        pill("Interrupted", .orange)
                    }
                    pill(op.phase.rawValue, opPhaseColor(op.phase))
                }
            }
            CaptionNote(
                "Dest \(Self.shortHex(op.destination, lead: 8, tail: 6)) · Epoch #\(op.approvalBinding.policyEpoch) "
                    + "· Binding \(Self.shortHex(op.approvalBindingDigest, lead: 12, tail: 6))",
                font: .caption2.monospaced()
            )
            if let err = op.errorMessage {
                CaptionNote(err, font: .caption2, color: .red)
            }
            if let hash = op.txHash {
                CaptionNote("Tx: \(Self.shortHex(hash, lead: 12, tail: 8))", font: .caption2.monospaced(), color: .green)
            }
            if op.phase == .staged || op.phase == .awaitingExecution || op.phase == .submitted {
                let txBinding = Binding<String>(
                    get: { opTxDrafts[op.opId] ?? "" },
                    set: { opTxDrafts[op.opId] = $0 }
                )
                let canConfirm = op.phase == .awaitingExecution || op.phase == .submitted
                TMFlowLayout(spacing: 6, lineSpacing: 6) {
                    if op.phase == .staged || op.phase == .awaitingExecution {
                        actionButton("Verify Live Posture", prominent: true, disabled: session.journalBusy) {
                            session.revalidateOperation(op.opId)
                        }
                    }
                    if canConfirm {
                        TextField("0x tx hash…", text: txBinding)
                            .textFieldStyle(.roundedBorder)
                            .font(.caption2.monospaced())
                            .frame(minWidth: 140, maxWidth: 220)
                        actionButton(
                            "Mark Confirmed",
                            disabled: session.journalBusy
                                || (opTxDrafts[op.opId] ?? "").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                        ) {
                            session.resolveOperation(op.opId, targetPhase: .confirmed, txHash: opTxDrafts[op.opId])
                        }
                    }
                    if op.phase == .staged || op.phase == .awaitingExecution {
                        actionButton("Cancel", disabled: session.journalBusy) {
                            session.resolveOperation(op.opId, targetPhase: .cancelled)
                        }
                    }
                }
            }
        }
        .padding(.vertical, 2)
    }

    private func opPhaseColor(_ phase: StarfishOpPhaseDTO) -> Color {
        switch phase {
        case .confirmed, .executed: .green
        case .stalePosture, .failed: .red
        case .staged, .awaitingExecution, .submitted: .orange
        case .cancelled: .secondary
        }
    }

    @ViewBuilder
    private func pqCoverageReportView(_ report: PQCoverageReportDTO) -> some View {
        let errorCount = report.chains.filter { $0.status == "error" }.count
        TMFlowLayout(spacing: 6) {
            pill(
                "\(report.protectedCount.formatted())/\(report.totalChains.formatted()) Chains Protected",
                report.protectedCount == report.totalChains
                    ? .green
                    : (report.protectedCount > 0 ? .orange : .secondary)
            )
            if report.contestedCount > 0 {
                pill(Self.plural(Int(report.contestedCount), "Contested Dispute"), .red)
            }
            if errorCount > 0 {
                pill(Self.plural(errorCount, "RPC Error"), .orange)
            }
        }
        if report.contestedCount > 0 {
            ShieldedWalletProblemText(
                message: "Contested recovery entry detected! Review on-chain rotation history immediately."
            )
        }
        if errorCount > 0 {
            AdaptiveSplitRow(alignment: .center, verticalSpacing: 4, minSpacer: 8) {
                CaptionNote(
                    "\(Self.plural(errorCount, "chain")) could not be reached over Tor — coverage may be incomplete.",
                    font: .caption2,
                    color: .orange
                )
            } trailing: {
                actionButton("Retry Audit", disabled: session.isNetworkBlocked) {
                    session.checkPQCoverage()
                }
            }
        }
        ForEach(report.chains) { chain in
            VStack(alignment: .leading, spacing: 3) {
                AdaptiveSplitRow(alignment: .firstTextBaseline, spacing: 8, verticalSpacing: 4, minSpacer: 6) {
                    Text(verbatim: "\(chain.chainName) (\(chain.accountKind))")
                        .font(.callout.weight(.medium))
                        .fixedSize(horizontal: false, vertical: true)
                } trailing: {
                    pqChainPill(chain)
                }
                if let err = chain.error {
                    CaptionNote(err, font: .caption2, color: .orange)
                } else if chain.registered {
                    let mode = chain.permanent ? "Permanent" : "Rotatable (7d seal)"
                    let commit = chain.commitment.map { Self.shortHex($0, lead: 12, tail: 6) } ?? "—"
                    let authNote = chain.keyAuthorized ? "" : " · key not authorized"
                    CaptionNote(
                        "\(chain.algorithm) · \(mode) · nonce \(chain.nonce.formatted()) · commit \(commit)\(authNote)",
                        font: .caption2.monospaced(),
                        color: chain.keyAuthorized ? .secondary : .orange
                    )
                } else {
                    CaptionNote(
                        "No ERC-8810 ML-DSA-44 backup registered on \(chain.chainName).",
                        font: .caption2
                    )
                }
            }
            .padding(.vertical, 2)
        }
    }

    private func pqChainPill(_ chain: PQChainStatusDTO) -> some View {
        let (label, color): (String, Color) = switch chain.status {
        case "protected": ("Protected", .green)
        case "contested": ("Contested", .red)
        case "error": ("RPC Error", .orange)
        default: ("Unregistered", .secondary)
        }
        return pill(label, color)
    }

    private func weiLabel(_ wei: UInt128) -> some View {
        let raw = "\(wei) wei"
        return Text(verbatim: raw)
            .font(.caption2.monospaced())
            .foregroundStyle(.secondary)
            .lineLimit(1)
            .truncationMode(.middle)
            .help(raw)
    }

    private static func plural(_ count: Int, _ singular: String) -> String {
        "\(count.formatted()) \(count == 1 ? singular : singular + "s")"
    }

    private static func pluralU64(_ count: UInt64, _ singular: String, plural: String) -> String {
        "\(count.formatted()) \(count == 1 ? singular : plural)"
    }
}
