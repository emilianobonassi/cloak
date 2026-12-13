#if CLOAK_DEV_PRIVATE_FUNDS
import CloakChat
import SwiftUI

struct TacitWorkspaceView: View {
    @State private var session = TacitPreviewSession.shared
    @State private var showContracts = false

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Picker("Tacit Section", selection: $session.selectedTab) {
                    ForEach(TacitPreviewSession.Tab.allCases) { Text($0.rawValue).tag($0) }
                }
                .pickerStyle(.segmented).labelsHidden().frame(maxWidth: 460)
                ShieldedWalletPill(words: "Dev Preview · Read-Only", color: .orange)
                Spacer()
                Button {
                    session.refreshLiveStatus()
                } label: {
                    if session.refreshingLive { ProgressView().controlSize(.small) }
                    else { Label("Refresh Live", systemImage: "arrow.clockwise") }
                }
                .controlSize(.small).buttonStyle(.cloakPush).disabled(session.refreshingLive)
            }
            .padding(.horizontal, 16).padding(.vertical, 8)
            Divider()
            switch session.selectedTab {
            case .starfish: starfishView
            case .swarm: swarmView
            case .pq: pqRecoveryView
            case .pay: payDraftView
            }
        }
        .onAppear { session.loadRegistry() }
    }

    // MARK: - STARFISH V2 Tab
    private var starfishView: some View {
        Form {
            if let notice = session.networkNotice {
                Section { ShieldedWalletProblemText(message: notice) }
            }
            Section("STARFISH V2 · Dual-Leg Yield Privacy Pool") {
                if let live = session.starfishLive {
                    LabeledContent("Blocks Landed") { Text("#\(live.height.formatted())").monospacedDigit().fontWeight(.semibold) }
                    LabeledContent("Queue (Forced / Done)") { Text("\(live.queued) / \(live.queueDone)").monospacedDigit() }
                    LabeledContent("Proof Legs") {
                        HStack(spacing: 6) {
                            ForEach(TacitStarfishABI.legsStatus(disabledMask: live.disabledMask), id: \.name) { leg in
                                ShieldedWalletPill(words: "\(leg.name): \(leg.active ? "Active" : "Dropped")", color: leg.active ? .green : .orange)
                            }
                            if live.frozen { ShieldedWalletPill(words: "Exodus Frozen", color: .red) }
                        }
                    }
                    LabeledContent("Route") {
                        Text(live.viaTor ? "Tor Isolated · \(live.fetchedAt.formatted(date: .omitted, time: .shortened))" : "Direct HTTPS · \(live.fetchedAt.formatted(date: .omitted, time: .shortened))")
                            .font(.caption).foregroundStyle(.secondary)
                    }
                    ForEach(live.assets) { row in
                        VStack(alignment: .leading, spacing: 4) {
                            HStack {
                                Text(row.asset.rawValue).fontWeight(.semibold)
                                Spacer()
                                Text("\(TacitStarfishABI.formatUnits(row.inChainUnits, symbol: row.asset.rawValue)) / \(TacitStarfishABI.formatUnits(row.capUnits, symbol: row.asset.rawValue))")
                                    .font(.callout).monospacedDigit()
                            }
                            ProgressView(value: row.capFraction)
                            Text("Share price \(row.sharePrice, format: .number.precision(.fractionLength(6))) · 10 bps exit fee stays in pool")
                                .font(.caption).foregroundStyle(.secondary).monospacedDigit()
                        }.padding(.vertical, 2)
                    }
                } else {
                    Text("Click Refresh Live to read TacitBlocksV2 state over Tor (block height, Ziren + SP1 legs, ETH/TAC/DAI/wstETH alpha caps & compounding share prices). Zero private keys required.")
                        .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    HStack(spacing: 8) {
                        ForEach(TacitAsset.allCases) { a in ShieldedWalletPill(words: "\(a.rawValue) cap \(a.alphaCapLabel)", color: .secondary) }
                    }
                }
                if let qNotice = session.registry?.quantumStatusNotice {
                    VStack(alignment: .leading, spacing: 4) {
                        Label("PQAI Security Scope (docs/QUANTUM-STATUS.md)", systemImage: "info.circle").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                        Text(qNotice).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }.padding(.top, 4)
                }
            }

            Section("Offline Successor Migration Archive Verifier") {
                Text("Checks canonical SHA-256 `tacit-v2-list` commitments, contiguous state chain, and `u128` migration totals completely offline. Does NOT verify SP1 or Ziren ZK proofs.")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                TextEditor(text: $session.archiveInput)
                    .font(.system(.caption, design: .monospaced))
                    .frame(minHeight: 84, maxHeight: 140)
                    .privacySensitive()
                HStack {
                    Button("Verify Archive Offline") { session.verifyArchive() }
                        .buttonStyle(.cloakProminent).controlSize(.small)
                        .disabled(session.archiveInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || session.verifyingArchive)
                    Button("Clear") { session.archiveInput = ""; session.archiveFilter = "" }
                        .buttonStyle(.cloakPush).controlSize(.small)
                    Spacer()
                    if session.verifyingArchive { ProgressView().controlSize(.small) }
                }
                if let err = session.archiveError { ShieldedWalletProblemText(message: err) }
                if let report = session.archiveReport {
                    HStack(spacing: 8) {
                        ShieldedWalletPill(words: report.example ? "Example Archive (31337)" : "Mainnet Archive (1)", color: report.example ? .purple : .green)
                        Text("\(report.blockCount) blocks · \(report.moves.count) moves · Proofs not verified").font(.caption).foregroundStyle(.secondary)
                    }
                    if !report.moves.isEmpty {
                        TextField("Filter by bookmark, destination, or item…", text: $session.archiveFilter).textFieldStyle(.roundedBorder).privacySensitive()
                        ForEach(session.filteredArchiveMoves.prefix(20)) { move in
                            VStack(alignment: .leading, spacing: 3) {
                                HStack {
                                    Text("Block \(move.block) · #\(move.position)").font(.caption.weight(.semibold)).monospacedDigit()
                                    Spacer()
                                    ShieldedCopyButton(text: move.bookmark, sensitive: false, label: "Copy bookmark")
                                }
                                ShieldedWalletAddress(address: move.destination, sensitive: false)
                                Text(move.totals.map { "\($0.key): \($0.value)" }.sorted().joined(separator: " · "))
                                    .font(.caption2.monospaced()).foregroundStyle(.secondary)
                            }.padding(.vertical, 2)
                        }
                    }
                }
            }

            if let contracts = session.registry?.contracts, !contracts.isEmpty {
                Section {
                    DisclosureGroup("Verified Ethereum Mainnet Contracts (\(contracts.count))", isExpanded: $showContracts) {
                        ForEach(contracts) { item in
                            VStack(alignment: .leading, spacing: 2) {
                                HStack {
                                    Text(item.label).font(.callout.weight(.medium))
                                    ShieldedWalletPill(words: item.category, color: .secondary)
                                    Spacer()
                                    ShieldedWalletAddress(address: item.address, sensitive: false)
                                }
                                Text(item.note).font(.caption).foregroundStyle(.secondary)
                            }.padding(.vertical, 2)
                        }
                    }
                }
            }
        }.formStyle(.grouped).scrollContentBackground(.hidden).contentMargins(.top, 8, for: .scrollContent)
    }

    // MARK: - Swarm Node Tab (tacit.finance/prove)
    private var swarmView: some View {
        let pre = session.currentPreFlight()
        return Form {
            if let notice = session.networkNotice {
                Section { ShieldedWalletProblemText(message: notice) }
            }
            Section("Tacit Swarm Overview (tacit.finance/prove)") {
                if let p = session.poolStats {
                    LabeledContent("Proofs Today / 24h") { Text("\(p.doneToday.formatted()) / \(p.done24h.formatted()) · \(p.minersToday) active provers").monospacedDigit() }
                    LabeledContent("Queue / Leased") { Text("\(p.queued) queued · \(p.leased) leased · \(p.workToday) total work").monospacedDigit() }
                } else {
                    Text("Click Refresh Live to fetch current Swarm proof queue, salt network hash rate, and BLS12-381 ceremony head over Tor.").font(.callout).foregroundStyle(.secondary)
                }
                if let s = session.saltStats {
                    LabeledContent("Salt Network") { Text("\(s.today.miners) miners · \(s.today.shares.formatted()) shares · min \(s.minBits) bits").monospacedDigit() }
                }
            }

            Section("Local Prover & Remote CUDA Companion") {
                LabeledContent("tacit-prover (127.0.0.1:47815)") {
                    HStack(spacing: 8) {
                        ShieldedWalletPill(words: session.localProverReachable ? "Healthy" : "Idle / Not Detected", color: session.localProverReachable ? .green : .secondary)
                        Button("Check Health") { session.probeLocalProver() }
                            .controlSize(.small).buttonStyle(.cloakPush).disabled(session.probingProver)
                    }
                }
                Text(session.localProverStatus).font(.caption).foregroundStyle(.secondary)
                Text("SP1 v6.1.0 (`6.2 GB` verifier setup) runs locally via `tacit-prover-v0.7.1`, or delegates heavy Groth16 / Ziren block proving to a paired Linux CUDA companion.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }

            Section("Native CREATE2 Vanity Salt Miner (ServingQoS-Guarded)") {
                HStack(spacing: 10) {
                    if session.minerRunning {
                        Button("Pause Miner") { session.stopSaltMining() }.buttonStyle(.cloakPush)
                        ProgressView().controlSize(.small)
                    } else {
                        Button("Start Native Miner") { session.startSaltMining() }.buttonStyle(.cloakProminent)
                    }
                    ShieldedWalletPill(words: pre.qosReady ? "QoS Ready (AC · Cool)" : "QoS Guard Active", color: pre.qosReady ? .green : .orange)
                    Spacer()
                    if session.minerTotalChecked > 0 {
                        Text("\(UInt64(max(0, session.minerSaltsPerSec.isFinite ? session.minerSaltsPerSec.rounded() : 0)).formatted()) salts/s · \(session.minerTotalChecked.formatted()) checked")
                            .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                    }
                }
                if let pause = session.minerPauseReason ?? pre.qosPauseReason {
                    Text(pause).font(.caption).foregroundStyle(.orange)
                }
                if let bestAddr = session.minerBestAddress {
                    LabeledContent("Best Address (\(session.minerBestZeroBytes) leading zero bytes)") {
                        ShieldedWalletAddress(address: bestAddr, sensitive: false)
                    }
                }
                if let bestSalt = session.minerBestSalt {
                    LabeledContent("Matching Salt") { ShieldedWalletAddress(address: bestSalt, sensitive: false) }
                }
            }

            Section("BLS12-381 Phase-1 Circuit Ceremony") {
                if let head = session.ceremonyHead {
                    LabeledContent("Live Queue") {
                        Text(head.closed ? "Closed" : "Contribution #\(head.index) · \(head.queue) queued · \((Double(head.size) / 1_000_000_000), format: .number.precision(.fractionLength(1))) GB")
                            .monospacedDigit()
                    }
                }
                LabeledContent("Pre-Flight Checks") {
                    HStack(spacing: 6) {
                        ShieldedWalletPill(words: pre.diskReady ? "Disk ≥ 22 GB" : "Low Disk (< 22 GB)", color: pre.diskReady ? .green : .red)
                        ShieldedWalletPill(words: pre.cpuReady ? "\(pre.cpuCores) CPU Cores" : "Low CPU", color: pre.cpuReady ? .green : .orange)
                    }
                }
                LabeledContent("Pinned darwin-arm64 SHA-256") {
                    ShieldedWalletAddress(address: TacitCeremonyPreFlight.pinnedDarwinArm64Sha256, sensitive: false)
                }
                if let disclosure = session.registry?.ceremonyTransportDisclosure {
                    Text(disclosure).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                Toggle("I understand the ceremony streams ~20 GB over raw HTTP (136.36.139.116:18518) authenticated by the pinned Ed25519 coordinator key.", isOn: $session.ceremonyTransportOptIn)
                    .toggleStyle(.checkbox).font(.caption)
                Toggle("Prevent Mac Idle Sleep During Ceremony (IOPMAssertion)", isOn: Binding(
                    get: { session.ceremonyWakeLockActive },
                    set: { session.setCeremonyWakeLock($0) }
                )).disabled(!pre.readyToRun && !session.ceremonyWakeLockActive)
            }
        }.formStyle(.grouped).scrollContentBackground(.hidden).contentMargins(.top, 8, for: .scrollContent)
    }

    // MARK: - ERC-8810 Post-Quantum Recovery Tab
    private var pqRecoveryView: some View {
        Form {
            Section("ERC-8810 PQRecoveryRegistry (ML-DSA-44)") {
                LabeledContent("Registry Contract") { ShieldedWalletAddress(address: TacitERC8810.registryAddress, sensitive: false) }
                if let stats = session.pqStats {
                    LabeledContent("Network Coverage") {
                        Text("\(stats.accounts) accounts · \(stats.registrations) registrations · \(stats.contested) contested").monospacedDigit()
                    }
                }
                Text("Unlike tacit.finance/pq in a browser, Cloak never asks you to paste a 24-word recovery seed into a web textarea. This preview checks multi-chain ERC-8810 registration state read-only; 1-click Keychain ML-DSA-44 registration binds once the Multi-Chain Wallet rail lands.")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }

            Section("Multi-Chain Registration Check (Ethereum · Base · Arbitrum · OP)") {
                HStack(spacing: 8) {
                    TextField("0x… Ethereum address", text: $session.pqLookupAddress)
                        .textFieldStyle(.roundedBorder).font(.system(.body, design: .monospaced)).privacySensitive()
                    Button("Check Chains") { session.lookupPQCoverage() }
                        .buttonStyle(.cloakProminent).controlSize(.small)
                        .disabled(session.pqLookupAddress.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || session.pqLookupLoading)
                }
                if session.pqLookupLoading { ProgressView("Checking 4 chains…").controlSize(.small) }
                if let err = session.pqLookupError { ShieldedWalletProblemText(message: err) }
                ForEach(session.pqLookupRows) { row in
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(row.chain.name).fontWeight(.medium)
                            if let kind = row.codeKind { Text("Account type: \(kind)").font(.caption).foregroundStyle(.secondary) }
                        }
                        Spacer()
                        if let err = row.error {
                            ShieldedWalletPill(words: err, color: .orange)
                        } else if let entry = row.entry, entry.registered {
                            ShieldedWalletPill(words: entry.permanent ? "Registered · Permanent" : "Registered · Nonce \(entry.nonce)", color: .green)
                        } else {
                            ShieldedWalletPill(words: "Not Registered", color: .secondary)
                        }
                    }
                }
            }
        }.formStyle(.grouped).scrollContentBackground(.hidden).contentMargins(.top, 8, for: .scrollContent)
    }

    // MARK: - Local Offline Pay Draft Tab
    private var payDraftView: some View {
        Form {
            Section("Local Pay Draft (Offline Format Check Only)") {
                Text("Formats and validates a local review line completely offline. Holds zero keys, makes zero network calls, and clears automatically when Cloak sleeps, hides, locks, or switches rails.")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                Picker("Asset", selection: $session.payAsset) {
                    ForEach(TacitAsset.allCases) { Text($0.rawValue).tag($0) }
                }
                .onChange(of: session.payAsset) { _, _ in session.rebuildPayDraft() }
                TextField("Amount (e.g. 0.25)", text: $session.payAmount)
                    .textFieldStyle(.roundedBorder).privacySensitive()
                    .onChange(of: session.payAmount) { _, _ in session.rebuildPayDraft() }
                TextField("Optional local review note", text: $session.payMemo)
                    .textFieldStyle(.roundedBorder).privacySensitive()
                    .onChange(of: session.payMemo) { _, _ in session.rebuildPayDraft() }
                if let err = session.payError { ShieldedWalletProblemText(message: err) }
                if let draft = session.payDraft {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(draft.previewLine).font(.callout.monospaced()).textSelection(.enabled).privacySensitive()
                        HStack {
                            ShieldedCopyButton(text: draft.previewLine, sensitive: true, label: "Copy draft (30s)")
                            Spacer()
                            Text("\(draft.baseUnits) wei").font(.caption2.monospaced()).foregroundStyle(.secondary)
                        }
                    }.padding(.vertical, 4)
                }
            }
        }.formStyle(.grouped).scrollContentBackground(.hidden).contentMargins(.top, 8, for: .scrollContent)
    }
}
#endif
