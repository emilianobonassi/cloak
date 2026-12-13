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
                }.pickerStyle(.segmented).labelsHidden().frame(maxWidth: 360)
                ShieldedWalletPill(words: "Dev Preview · Offline", color: .orange)
                Spacer()
            }.padding(.horizontal, 16).padding(.vertical, 8)
            Divider()
            switch session.selectedTab {
            case .starfish: starfishView
            case .swarm: swarmView
            case .payPQ: payAndPQView
            }
        }
    }

    private var starfishView: some View {
        Form {
            Section("STARFISH V2 · Dual-Leg Yield Privacy Pool") {
                LabeledContent("Proof Legs") {
                    HStack(spacing: 6) {
                        ShieldedWalletPill(words: "Ziren (Hash / WHIR)", color: .green)
                        ShieldedWalletPill(words: "SP1 (Groth16 BN254)", color: .blue)
                    }
                }
                LabeledContent("Alpha Caps (10 bps exit fee stays in pool)") {
                    HStack(spacing: 6) { ForEach(TacitAsset.allCases) { ShieldedWalletPill(words: "\($0.rawValue) \($0.alphaCapLabel)", color: .secondary) } }
                }
                if let q = session.registry?.quantumStatusNotice {
                    Text("PQAI Scope (docs/QUANTUM-STATUS.md): \(q)").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
            }

            Section("Offline Successor Migration Archive Verifier") {
                Text("Checks canonical SHA-256 `tacit-v2-list` commitments, state chain, and `u128` totals completely offline. Does NOT verify SP1 or Ziren ZK proofs.").font(.caption).foregroundStyle(.secondary)
                TextEditor(text: $session.archiveInput).font(.system(.caption, design: .monospaced)).frame(minHeight: 80, maxHeight: 130).privacySensitive()
                HStack {
                    Button("Verify Archive Offline") { session.verifyArchive() }.buttonStyle(.cloakProminent).controlSize(.small)
                        .disabled(session.archiveInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || session.verifyingArchive)
                    Button("Clear") { session.archiveInput = ""; session.archiveFilter = "" }.buttonStyle(.cloakPush).controlSize(.small)
                    Spacer(); if session.verifyingArchive { ProgressView().controlSize(.small) }
                }
                if let err = session.archiveError { ShieldedWalletProblemText(message: err) }
                if let r = session.archiveReport {
                    HStack(spacing: 8) {
                        ShieldedWalletPill(words: r.example ? "Example (31337)" : "Mainnet (1)", color: r.example ? .purple : .green)
                        Text("\(r.blockCount) blocks · \(r.moves.count) moves · Proofs not verified").font(.caption).foregroundStyle(.secondary)
                    }
                    if !r.moves.isEmpty {
                        TextField("Filter bookmark, destination, or item…", text: $session.archiveFilter).textFieldStyle(.roundedBorder).privacySensitive()
                        ForEach(session.filteredArchiveMoves.prefix(20)) { m in
                            VStack(alignment: .leading, spacing: 2) {
                                HStack { Text("Block \(m.block) · #\(m.position)").font(.caption.weight(.semibold)).monospacedDigit(); Spacer(); ShieldedCopyButton(text: m.bookmark, sensitive: false, label: "Copy bookmark") }
                                ShieldedWalletAddress(address: m.destination, sensitive: false)
                                Text(m.totals.map { "\($0.key): \($0.value)" }.sorted().joined(separator: " · ")).font(.caption2.monospaced()).foregroundStyle(.secondary)
                            }
                        }
                    }
                }
            }

            if let contracts = session.registry?.contracts, !contracts.isEmpty {
                Section {
                    DisclosureGroup("Verified Ethereum Mainnet Contracts (\(contracts.count))", isExpanded: $showContracts) {
                        ForEach(contracts) { c in
                            VStack(alignment: .leading, spacing: 2) {
                                HStack { Text(c.label).font(.callout.weight(.medium)); ShieldedWalletPill(words: c.category, color: .secondary); Spacer(); ShieldedWalletAddress(address: c.address, sensitive: false) }
                                Text(c.note).font(.caption).foregroundStyle(.secondary)
                            }
                        }
                    }
                }
            }
        }.formStyle(.grouped).scrollContentBackground(.hidden).contentMargins(.top, 8, for: .scrollContent)
    }

    private var swarmView: some View {
        let pre = session.currentPreFlight()
        return Form {
            Section("Local Prover & Swarm Node (tacit.finance/prove)") {
                LabeledContent("tacit-prover (127.0.0.1:47815)") {
                    HStack(spacing: 8) {
                        ShieldedWalletPill(words: session.localProverReachable ? "Healthy" : "Not Detected", color: session.localProverReachable ? .green : .secondary)
                        Button("Check Health") { session.probeLocalProver() }.controlSize(.small).buttonStyle(.cloakPush).disabled(session.probingProver)
                    }
                }
                Text(session.localProverStatus).font(.caption).foregroundStyle(.secondary)
                Text("Zero automatic background polling. SP1 v6.1.0 (`6.2 GB` verifier) runs via local `tacit-prover-v0.7.1` or a paired Linux CUDA companion; CreateX `CREATE3` salt mining and payout submission bind once the Multi-Chain Wallet rail lands.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }

            Section("BLS12-381 Phase-1 Circuit Ceremony Pre-Flight") {
                LabeledContent("Host Readiness") {
                    HStack(spacing: 6) {
                        ShieldedWalletPill(words: pre.diskReady ? "Disk ≥ 22 GB" : "Low Disk (< 22 GB)", color: pre.diskReady ? .green : .red)
                        ShieldedWalletPill(words: pre.cpuReady ? "\(pre.cpuCores) CPU Cores" : "Low CPU", color: pre.cpuReady ? .green : .orange)
                        ShieldedWalletPill(words: pre.qosReady ? "QoS Ready (AC · Cool)" : "QoS Paused", color: pre.qosReady ? .green : .orange)
                    }
                }
                if let pause = pre.qosPauseReason { Text(pause).font(.caption).foregroundStyle(.orange) }
                LabeledContent("Pinned darwin-arm64 SHA-256") { ShieldedWalletAddress(address: TacitCeremonyPreFlight.pinnedDarwinArm64Sha256, sensitive: false) }
                if let d = session.registry?.ceremonyTransportDisclosure { Text(d).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
                Toggle("I understand the ceremony streams ~20 GB over raw HTTP (136.36.139.116:18518) authenticated by the pinned Ed25519 coordinator key.", isOn: $session.ceremonyTransportOptIn).toggleStyle(.checkbox).font(.caption)
            }
        }.formStyle(.grouped).scrollContentBackground(.hidden).contentMargins(.top, 8, for: .scrollContent)
    }

    private var payAndPQView: some View {
        Form {
            Section("Local Pay Draft (Offline Format Check Only)") {
                Text("Formats a local review line offline via ShieldedAmount. Holds zero keys, makes zero network calls, and clears on sleep, hide, lock, or rail switch.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                Picker("Asset", selection: $session.payAsset) { ForEach(TacitAsset.allCases) { Text($0.rawValue).tag($0) } }.onChange(of: session.payAsset) { _, _ in session.rebuildPayDraft() }
                TextField("Amount (e.g. 0.25)", text: $session.payAmount).textFieldStyle(.roundedBorder).privacySensitive().onChange(of: session.payAmount) { _, _ in session.rebuildPayDraft() }
                TextField("Optional local review note", text: $session.payMemo).textFieldStyle(.roundedBorder).privacySensitive().onChange(of: session.payMemo) { _, _ in session.rebuildPayDraft() }
                if let err = session.payError { ShieldedWalletProblemText(message: err) }
                if let draft = session.payDraft {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(draft.previewLine).font(.callout.monospaced()).textSelection(.enabled).privacySensitive()
                        HStack { ShieldedCopyButton(text: draft.previewLine, sensitive: true, label: "Copy draft (30s)"); Spacer(); Text("\(draft.baseUnits) wei").font(.caption2.monospaced()).foregroundStyle(.secondary) }
                    }
                }
            }

            Section("ERC-8810 PQRecoveryRegistry (ML-DSA-44)") {
                LabeledContent("Registry Contract") { ShieldedWalletAddress(address: TacitCeremonyPreFlight.erc8810RegistryAddress, sensitive: false) }
                Text("Unlike tacit.finance/pq in a browser, Cloak never asks you to paste a 24-word seed into a web textarea. Multi-chain Ethereum/Base/Arbitrum/OP queries and 1-click Keychain ML-DSA-44 signing bind via the Multi-Chain Wallet rail (Workstream A).").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
        }.formStyle(.grouped).scrollContentBackground(.hidden).contentMargins(.top, 8, for: .scrollContent)
    }
}
#endif
