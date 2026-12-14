#if CLOAK_DEV_PRIVATE_FUNDS
import CloakChat
import SwiftUI

struct TacitWorkspaceView: View {
    @State private var session = TacitPreviewSession.shared
    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    @State private var breakUI = BreakUIStore.shared
    private var activeFixture: TacitBreakUIFixture? { breakUI.tacitFixture }
    private var effectiveLiveState: TacitPreviewSession.LiveStatusState {
        guard let fixture = activeFixture else { return session.liveState }
        return fixture.liveSnapshot.map { .loaded($0) } ?? .idle
    }
    private var effectivePQCoverageState: TacitPreviewSession.PQCoverageState {
        guard let fixture = activeFixture else { return session.pqCoverageState }
        return fixture.pqCoverage.map { .checked($0) } ?? .idle
    }
    private var effectiveVanityState: TacitPreviewSession.VanityMinerState {
        guard let fixture = activeFixture else { return session.vanityState }
        return fixture.vanityResult.map {
            .stopped(best: $0, totalIterations: UInt64($0.iterationsRun))
        } ?? .idle
    }
    private var effectiveArchiveState: TacitPreviewSession.ArchiveState {
        guard let fixture = activeFixture else { return session.archiveState }
        guard let report = fixture.report else { return .idle }
        let copies = max(1, fixture.moveRepeat ?? 1)
        guard copies > 1, let seed = report.moves.first else { return .verified(report) }
        let expanded = (0..<copies).map { index in
            StarfishMoveDTO(
                block: seed.block + index,
                position: index,
                bookmark: "STARFISH V2 | \(report.chainId) | \(seed.block + index) | \(index) | 0x"
                    + String(repeating: "cd", count: 32),
                destination: seed.destination,
                item: "0x" + String(format: "%064x", index + 1),
                totals: seed.totals
            )
        }
        return .verified(
            StarfishArchiveReportDTO(
                example: report.example,
                chainId: report.chainId,
                blockCount: report.blockCount,
                moves: expanded
            )
        )
    }
    private var effectiveProverState: TacitPreviewSession.ProverState {
        guard let fixture = activeFixture else { return session.proverState }
        guard let status = fixture.proverStatus else { return .unchecked }
        return fixture.proverHealthy == true ? .healthy(status) : .unavailable(status)
    }
    private var effectivePreFlight: TacitCeremonyPreFlight {
        activeFixture?.preFlight ?? session.currentPreFlight()
    }
    private var effectiveRegistry: TacitRegistrySnapshotDTO? {
        activeFixture != nil ? activeFixture?.registry : session.registry
    }
    private var effectivePayDraft: TacitPayDraft? {
        guard let fixture = activeFixture else { return session.payDraft }
        guard let amount = fixture.payAmount else { return nil }
        return try? TacitPayDraft.build(
            asset: fixture.payAsset ?? .eth,
            amountText: amount,
            memo: fixture.payMemo ?? ""
        )
    }
    private var effectivePayError: String? {
        guard let fixture = activeFixture else { return session.payError }
        guard let amount = fixture.payAmount else { return nil }
        do {
            _ = try TacitPayDraft.build(
                asset: fixture.payAsset ?? .eth,
                amountText: amount,
                memo: fixture.payMemo ?? ""
            )
            return nil
        } catch {
            return error.localizedDescription
        }
    }
    #else
    private var effectiveLiveState: TacitPreviewSession.LiveStatusState { session.liveState }
    private var effectivePQCoverageState: TacitPreviewSession.PQCoverageState {
        session.pqCoverageState
    }
    private var effectiveVanityState: TacitPreviewSession.VanityMinerState { session.vanityState }
    private var effectiveArchiveState: TacitPreviewSession.ArchiveState { session.archiveState }
    private var effectiveProverState: TacitPreviewSession.ProverState { session.proverState }
    private var effectivePreFlight: TacitCeremonyPreFlight { session.currentPreFlight() }
    private var effectiveRegistry: TacitRegistrySnapshotDTO? { session.registry }
    private var effectivePayDraft: TacitPayDraft? { session.payDraft }
    private var effectivePayError: String? { session.payError }
    #endif
    @State private var showContracts = false
    @State private var visibleMoveLimit = 20
    @State private var shareArtifact: CloakShareArtifact?

