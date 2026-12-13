#if CLOAK_DEV_PRIVATE_FUNDS
import CloakChat
import SwiftUI

struct TacitWorkspaceView: View {
    @State private var session = TacitPreviewSession.shared
    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    @State private var breakUI = BreakUIStore.shared
    private var activeFixture: TacitBreakUIFixture? { breakUI.tacitFixture }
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
    private var effectiveArchiveState: TacitPreviewSession.ArchiveState { session.archiveState }
    private var effectiveProverState: TacitPreviewSession.ProverState { session.proverState }
    private var effectivePreFlight: TacitCeremonyPreFlight { session.currentPreFlight() }
    private var effectiveRegistry: TacitRegistrySnapshotDTO? { session.registry }
    private var effectivePayDraft: TacitPayDraft? { session.payDraft }
    private var effectivePayError: String? { session.payError }
    #endif
    @State private var showContracts = false
    @State private var visibleMoveLimit = 20

    private static let pillGrid = [
        GridItem(.adaptive(minimum: 120), spacing: 6, alignment: .leading)
    ]

    var body: some View {
        VStack(spacing: 0) {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 10) {
                    tabPicker
                    ShieldedWalletPill(words: "Dev Preview · Offline", color: .orange)
                    Spacer()
                }
                VStack(alignment: .leading, spacing: 6) {
                    tabPicker
                    ShieldedWalletPill(words: "Dev Preview · Offline", color: .orange)
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
            Divider()
            switch session.selectedTab {
            case .starfish:
                starfishView
            case .swarm:
                swarmView
            case .payPQ:
                payAndPQView
            }
        }
        .task {
            session.ensureRegistryLoaded()
        }
        .onChange(of: PrivateFundsLifecycle.shared.sessionGeneration) { _, _ in
            showContracts = false
            visibleMoveLimit = 20
        }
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

    private var starfishView: some View {
        Form {
            Section("STARFISH V2 · Dual-Leg Yield Privacy Pool") {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Proof Legs")
                        .font(.callout.weight(.medium))
                    LazyVGrid(columns: Self.pillGrid, alignment: .leading, spacing: 6) {
                        ShieldedWalletPill(
                            words: "Ziren (Hash / WHIR)",
                            color: .green,
                            flexible: true
                        )
                        ShieldedWalletPill(
                            words: "SP1 (Groth16 BN254)",
                            color: .blue,
                            flexible: true
                        )
                    }
                }
                VStack(alignment: .leading, spacing: 6) {
                    Text("Alpha Caps (10 bps exit fee stays in pool)")
                        .font(.callout.weight(.medium))
                        .fixedSize(horizontal: false, vertical: true)
                    LazyVGrid(columns: Self.pillGrid, alignment: .leading, spacing: 6) {
                        ForEach(TacitAsset.allCases) { asset in
                            ShieldedWalletPill(
                                words: "\(asset.rawValue) \(asset.alphaCapLabel)",
                                color: .secondary,
                                flexible: true
                            )
                        }
                    }
                }
                let notice = effectiveRegistry?.quantumStatusNotice
                    ?? TacitPreviewSession.fallbackQuantumNotice
                Text(verbatim: "PQAI Scope (docs/QUANTUM-STATUS.md): \(notice)")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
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

                HStack(spacing: 8) {
                    Button("Verify Archive Offline") {
                        visibleMoveLimit = 20
                        session.verifyArchive()
                    }
                    .buttonStyle(.cloakProminent)
                    .controlSize(.small)
                    .disabled(
                        session.archiveInput
                            .trimmingCharacters(in: .whitespacesAndNewlines)
                            .isEmpty
                            || effectiveArchiveState.isVerifying
                    )

                    Button("Clear") {
                        visibleMoveLimit = 20
                        session.clearArchive()
                    }
                    .buttonStyle(.cloakPush)
                    .controlSize(.small)

                    Spacer()

                    if !session.archiveInput.isEmpty {
                        let bytes = session.archiveInput.utf8.count
                        Text("\(bytes.formatted()) B / 1 MiB")
                            .font(.caption2)
                            .monospacedDigit()
                            .foregroundStyle(bytes > 1_048_576 ? .red : .secondary)
                    }
                    if effectiveArchiveState.isVerifying {
                        ProgressView()
                            .controlSize(.small)
                    }
                }

                switch effectiveArchiveState {
                case .idle, .verifying:
                    EmptyView()
                case .failed(let error):
                    ShieldedWalletProblemText(message: error)
                case .verified(let report):
                    archiveReportView(report)
                }
            }

            Section {
                let contracts = effectiveRegistry?.contracts ?? []
                if contracts.isEmpty {
                    Text("Contract registry unavailable in this snapshot.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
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

    @ViewBuilder
    private func archiveReportView(_ report: StarfishArchiveReportDTO) -> some View {
        let filtered = session.filteredMoves(from: report.moves)
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 8) {
                archiveBadge(report)
                archiveSummaryText(report)
            }
            VStack(alignment: .leading, spacing: 4) {
                archiveBadge(report)
                archiveSummaryText(report)
            }
        }
        if report.moves.isEmpty {
            Text("No migration moves in this archive.")
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        } else {
            TextField("Filter bookmark, destination, or item…", text: $session.archiveFilter)
                .textFieldStyle(.roundedBorder)
                .privacySensitive()
                .onChange(of: session.archiveFilter) { _, _ in
                    visibleMoveLimit = 20
                }
            if filtered.isEmpty {
                Text(verbatim: "No moves match “\(session.archiveFilter)”.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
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
                        let totalsLine = move.totals
                            .map { "\($0.key): \($0.value) units" }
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
                        Button("Show 20 more") {
                            visibleMoveLimit += 20
                        }
                        .controlSize(.small)
                        .buttonStyle(.cloakPush)
                        .fixedSize()
                    }
                }
            }
        }
    }

    private func archiveBadge(_ report: StarfishArchiveReportDTO) -> some View {
        ShieldedWalletPill(
            words: report.example ? "Example (31337)" : "Mainnet (1)",
            color: report.example ? .purple : .green
        )
    }

    private func archiveSummaryText(_ report: StarfishArchiveReportDTO) -> some View {
        let summary =
            "\(Self.plural(report.blockCount, "block")) · "
            + "\(Self.plural(report.moves.count, "move")) · Proofs not verified"
        return Text(summary)
            .font(.caption)
            .foregroundStyle(.secondary)
            .monospacedDigit()
            .fixedSize(horizontal: false, vertical: true)
    }

    private var swarmView: some View {
        let pre = effectivePreFlight
        let prover = effectiveProverState
        return Form {
            Section("Local Prover & Swarm Node (tacit.finance/prove)") {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 8) {
                        Text("tacit-prover (127.0.0.1:47815)")
                            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                        proverControls(prover)
                    }
                    VStack(alignment: .leading, spacing: 6) {
                        Text("tacit-prover (127.0.0.1:47815)")
                        proverControls(prover)
                    }
                }
                Text(prover.statusText)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                Text(
                    "Zero automatic background polling. SP1 v6.1.0 (`6.2 GB` verifier) runs via "
                        + "local `tacit-prover-v0.7.1` or a paired Linux CUDA companion; CreateX "
                        + "`CREATE3` salt mining and payout submission bind once the Multi-Chain "
                        + "Wallet rail lands."
                )
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            }

            Section("BLS12-381 Phase-1 Circuit Ceremony Pre-Flight") {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Host Readiness")
                        .font(.callout.weight(.medium))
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
                }
                if let pause = pre.qosPauseReason {
                    Text(pause)
                        .font(.caption)
                        .foregroundStyle(.orange)
                        .fixedSize(horizontal: false, vertical: true)
                }
                LabeledContent("Pinned darwin-arm64 SHA-256") {
                    let sha = TacitCeremonyPreFlight.pinnedDarwinArm64Sha256
                    HStack(spacing: 4) {
                        Text("\(sha.prefix(8))…\(sha.suffix(8))")
                            .font(.caption.monospaced())
                            .help(sha)
                        ShieldedCopyButton(text: sha, sensitive: false)
                            .buttonStyle(.borderless)
                    }
                }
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
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .contentMargins(.top, 8, for: .scrollContent)
    }

    private func proverControls(_ prover: TacitPreviewSession.ProverState) -> some View {
        let label = prover.isHealthy
            ? "Healthy"
            : (prover.isProbing ? "Checking…" : "Not Detected")
        return HStack(spacing: 8) {
            ShieldedWalletPill(words: label, color: prover.isHealthy ? .green : .secondary)
            Button("Check Health") {
                session.probeLocalProver()
            }
            .controlSize(.small)
            .buttonStyle(.cloakPush)
            .disabled(prover.isProbing)
            .fixedSize()
        }
    }

    private var payAndPQView: some View {
        Form {
            Section("Local Pay Draft (Offline Format Check Only)") {
                Text(
                    "Formats a local review line offline via ShieldedAmount. Holds zero keys, "
                        + "makes zero network calls, and clears on sleep, hide, lock, or rail switch."
                )
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)

                Picker("Asset", selection: $session.payAsset) {
                    ForEach(TacitAsset.allCases) { asset in
                        Text(asset.rawValue).tag(asset)
                    }
                }
                .onChange(of: session.payAsset) { _, _ in
                    session.rebuildPayDraft()
                }

                TextField("Amount (e.g. 0.25)", text: $session.payAmount)
                    .textFieldStyle(.roundedBorder)
                    .privacySensitive()
                    .onChange(of: session.payAmount) { _, _ in
                        session.rebuildPayDraft()
                    }

                HStack(spacing: 8) {
                    TextField("Optional local review note", text: $session.payMemo)
                        .textFieldStyle(.roundedBorder)
                        .privacySensitive()
                        .onChange(of: session.payMemo) { _, _ in
                            session.rebuildPayDraft()
                        }
                    if !session.payMemo.isEmpty {
                        Text("\(session.payMemo.count)/120")
                            .font(.caption2)
                            .monospacedDigit()
                            .foregroundStyle(session.payMemo.count > 120 ? .red : .secondary)
                            .fixedSize()
                    }
                }

                if let error = effectivePayError {
                    ShieldedWalletProblemText(message: error)
                }

                if let draft = effectivePayDraft {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(draft.previewLine)
                            .font(.callout.monospaced())
                            .textSelection(.enabled)
                            .privacySensitive()
                            .fixedSize(horizontal: false, vertical: true)

                        ViewThatFits(in: .horizontal) {
                            HStack(spacing: 8) {
                                ShieldedCopyButton(
                                    text: draft.previewLine,
                                    sensitive: true,
                                    label: "Copy draft (30s)"
                                )
                                .fixedSize()
                                Spacer()
                                weiLabel(draft.baseUnits)
                            }
                            VStack(alignment: .leading, spacing: 4) {
                                ShieldedCopyButton(
                                    text: draft.previewLine,
                                    sensitive: true,
                                    label: "Copy draft (30s)"
                                )
                                .fixedSize()
                                weiLabel(draft.baseUnits)
                            }
                        }
                    }
                }
            }

            Section("ERC-8810 PQRecoveryRegistry (ML-DSA-44)") {
                LabeledContent("Registry Contract") {
                    ShieldedWalletAddress(
                        address: TacitCeremonyPreFlight.erc8810RegistryAddress,
                        sensitive: false
                    )
                }
                Text(
                    "Unlike tacit.finance/pq in a browser, Cloak never asks you to paste a "
                        + "24-word seed into a web textarea. Multi-chain Ethereum/Base/Arbitrum/OP "
                        + "queries and 1-click Keychain ML-DSA-44 signing bind via the Multi-Chain "
                        + "Wallet rail (Workstream A)."
                )
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .contentMargins(.top, 8, for: .scrollContent)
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