    private static let pillGrid = [
        GridItem(.adaptive(minimum: 120), spacing: 6, alignment: .leading)
    ]

    var body: some View {
        VStack(spacing: 0) {
            adaptiveRow(spacing: 10) {
                tabPicker
            } trailing: {
                headerPosturePill
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
            Divider()
            switch session.selectedTab {
            case .starfish: starfishView
            case .swarm: swarmView
            case .payPQ: payAndPQView
            }
        }
        .task { session.ensureRegistryLoaded() }
        .onChange(of: PrivateFundsLifecycle.shared.sessionGeneration) { _, _ in
            showContracts = false
            visibleMoveLimit = 20
        }
        .sheet(item: $shareArtifact) { CloakShareSheet(artifact: $0) { shareArtifact = nil } }
    }

    private func adaptiveRow<Leading: View, Trailing: View>(
        spacing: CGFloat = 8,
        @ViewBuilder leading: () -> Leading,
        @ViewBuilder trailing: () -> Trailing
    ) -> some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: spacing) {
                leading()
                Spacer(minLength: 8)
                trailing()
            }
            VStack(alignment: .leading, spacing: 6) {
                leading()
                trailing()
            }
        }
    }

    private func copyablePinRow(_ title: String, sha: String) -> some View {
        LabeledContent(title) {
            HStack(spacing: 4) {
                Text("\(sha.prefix(8))…\(sha.suffix(8))")
                    .font(.caption.monospaced())
                    .help(sha)
                ShieldedCopyButton(text: sha, sensitive: false)
                    .buttonStyle(.borderless)
            }
        }
    }

    private func progressNote(_ text: String) -> some View {
        HStack(spacing: 8) {
            ProgressView().controlSize(.small)
            Text(text)
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var headerPosturePill: some View {
        let label = session.torIsRunning
            ? "Dev Preview · Tor Active"
            : (session.isNetworkBlocked ? "Dev Preview · Offline Locked" : "Dev Preview · Tor On-Demand")
        return ShieldedWalletPill(words: label, color: session.torIsRunning ? .green : .orange)
    }

    private var tabPicker: some View {
        Picker("Tacit Section", selection: $session.selectedTab) {
            ForEach(TacitPreviewSession.Tab.allCases) { tab in
                Text(tab.rawValue).tag(tab)
            }
        }
        .pickerStyle(.segmented)
        .labelsHidden()
        .frame(maxWidth: 360)
        .layoutPriority(1)
    }

    // MARK: - STARFISH V2 Tab

    private var starfishView: some View {
        Form {
            Section("STARFISH V2 · Live On-Chain State (Tor-Only)") {
                adaptiveRow {
                    liveControlButtons
                } trailing: {
                    liveStatusBadge
                }
                Text(
                    "Reads TacitBlocksV2 and TacitSeatsV2 directly over Cloak's isolated Tor "
                        + "SOCKS5 transport on demand (zero background polling, zero clearnet fallback)."
                )
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)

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
                HStack(alignment: .top, spacing: 8) {
                    Text(verbatim: "PQAI Scope (docs/QUANTUM-STATUS.md): \(notice)")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 8)
                    CloakShareTriggerButton(title: "Share PQAI Card") {
                        let verifiedReport: StarfishArchiveReportDTO? = {
                            if case .verified(let r) = effectiveArchiveState { return r }
                            return nil
                        }()
                        let chainText: String = {
                            if case .loaded(let snap) = effectiveLiveState { return "Height \(snap.height.formatted()) · \(snap.zirenActive ? "Ziren Active" : "Standby")" }
                            if let r = verifiedReport { return "Chain \(r.chainId)" }
                            return "Ethereum · Tor"
                        }()
                        shareArtifact = .pqaiStarfish(
                            chainLabel: chainText,
                            zirenLegLabel: "Ziren (Hash / WHIR)",
                            verifiedBlocks: verifiedReport?.blockCount,
                            verifiedMoves: verifiedReport?.moves.count
                        )
                    }
                }
            }

            Section("Offline Successor Migration Archive Verifier") {
                Text(
                    "Checks canonical SHA-256 `tacit-v2-list` commitments, state chain, "
                        + "and `u128` totals completely offline. Does NOT verify SP1 or Ziren ZK proofs."
                )
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)

                TextEditor(text: $session.archiveInput)
                    .font(.system(.caption, design: .monospaced))
                    .frame(minHeight: 80, maxHeight: 130)
                    .privacySensitive()
                    .onChange(of: session.archiveInput) { _, _ in
                        session.didEditArchiveInput()
                        visibleMoveLimit = 20
                    }

                adaptiveRow {
                    archiveActionButtons
                } trailing: {
                    archiveSizeIndicator
                }

                if let statusMsg = session.archiveStatusMessage {
                    Text(statusMsg)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }

                switch effectiveArchiveState {
                case .idle, .verifying: EmptyView()
                case .failed(let error): ShieldedWalletProblemText(message: error)
                case .verified(let report): archiveReportView(report)
                }
            }

            Section {
                let contracts = effectiveRegistry?.contracts ?? []
                if contracts.isEmpty {
                    Text("Contract registry unavailable in this snapshot.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                } else {
                    DisclosureGroup(
                        "Verified Ethereum Mainnet \(Self.plural(contracts.count, "Contract"))",
                        isExpanded: $showContracts
                    ) {
                        ForEach(contracts) { contract in
                            VStack(alignment: .leading, spacing: 3) {
                                HStack(alignment: .top, spacing: 8) {
                                    Text(contract.label)
                                        .font(.callout.weight(.medium))
                                        .lineLimit(2)
                                        .fixedSize(horizontal: false, vertical: true)
                                        .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                                    ShieldedWalletPill(
                                        words: contract.category,
                                        color: .secondary,
                                        flexible: true
                                    )
                                }
                                ShieldedWalletAddress(address: contract.address, sensitive: false)
                                Text(contract.note)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                            .padding(.vertical, 2)
                        }
                    }
                }
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .contentMargins(.top, 8, for: .scrollContent)
    }

    private var liveControlButtons: some View {
        HStack(spacing: 8) {
            Button(effectiveLiveState.isBusy ? "Fetching…" : "Fetch Live via Tor") {
                session.refreshLiveStatus()
            }
            .buttonStyle(.cloakProminent)
            .controlSize(.small)
            .disabled(effectiveLiveState.isBusy || session.isNetworkBlocked)
            .fixedSize()

            if effectiveLiveState.isBusy {
                Button("Cancel") { session.cancelLiveRefresh() }
                    .buttonStyle(.cloakPush)
                    .controlSize(.small)
                    .fixedSize()
            }
        }
    }

    @ViewBuilder
    private var liveStatusBadge: some View {
        switch effectiveLiveState {
        case .loaded(let snap):
            ShieldedWalletPill(
                words: "Block #\(snap.height.formatted()) · \(snap.rpcHost)",
                color: snap.frozen ? .red : (snap.retired ? .orange : .green),
                flexible: true
            )
        case .bootstrappingTor, .loading:
            ShieldedWalletPill(words: "Tor Circuit Active", color: .blue, flexible: true)
        case .idle, .failed:
            ShieldedWalletPill(words: "Not Fetched", color: .secondary, flexible: true)
        }
    }

    private var staticStarfishSummary: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Proof Legs & Alpha Caps (10 bps exit fee stays in pool)")
                .font(.callout.weight(.medium))
                .fixedSize(horizontal: false, vertical: true)
            LazyVGrid(columns: Self.pillGrid, alignment: .leading, spacing: 6) {
                ShieldedWalletPill(words: "Ziren (Hash / WHIR)", color: .green, flexible: true)
                ShieldedWalletPill(words: "SP1 (Groth16 BN254)", color: .blue, flexible: true)
                ForEach(TacitAsset.allCases) { asset in
                    ShieldedWalletPill(
                        words: "\(asset.rawValue) \(asset.alphaCapLabel)",
                        color: .secondary,
                        flexible: true
                    )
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
        } else if snap.retired, let succ = snap.successor {
            ShieldedWalletProblemText(
                message: "RETIRED CHAIN: Deposits closed; successor chain is \(succ)."
            )
        }
        if let dropIdx = snap.droppingVerifier {
            let leg = dropIdx == 0 ? "Ziren (Hash / WHIR)" : "SP1 (Groth16 BN254)"
            let when = Date(timeIntervalSince1970: TimeInterval(snap.dropAtUnix))
                .formatted(date: .abbreviated, time: .shortened)
            ShieldedWalletProblemText(
                message: "Scheduled 7-day verifier drop: \(leg) eligible at \(when)."
            )
        }

        LazyVGrid(columns: Self.pillGrid, alignment: .leading, spacing: 6) {
            ShieldedWalletPill(
                words: snap.zirenActive ? "Ziren Active" : "Ziren Dropped",
                color: snap.zirenActive ? .green : .red,
                flexible: true
            )
            ShieldedWalletPill(
                words: snap.sp1Active ? "SP1 Active" : "SP1 Shed",
                color: snap.sp1Active ? .blue : .orange,
                flexible: true
            )
            ShieldedWalletPill(
                words: "Queue \(snap.pendingQueue.formatted()) pending",
                color: snap.backlogged ? .orange : .secondary,
                flexible: true
            )
            ShieldedWalletPill(
                words: "Epoch \(snap.seatsEpoch.formatted()) · \(snap.stakedSeats.formatted())/\(snap.totalDrawSeats.formatted()) seats",
                color: .secondary,
                flexible: true
            )
        }

        LabeledContent("Current Turn Leader") {
            if snap.currentLeader.hasPrefix("0x") {
                ShieldedWalletAddress(address: snap.currentLeader, sensitive: false)
            } else {
                Text(snap.currentLeader).font(.caption).foregroundStyle(.secondary)
            }
        }

        VStack(alignment: .leading, spacing: 8) {
            Text("Live Pool Share Prices & Cap Utilization")
                .font(.callout.weight(.medium))
            ForEach(snap.pools) { pool in
                VStack(alignment: .leading, spacing: 4) {
                    adaptiveRow {
                        HStack(spacing: 6) {
                            Text(pool.symbol).font(.callout.weight(.semibold))
                            Text("\(pool.poolFormatted) / \(pool.capFormatted)")
                                .font(.caption.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                    } trailing: {
                        Text("Share \(pool.sharePriceFormatted) (\(pool.yieldFormatted))")
                            .font(.caption.monospacedDigit())
                            .foregroundStyle(pool.yieldFormatted.hasPrefix("+") ? .green : .secondary)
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
        HStack(spacing: 8) {
            Button("Verify Offline") {
                visibleMoveLimit = 20
                session.verifyArchive()
            }
            .buttonStyle(.cloakProminent)
            .controlSize(.small)
            .disabled(
                session.archiveInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                    || effectiveArchiveState.isVerifying
            )
            .fixedSize()

            Button("Open File…") {
                visibleMoveLimit = 20
                session.openArchiveFromDisk()
            }
            .buttonStyle(.cloakPush)
            .controlSize(.small)
            .disabled(effectiveArchiveState.isVerifying)
            .fixedSize()

            if case .verified = effectiveArchiveState {
                Menu("Export…") {
                    Button("Markdown Bookmarks (.md)") {
                        session.exportVerifiedBookmarks(format: .markdown)
                    }
                    Button("JSON Bookmarks (.json)") {
                        session.exportVerifiedBookmarks(format: .json)
                    }
                }
                .controlSize(.small)
                .fixedSize()
            }

            Button("Clear") {
                visibleMoveLimit = 20
                session.clearArchive()
            }
            .buttonStyle(.cloakPush)
            .controlSize(.small)
            .fixedSize()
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
        adaptiveRow {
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
                .onChange(of: session.archiveFilter) { _, _ in visibleMoveLimit = 20 }
            if filtered.isEmpty {
                Text(verbatim: "No moves match “\(session.archiveFilter)”.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            } else {
                ForEach(filtered.prefix(visibleMoveLimit)) { move in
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
                        Text(totalsLine)
                            .font(.caption2.monospaced())
                            .foregroundStyle(.secondary)
                            .textSelection(.enabled)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .padding(.vertical, 2)
                }
                if filtered.count > visibleMoveLimit {
                    HStack(spacing: 8) {
                        Text(
                            "Showing \(visibleMoveLimit.formatted()) of "
                                + "\(Self.plural(filtered.count, "move")) — filter to narrow"
                        )
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .monospacedDigit()
                        Spacer()
                        Button("Show 20 more") { visibleMoveLimit += 20 }
                            .controlSize(.small)
                            .buttonStyle(.cloakPush)
                            .fixedSize()
                    }
                }
            }
        }
    }

    // MARK: - Swarm Node Tab

    private var swarmView: some View {
        let prover = effectiveProverState
        let pre = effectivePreFlight
        let vanity = effectiveVanityState
        return Form {
            Section("Local tacit-prover Health & Managed Sandbox") {
                adaptiveRow {
                    Text("Local Prover (127.0.0.1:47815)").font(.callout.weight(.medium))
                } trailing: {
                    proverControls(prover)
                }
                Text(prover.statusText)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)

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
                .disabled(session.managedWorkerState.isBusy || !session.isClearnetAllowed)

                if !session.isClearnetAllowed {
                    Text(
                        "Direct pool mining is disabled in Anon only (Tor-only) and Local only "
                            + "modes; local loopback proving on 127.0.0.1:47815 remains available."
                    )
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                }

                if session.proverPoolMiningOptIn && session.isClearnetAllowed {
                    TextField("Payout address (0x… EIP-55)", text: $session.proverPayoutAddress)
                        .textFieldStyle(.roundedBorder)
                        .font(.caption.monospaced())
                        .privacySensitive()
                        .disabled(session.managedWorkerState.isBusy)
                }

                managedProverButtons

                if let staged = session.verifiedProverBinary {
                    Text(
                        "Staged binary SHA-256: \(staged.sha256Hex.prefix(16))… "
                            + "(\((staged.sizeBytes / 1_048_576).formatted()) MiB · 0700)"
                    )
                    .font(.caption2.monospaced())
                    .foregroundStyle(.secondary)
                }
                managedWorkerStatusView
            }

            Section("Real Vanity Address Salt Miner (Keccak-256 · QoS-Governed)") {
                Picker("Address Scheme", selection: $session.vanityScheme) {
                    ForEach(VanitySchemeKind.allCases) { Text($0.title).tag($0) }
                }
                .onChange(of: session.vanityScheme) { _, _ in session.didEditVanityConfig() }
                .disabled(vanity.isMining)

                TextField(
                    session.vanityScheme == .tacitCreate3
                        ? "Deployer (optional; defaults to Tacit deployer)"
                        : "Deployer address (0x… EIP-55)",
                    text: $session.vanityDeployerInput
                )
                .textFieldStyle(.roundedBorder)
                .font(.caption.monospaced())
                .privacySensitive()
                .onChange(of: session.vanityDeployerInput) { _, _ in session.didEditVanityConfig() }
                .disabled(vanity.isMining)

                if session.vanityScheme.requiresInitCodeHash {
                    TextField(
                        "Required keccak256(initCode) (0x + 64 hex, non-zero)",
                        text: $session.vanityInitCodeHashInput
                    )
                    .textFieldStyle(.roundedBorder)
                    .font(.caption.monospaced())
                    .privacySensitive()
                    .onChange(of: session.vanityInitCodeHashInput) { _, _ in
                        session.didEditVanityConfig()
                    }
                    .disabled(vanity.isMining)
                }

                HStack(spacing: 8) {
                    Button(vanity.isMining ? "Mining…" : "Start Salt Mining") {
                        session.startVanityMining()
                    }
                    .buttonStyle(.cloakProminent)
                    .controlSize(.small)
                    .disabled(vanity.isMining)
                    .fixedSize()

                    if vanity.isMining {
                        Button("Stop") { session.stopVanityMining(clearResult: false) }
                            .buttonStyle(.cloakPush)
                            .controlSize(.small)
                            .fixedSize()
                    } else if vanity.bestResult != nil {
                        Button("Clear") { session.stopVanityMining(clearResult: true) }
                            .buttonStyle(.cloakPush)
                            .controlSize(.small)
                            .fixedSize()
                    }
                    Spacer()
                    if vanity.totalIterations > 0 {
                        Text("\(vanity.totalIterations.formatted()) hashes")
                            .font(.caption2.monospacedDigit())
                            .foregroundStyle(.secondary)
                    }
                }
                vanityResultView(vanity)
            }

            Section("BLS12-381 Phase-1 Ceremony Pre-Flight & Sandboxed Runner") {
                LazyVGrid(columns: Self.pillGrid, alignment: .leading, spacing: 6) {
                    ShieldedWalletPill(
                        words: pre.diskReady ? "Disk ≥ 22 GB" : "Low Disk (< 22 GB)",
                        color: pre.diskReady ? .green : .red,
                        flexible: true
                    )
                    ShieldedWalletPill(
                        words: pre.cpuReady
                            ? Self.plural(pre.cpuCores, "CPU Core")
                            : "Low CPU (\(pre.cpuCores))",
                        color: pre.cpuReady ? .green : .orange,
                        flexible: true
                    )
                    ShieldedWalletPill(
                        words: pre.qosReady ? "QoS Ready (AC · Cool)" : "QoS Paused",
                        color: pre.qosReady ? .green : .orange,
                        flexible: true
                    )
                }
                if let pause = pre.qosPauseReason {
                    Text(pause)
                        .font(.caption)
                        .foregroundStyle(.orange)
                        .fixedSize(horizontal: false, vertical: true)
                }
                copyablePinRow(
                    "Pinned darwin-arm64 SHA-256",
                    sha: TacitCeremonyPreFlight.pinnedDarwinArm64Sha256
                )
                if let disclosure = effectiveRegistry?.ceremonyTransportDisclosure {
                    Text(disclosure)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Toggle(
                    "I understand the ceremony streams ~20 GB over raw HTTP "
                        + "(136.36.139.116:18518) authenticated by the pinned Ed25519 coordinator key.",
                    isOn: $session.ceremonyTransportOptIn
                )
                .toggleStyle(.checkbox)
                .font(.caption)

                if !session.isClearnetAllowed {
                    Text(
                        "Phase-1 ceremony requires direct HTTP (136.36.139.116:18518) and is "
                            + "disabled in Anon only (Tor-only) and Local only / Offline modes."
                    )
                    .font(.caption2)
                    .foregroundStyle(.orange)
                    .fixedSize(horizontal: false, vertical: true)
                }

                HStack(spacing: 8) {
                    Button("Verify Ceremony Binary…") {
                        session.chooseAndVerifyCeremonyBinary()
                    }
                    .buttonStyle(.cloakPush)
                    .controlSize(.small)
                    .disabled(session.managedWorkerState.isBusy)
                    .fixedSize()

                    Button("Run Sandboxed Ceremony") {
                        session.startManagedCeremony()
                    }
                    .buttonStyle(.cloakProminent)
                    .controlSize(.small)
                    .disabled(
                        !pre.readyToRun
                            || session.verifiedCeremonyBinary == nil
                            || session.managedWorkerState.isBusy
                            || !session.isClearnetAllowed
                    )
                    .fixedSize()
                }
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .contentMargins(.top, 8, for: .scrollContent)
    }

    private var managedProverButtons: some View {
        HStack(spacing: 8) {
            Button("Verify & Stage tar.gz…") { session.chooseAndStageProverTarball() }
                .buttonStyle(.cloakPush)
                .controlSize(.small)
                .disabled(session.managedWorkerState.isBusy)
                .fixedSize()

            Button("Start Sandboxed Prover") { session.startManagedProver() }
                .buttonStyle(.cloakProminent)
                .controlSize(.small)
                .disabled(
                    session.verifiedProverBinary == nil
                        || session.managedWorkerState.isBusy
                        || session.isNetworkBlocked
                        || (session.proverPoolMiningOptIn && !session.isClearnetAllowed)
                )
                .fixedSize()

            if session.managedWorkerState.isRunning {
                Button("Stop Worker") { session.stopManagedWorker(resetState: true) }
                    .buttonStyle(.cloakPush)
                    .controlSize(.small)
                    .fixedSize()
            }
        }
    }

    @ViewBuilder
    private var managedWorkerStatusView: some View {
        switch session.managedWorkerState {
        case .stopped: EmptyView()
        case .verifyingBinary(let kind):
            progressNote("Streaming SHA-256 check for \(kind.displayTitle)…")
        case .starting(let kind):
            progressNote("Launching \(kind.displayTitle) inside sandbox-exec…")
        case .running(let kind, let pid, let summary):
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 8) {
                    ShieldedWalletPill(
                        words: "\(kind.displayTitle) · PID \(pid)",
                        color: .green,
                        flexible: true
                    )
                    ShieldedWalletPill(words: "Sleep Guard On", color: .blue, flexible: true)
                }
                Text(summary).font(.caption2.monospaced()).foregroundStyle(.secondary)
            }
        case .pausedByQoS(let kind, let reason):
            ShieldedWalletProblemText(message: "\(kind.displayTitle) paused: \(reason)")
        case .exited(let kind, let code):
            Text("\(kind.displayTitle) exited with status \(code).")
                .font(.caption)
                .foregroundStyle(code == 0 ? Color.secondary : Color.orange)
        case .failed(let message):
            ShieldedWalletProblemText(message: message)
        }

        if !session.workerLogRing.lines.isEmpty {
            VStack(alignment: .leading, spacing: 2) {
                Text("Sandboxed Output (sanitized, last \(session.workerLogRing.lines.count) lines)")
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(.secondary)
                ScrollView {
                    VStack(alignment: .leading, spacing: 2) {
                        ForEach(Array(session.workerLogRing.lines.enumerated()), id: \.offset) { _, line in
                            Text(verbatim: line)
                                .font(.caption2.monospaced())
                                .frame(maxWidth: .infinity, alignment: .leading)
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
            LazyVGrid(columns: Self.pillGrid, alignment: .leading, spacing: 6) {
                ShieldedWalletPill(
                    words: "\(result.leadingZeroBits) leading zero bits",
                    color: result.leadingZeroBits >= 16 ? .green : .blue,
                    flexible: true
                )
                ShieldedWalletPill(
                    words: "-\(result.calldataGasSaved.formatted()) calldata gas",
                    color: .secondary,
                    flexible: true
                )
                ShieldedWalletPill(
                    words: "\(result.totalZeroBytes) zero bytes",
                    color: .secondary,
                    flexible: true
                )
            }
            LabeledContent("Predicted Address") {
                ShieldedWalletAddress(address: result.predictedAddress, sensitive: false)
            }
            HStack(spacing: 8) {
                Text("Salt \(result.salt.prefix(14))…\(result.salt.suffix(8))")
                    .font(.caption2.monospaced())
                    .foregroundStyle(.secondary)
                    .help(result.salt)
                Spacer()
                ShieldedCopyButton(text: result.salt, sensitive: false, label: "Copy salt")
                    .fixedSize()
            }
        }
        .padding(.vertical, 2)
    }

    private func proverControls(_ prover: TacitPreviewSession.ProverState) -> some View {
        let label = prover.isHealthy ? "Healthy" : (prover.isProbing ? "Checking…" : "Not Detected")
        return HStack(spacing: 8) {
            ShieldedWalletPill(words: label, color: prover.isHealthy ? .green : .secondary)
            Button("Check Health") { session.probeLocalProver() }
                .controlSize(.small)
                .buttonStyle(.cloakPush)
                .disabled(prover.isProbing)
                .fixedSize()
        }
    }

    // MARK: - Pay & PQ Tab

    private var payAndPQView: some View {
        let pqState = effectivePQCoverageState
        return Form {
            Section("Local Pay Draft (Offline Format Check Only)") {
                Text(
                    "Formats a local review line offline via ShieldedAmount. Holds zero keys, "
                        + "makes zero network calls, and clears on sleep, hide, lock, or rail switch."
                )
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)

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
                    if !session.payMemo.isEmpty {
                        Text("\(session.payMemo.count)/120")
                            .font(.caption2)
                            .monospacedDigit()
                            .foregroundStyle(session.payMemo.count > 120 ? .red : .secondary)
                            .fixedSize()
                    }
                }

                if let error = effectivePayError { ShieldedWalletProblemText(message: error) }

                if let draft = effectivePayDraft {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(draft.previewLine)
                            .font(.callout.monospaced())
                            .textSelection(.enabled)
                            .privacySensitive()
                            .fixedSize(horizontal: false, vertical: true)
                        adaptiveRow {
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
            }

            Section("ERC-8810 PQRecoveryRegistry · 4-Chain Tor Inspector") {
                LabeledContent("Registry Contract") {
                    ShieldedWalletAddress(
                        address: TacitCeremonyPreFlight.erc8810RegistryAddress,
                        sensitive: false
                    )
                }
                Text(
                    "Checks Ethereum, Base, Arbitrum One, and OP Mainnet in parallel over "
                        + "separate isolated Tor circuits. Never asks for a 24-word seed phrase."
                )
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)

                TextField("Ethereum address to audit (0x… EIP-55)", text: $session.pqAddressInput)
                    .textFieldStyle(.roundedBorder)
                    .font(.caption.monospaced())
                    .privacySensitive()
                    .onChange(of: session.pqAddressInput) { _, _ in session.didEditPQAddress() }

                HStack(spacing: 8) {
                    Button(pqState.isBusy ? "Checking…" : "Check 4 Chains via Tor") {
                        session.checkPQCoverage()
                    }
                    .buttonStyle(.cloakProminent)
                    .controlSize(.small)
                    .disabled(
                        pqState.isBusy
                            || session.isNetworkBlocked
                            || session.pqAddressInput
                                .trimmingCharacters(in: .whitespacesAndNewlines)
                                .isEmpty
                    )
                    .fixedSize()

                    if pqState.isBusy {
                        Button("Cancel") { session.cancelPQCoverageCheck() }
                            .buttonStyle(.cloakPush)
                            .controlSize(.small)
                            .fixedSize()
                    }
                    Spacer()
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
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .contentMargins(.top, 8, for: .scrollContent)
    }

    @ViewBuilder
    private func pqCoverageReportView(_ report: PQCoverageReportDTO) -> some View {
        LazyVGrid(columns: Self.pillGrid, alignment: .leading, spacing: 6) {
            ShieldedWalletPill(
                words: "\(report.protectedCount)/\(report.totalChains) Chains Protected",
                color: report.protectedCount == report.totalChains
                    ? .green
                    : (report.protectedCount > 0 ? .orange : .secondary),
                flexible: true
            )
            if report.contestedCount > 0 {
                ShieldedWalletPill(
                    words: "\(report.contestedCount) Contested Dispute",
                    color: .red,
                    flexible: true
                )
            }
        }
        if report.contestedCount > 0 {
            ShieldedWalletProblemText(
                message: "Contested recovery entry detected! Review on-chain rotation history immediately."
            )
        }
        ForEach(report.chains) { chain in
            VStack(alignment: .leading, spacing: 3) {
                HStack(alignment: .top, spacing: 8) {
                    Text("\(chain.chainName) (\(chain.accountKind))")
                        .font(.callout.weight(.medium))
                        .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                    pqChainPill(chain)
                }
                if let err = chain.error {
                    Text(err)
                        .font(.caption2)
                        .foregroundStyle(.orange)
                        .fixedSize(horizontal: false, vertical: true)
                } else if chain.registered {
                    let mode = chain.permanent ? "Permanent" : "Rotatable (7d seal)"
                    let commit = chain.commitment.map { "\($0.prefix(12))…\($0.suffix(6))" } ?? "—"
                    Text("\(chain.algorithm) · \(mode) · nonce \(chain.nonce) · commit \(commit)")
                        .font(.caption2.monospaced())
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                } else {
                    Text("No ERC-8810 ML-DSA-44 backup registered on \(chain.chainName).")
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                }
            }
            .padding(.vertical, 2)
        }
    }

    private func pqChainPill(_ chain: PQChainStatusDTO) -> some View {
        let color: Color = switch chain.status {
        case "protected": .green
        case "contested": .red
        case "error": .orange
        default: .secondary
        }
        let label = switch chain.status {
        case "protected": "Protected"
        case "contested": "Contested"
        case "error": "RPC Error"
        default: "Unregistered"
        }
        return ShieldedWalletPill(words: label, color: color, flexible: true)
    }

    private func weiLabel(_ wei: UInt128) -> some View {
        let raw = "\(wei) wei"
        return Text(raw)
            .font(.caption2.monospaced())
            .foregroundStyle(.secondary)
            .lineLimit(1)
            .truncationMode(.middle)
            .help(raw)
    }

    private static func plural(_ count: Int, _ singular: String) -> String {
        "\(count.formatted()) \(count == 1 ? singular : singular + "s")"
    }
}
#endif
