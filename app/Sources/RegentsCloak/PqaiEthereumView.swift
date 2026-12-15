#if CLOAK_DEV_PRIVATE_FUNDS || DEBUG || CLOAK_SHIELDED_WALLET_DEV
import AppKit
import CloakChat
import SwiftUI

struct PqaiEthereumView: View {
    let onSelectRail: (PrivateFundsRail) -> Void
    let onExternalURL: ((URL) -> Void)?
    var initialTab: PqaiEthereumSession.Tab? = nil

    @State private var session = PqaiEthereumSession.shared
    @State private var localConfirmURL: URL?
    @State private var visibleFrames = 25
    @State private var visibleGates = 10
    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    @State private var breakUI = BreakUIStore.shared
    #endif

    private struct LocalExternalURL: Identifiable {
        let url: URL
        var id: String { url.absoluteString }
    }

    private struct ExternalLinkSpec: Identifiable {
        let title: String
        let url: String
        var id: String { title }
    }

    private struct TrackedProfileSpec: Identifiable {
        let id: String
        let dialect: String
        let detail: String
    }

    private static let daisugiLinks: [ExternalLinkSpec] = [
        .init(title: "daisugi.fyi", url: "https://daisugi.fyi"),
        .init(title: "Dora Explorer", url: "https://dora.daisugi-devnet-0.ethpandaops.io"),
        .init(title: "Devnet Faucet", url: "https://faucet.daisugi-devnet-0.ethpandaops.io"),
    ]

    private static let whirLinks: [ExternalLinkSpec] = [
        .init(title: "leanEthereum/leanPCS", url: "https://github.com/leanEthereum/leanPCS"),
        .init(title: "leanEthereum/leanVM", url: "https://github.com/leanEthereum/leanVM"),
    ]

    private static let trackedProfiles: [TrackedProfileSpec] = [
        .init(
            id: "daisugi-devnet-0-abc42c65",
            dialect: "daisugi_devnet0 · eip-8288/leanSPHINCS-leanvm-daisugi-devnet0",
            detail: "Pinned single client (Nethermind af50ed19 + Lighthouse 4b0a11e). Live EVM LeanSPHINCS verify interop proven."
        ),
        .init(
            id: "leanpcs-draft-20261206-pr15-db77697f",
            dialect: "lean_pcs_draft_pr15 · GF(2^64) / GF(2^192)",
            detail: "Upstream leanPCS WHIR rate 1/2 synthetic opening baseline (non-hiding, non-ZK prototype)."
        ),
        .init(
            id: "ethrex-eip8288-candidate-efe722b2",
            dialect: "ethrex_eip8288_candidate · eip-8288/leanSPHINCS-leanvm-v0",
            detail: "Tracked secondary client dialect for multi-client EIP-8141/8288 conformance."
        ),
    ]

    private static let hardeningRows: [(title: String, detail: String)] = [
        ("Sparkle App Updates", "3-stage EdDSA + ML-DSA-65 archive verification"),
        ("Zcash Vault Derivation", "Isolated 24-word ZIP-32 with QSK support"),
        ("EVM Execution Guards", "EIP-7702 collision guard ON · raw tail-calls BLOCKED"),
    ]

    private var display: PqaiEthereumSession.Snapshot {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let ov = breakUI.pqaiOverride { return ov }
        #endif
        return session.snapshot
    }

    private func openExternal(_ raw: String) {
        guard let url = URL(string: raw) else { return }
        if let onExternalURL {
            onExternalURL(url)
        } else {
            localConfirmURL = url
        }
    }

    var body: some View {
        let activeTab = initialTab ?? session.selectedTab
        let d = display
        VStack(spacing: 0) {
            SettingsSubTabBar(
                tabs: PqaiEthereumSession.Tab.allCases,
                selection: initialTab != nil ? .constant(activeTab) : $session.selectedTab,
                title: \.rawValue,
                showsTrafficSigil: false
            )
            Form {
                switch activeTab {
                case .daisugi:
                    daisugiSections(d)
                case .whirLab:
                    whirLabSections(d)
                case .posture:
                    postureSections(d)
                }
            }
            .id(activeTab)
            .formStyle(.grouped)
            .scrollContentBackground(.hidden)
            .contentMargins(.top, 8, for: .scrollContent)
        }
        .sheet(item: Binding<LocalExternalURL?>(
            get: { localConfirmURL.map(LocalExternalURL.init) },
            set: { localConfirmURL = $0?.url }
        )) { item in
            ExternalBrowserConfirmSheet(
                url: item.url,
                onConfirm: { NSWorkspace.shared.open(item.url) },
                onClose: { localConfirmURL = nil }
            )
        }
        .onChange(of: PrivateFundsLifecycle.shared.sessionGeneration) { _, _ in
            localConfirmURL = nil
            visibleFrames = 25
            visibleGates = 10
        }
        .textSelection(.enabled)
        .applyBreakUILayoutDirection()
    }

    // MARK: - Tab 1: Daisugi Devnet-0 (EIP-8141/8250 Frames + LeanSPHINCS)

    @ViewBuilder
    private func daisugiSections(_ d: PqaiEthereumSession.Snapshot) -> some View {
        let manifest = PqFramesDaisugiManifest.pinned
        Section {
            pqHeroCard(
                title: "Daisugi Devnet-0 · EIP-8141/8250 Frames",
                symbol: "atom",
                badge: "Devnet Only · Offline Engine",
                badgeColor: .teal,
                subtitle: PqFramesDisclosure.honestSecurityLabel,
                detail: "Layer 1 account signing and EIP-8141 Frame encoding only. Native Frames are automatically blocked on Ethereum Mainnet (1), Base (8453), and Sepolia (11155111). Zero background network calls.",
                links: Self.daisugiLinks
            )
        }

        Section("Pinned Daisugi Devnet-0 Manifest") {
            LabeledContent("Chain ID") {
                Text(verbatim: "\(manifest.chainId) (\(manifest.networkName))")
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
            }
            monoRow(
                "Account scheme",
                value: "\(manifest.nativeAccountScheme) · \(manifest.eip8288Format) · Protocol v\(manifest.pinnedProtocolVersion)"
            )
            LabeledContent("Signature & key size") {
                Text(verbatim: "\(PqFramesDisclosure.pinnedSignatureBytes.formatted()) B sig · 32 B pubkey · 515 Keccak perms")
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
            }
            endpointRow("RPC endpoint", url: PqaiEthereumSession.daisugiRpcUrl)
            addressRow("Genesis hash", value: PqaiEthereumSession.daisugiGenesisHash)
            addressRow("EntryPoint", value: manifest.entryPoint)
            addressRow("Native LeanSPHINCS Verifier", value: manifest.nativeVerifier)
            addressRow("Native Factory (CREATE2)", value: manifest.nativeFactory)
            addressRow("Native Implementation", value: manifest.nativeImplementation)
            addressRow("EIP-8141 Expiry Verifier", value: manifest.eip8141ExpiryVerifier)
            addressRow("EIP-8250 Nonce Manager", value: manifest.eip8250NonceManager)
            monoRow(
                "Pinned upstream commits",
                value: "leanVM \(manifest.pinnedLeanVmCommit.prefix(8)) · EIP-8141 \(PqaiEthereumSession.pinnedEip8141Commit.prefix(8))"
            )
        }

        Section("Engine Capability Matrix Probe (Offline)") {
            AdaptiveSplitRow(spacing: 10, verticalSpacing: 8, minSpacer: 8) {
                Picker("Target chain", selection: $session.selectedProbeChain) {
                    ForEach(PqaiEthereumSession.ProbeChain.allCases) { Text($0.title).tag($0) }
                }
                .pickerStyle(.menu)
                .labelsHidden()
                .accessibilityLabel("Target chain for capability probe")
                .onChange(of: session.selectedProbeChain) { _, _ in
                    session.didEditProbeChain()
                }
            } trailing: {
                let isChecking: Bool = if case .checking = d.capabilitiesState { true } else { false }
                Button(isChecking ? "Checking…" : "Check Capabilities") {
                    session.checkCapabilities()
                }
                .buttonStyle(.cloakProminent)
                .controlSize(.small)
                .disabled(isChecking)
                .fixedSize()
            }

            switch d.capabilitiesState {
            case .idle:
                Text("Queries local cloak-wallet `pqFramesCapabilities` with zero Keychain access and zero network sockets.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            case .checking(let chainId):
                spinnerRow("Checking engine capabilities for chain \(chainId)…")
            case .failed(let msg):
                ShieldedWalletProblemText(message: msg)
            case .loaded(let caps):
                LabeledContent("Native EIP-8141 Frames (chain \(caps.chainId))") {
                    ShieldedWalletPill(
                        words: caps.nativeFrames ? "Enabled (Daisugi Devnet)" : "Automatically Blocked",
                        color: caps.nativeFrames ? .green : .orange
                    )
                }
                let profiles = caps.allowedFramesProfiles.map(\.rawValue).joined(separator: ", ")
                monoRow("Allowed profiles", value: profiles.isEmpty ? "None (blocked)" : profiles)
                LabeledContent("Protocol & wire sizes") {
                    Text(verbatim: "v\(caps.protocolVersion) · \(caps.signatureBytes.formatted()) B sig · \(caps.publicKeyBytes) B pubkey")
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                LabeledContent("Capabilities") {
                    let summary = [
                        "Atomic batch \(caps.atomicBatching ? "ON" : "OFF")",
                        "First-use CREATE2 \(caps.firstUseDeployment ? "ON" : "OFF")",
                        "Sponsorship \(caps.sponsorship ? "ON" : "OFF")",
                        "Pool compat \(caps.poolCompatibility ? "ON" : "OFF")",
                    ].joined(separator: " · ")
                    Text(summary)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.trailing)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }

        Section("EIP-8141 Frame Plan Dry-Run & Policy Verifier (Offline)") {
            Picker("Dry-run chain", selection: $session.dryRunChain) {
                ForEach(PqaiEthereumSession.ProbeChain.allCases) { Text($0.title).tag($0) }
            }
            .pickerStyle(.menu)
            .onChange(of: session.dryRunChain) { _, _ in
                visibleFrames = 25
                session.didEditDryRunConfig()
            }
            Toggle("Include first-use CREATE2 smart-account deploy frame", isOn: Binding(
                get: { !session.dryRunAccountDeployed },
                set: {
                    session.dryRunAccountDeployed = !$0
                    visibleFrames = 25
                    session.didEditDryRunConfig()
                }
            ))
            Toggle("Enable EIP-8141 ATOMIC_BATCH_FLAG", isOn: $session.dryRunAtomicBatch)
                .onChange(of: session.dryRunAtomicBatch) { _, _ in
                    visibleFrames = 25
                    session.didEditDryRunConfig()
                }
            Toggle("Simulate 2-call batch (Approve + Execute)", isOn: $session.dryRunTwoCallBatch)
                .onChange(of: session.dryRunTwoCallBatch) { _, _ in
                    visibleFrames = 25
                    session.didEditDryRunConfig()
                }
            Toggle("Simulate owner Touch ID approval for policy check", isOn: $session.dryRunOwnerAuthenticated)
                .onChange(of: session.dryRunOwnerAuthenticated) { _, _ in
                    session.didEditDryRunConfig()
                }

            AdaptiveSplitRow(spacing: 10, verticalSpacing: 6, minSpacer: 8) {
                Text("Uses a synthetic 32-byte PQ pubkey (`0xabab…`). No key material or broadcast.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            } trailing: {
                let isBuilding: Bool = if case .building = d.planPreviewState { true } else { false }
                Button(isBuilding ? "Building…" : "Build Dry-Run Plan") {
                    session.buildDryRunPlan()
                }
                .buttonStyle(.cloakProminent)
                .controlSize(.small)
                .disabled(isBuilding)
                .fixedSize()
            }

            switch d.planPreviewState {
            case .idle:
                EmptyView()
            case .building:
                spinnerRow("Computing CREATE2 routing address, EIP-8141 sigHash, and intent SHA-256…")
            case .failed(let msg):
                ShieldedWalletProblemText(message: msg)
            case .ready(let plan, let decision):
                LabeledContent("Policy decision") {
                    ShieldedWalletPill(
                        words: decision.isAllowed
                            ? "Allowed (Dry-Run Verified)"
                            : "Blocked (\(decision.blockCode ?? "policy"))",
                        color: decision.isAllowed ? .green : .orange,
                        flexible: true
                    )
                }
                addressRow("CREATE2 routing address", value: plan.routingAddress)
                addressRow("EIP-8141 sigHash", value: plan.sigHashHex)
                addressRow("Approved intent SHA-256", value: plan.approvedIntentSha256)
                LabeledContent("Estimated fee ceiling") {
                    Text(verbatim: "\(plan.estimatedFeeCeilingWei.formatted()) wei")
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                LabeledContent("Frames (\(plan.frameSummaries.count.formatted()))") {
                    Text(
                        "\(plan.senderFrames.count.formatted()) sender \(plan.senderFrames.count == 1 ? "frame" : "frames") · \(plan.includesFirstUseDeployment ? "includes CREATE2 deploy" : "account deployed")"
                    )
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
                }
                let shownFrames = Array(plan.frameSummaries.prefix(visibleFrames))
                ForEach(shownFrames, id: \.index) { frame in
                    frameSummaryRow(frame)
                }
                if plan.frameSummaries.count > visibleFrames {
                    ShieldedShowMoreButton(remaining: plan.frameSummaries.count - visibleFrames) {
                        visibleFrames += 25
                    }
                }
                if !decision.disclosures.isEmpty {
                    bulletList(title: "Required disclosures", items: decision.disclosures)
                }
            }
        }
    }

    // MARK: - Tab 2: WHIR & leanPCS Lab (Non-ZK Prototype)

    @ViewBuilder
    private func whirLabSections(_ d: PqaiEthereumSession.Snapshot) -> some View {
        let isBusy: Bool = switch d.whirLabState {
        case .checkingStatus, .runningWhir, .runningPrototype: true
        case .idle, .failed: false
        }
        Section {
            pqHeroCard(
                title: "leanPCS / WHIR Component Lab",
                symbol: "cpu",
                badge: "Non-ZK Prototype · Synthetic Only",
                badgeColor: .orange,
                subtitle: nil,
                detail: "Runs upstream leanEthereum/leanPCS WHIR `pcs_claim` commit, open, and verify benchmarks on synthetic GF(2^64) / GF(2^192) vectors (`EvidenceLevel::PcsOpeningVerified`). NOT zero-knowledge and NOT a full application relation prover — real wallet notes are strictly blocked.",
                links: Self.whirLinks
            )
        }

        Section("Local Engine leanPCS / WHIR Runner (Zero-Key)") {
            Text(
                "Runs against an isolated zero-key cloak-wallet subprocess on synthetic test fixtures with zero Keychain prompts and zero network sockets."
            )
            .font(.caption)
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)

            AdaptiveSplitRow(spacing: 10, verticalSpacing: 8, minSpacer: 8) {
                HStack(spacing: 8) {
                    Text("WHIR variables")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize()
                    Picker("Variables (n)", selection: $session.whirNumVariables) {
                        ForEach([UInt8(15), 16, 17, 18], id: \.self) { n in
                            Text("n=\(n) (2^\(n))").tag(n)
                        }
                    }
                    .pickerStyle(.menu)
                    .labelsHidden()
                    .accessibilityLabel("WHIR variable count")
                    .fixedSize()
                    .disabled(isBusy)
                }
            } trailing: {
                TMFlowLayout(spacing: 8, lineSpacing: 6) {
                    Button("Check Status") { session.checkLeanPcsStatus() }
                        .controlSize(.small)
                        .buttonStyle(.cloakPush)
                        .disabled(isBusy)
                        .fixedSize()
                    Button(d.whirLabState == .runningWhir ? "Proving…" : "Run WHIR pcs_claim") {
                        session.runWhirClaim()
                    }
                    .controlSize(.small)
                    .buttonStyle(.cloakProminent)
                    .disabled(isBusy)
                    .fixedSize()
                    Button(d.whirLabState == .runningPrototype ? "Running…" : "Run Prototype") {
                        session.runPrototypeMembership()
                    }
                    .controlSize(.small)
                    .buttonStyle(.cloakPush)
                    .disabled(isBusy)
                    .fixedSize()
                    if isBusy {
                        Button("Cancel") { session.cancelWhirLab() }
                            .controlSize(.small)
                            .buttonStyle(.cloakPush)
                            .fixedSize()
                    }
                }
            }

            if case .failed(let msg) = d.whirLabState {
                ShieldedWalletProblemText(message: msg)
            } else if isBusy {
                spinnerRow("Running local leanPCS computation on synthetic vectors…")
            }

            if let status = d.leanPcsStatus {
                LabeledContent("Experimental feature") {
                    ShieldedWalletPill(
                        words: status.experimentalEnabled ? "Enabled in Engine" : "Disabled in Engine",
                        color: status.experimentalEnabled ? .green : .secondary
                    )
                }
                monoRow("Profile & dialect", value: "\(status.profileId) · \(status.dialect)", trailingWrap: true)
                monoRow("Hiding mode", value: "\(status.hidingMode) · ZK: \(status.isZeroKnowledge ? "yes" : "no")")
                if !status.unsatisfiedProductionGates.isEmpty {
                    let shownGates = Array(status.unsatisfiedProductionGates.prefix(visibleGates))
                    let remaining = max(0, status.unsatisfiedProductionGates.count - visibleGates)
                    bulletList(
                        title: "Unsatisfied production gates (\(status.unsatisfiedProductionGates.count.formatted()))",
                        items: shownGates,
                        remaining: remaining,
                        onShowMore: { visibleGates += 25 }
                    )
                }
            }

            if let w = d.whirResult {
                benchmarkResultCard(
                    title: "WHIR pcs_claim (n=\(w.numVariables), \(w.committedWords.formatted()) \(w.committedWords == 1 ? "word" : "words"))",
                    symbol: w.verifiedByUpstreamWhir ? "checkmark.seal.fill" : "exclamationmark.triangle",
                    verified: w.verifiedByUpstreamWhir,
                    badge: w.evidenceLevel ?? "pcs_opening_verified",
                    metrics: "commit \(Self.formatMicrosMs(w.commitTimeUs)) ms · open \(Self.formatMicrosMs(w.openTimeUs)) ms · verify \(Self.formatMicrosMs(w.verifyTimeUs)) ms · wire \(w.claimWireBytes.formatted()) B · RSS \(Self.formatRssMb(w.peakRssBytes)) MB",
                    warning: w.warning
                )
            }

            if let p = d.prototypeResult {
                benchmarkResultCard(
                    title: "Prototype Membership (\(p.evidenceLevel ?? p.hidingMode))",
                    symbol: p.verifiedLocally ? "checkmark.circle.fill" : "exclamationmark.triangle",
                    verified: p.verifiedLocally,
                    badge: nil,
                    metrics: "prove \(Self.formatMicrosMs(p.proveTimeUs)) ms · verify \(Self.formatMicrosMs(p.verifyTimeUs)) ms · calldata \(p.calldataBytes.formatted()) B · RSS \(Self.formatRssMb(p.peakRssBytes)) MB",
                    warning: p.warning
                )
            }
        }

        Section("Tracked PQ Ethereum Compatibility Profiles") {
            ForEach(Self.trackedProfiles) { profile in
                VStack(alignment: .leading, spacing: 3) {
                    Text(verbatim: profile.id)
                        .font(.callout.monospaced().weight(.medium))
                        .fixedSize(horizontal: false, vertical: true)
                    Text(verbatim: profile.dialect)
                        .font(.caption.monospaced())
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    Text(profile.detail)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(.vertical, 2)
            }
        }
    }

    // MARK: - Tab 3: BN254 & PQ Migration Posture

    @ViewBuilder
    private func postureSections(_ d: PqaiEthereumSession.Snapshot) -> some View {
        let isRefreshing: Bool = if case .refreshing = d.advisoryState { true } else { false }
        let adv = d.advisory
        let postureLinks: [ExternalLinkSpec] = Self.daisugiLinks + [
            .init(title: "EF BN254 Warning", url: adv.referenceUrl),
            .init(title: "EIP-8141 Spec", url: "https://github.com/ethereum/EIPs/blob/7188434ff8a816c192663fb8b150ae344ad52fa3/EIPS/eip-8141.md"),
        ] + Self.whirLinks

        Section {
            VStack(alignment: .leading, spacing: 8) {
                AdaptiveSplitRow(alignment: .firstTextBaseline, verticalSpacing: 6, minSpacer: 8) {
                    Label {
                        Text(verbatim: adv.title)
                    } icon: {
                        Image(systemName: "exclamationmark.triangle.fill")
                    }
                    .font(.headline)
                    .foregroundStyle(.orange)
                } trailing: {
                    ShieldedWalletPill(words: adv.advisoryDate, color: .orange, flexible: true)
                }
                Text(verbatim: adv.summary)
                    .font(.callout)
                    .foregroundStyle(.primary.opacity(0.9))
                    .fixedSize(horizontal: false, vertical: true)
                Text(verbatim: adv.guidance)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                Text(verbatim: "Migration status: \(adv.migrationStatus)")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                TMFlowLayout(spacing: 8, lineSpacing: 6) {
                    externalLinkButton("EF BN254 Security Warning", url: adv.referenceUrl, prominent: true)
                    Button(isRefreshing ? "Refreshing…" : "Verify from Engine") {
                        session.refreshBn254Advisory()
                    }
                    .controlSize(.small)
                    .buttonStyle(.cloakPush)
                    .disabled(isRefreshing)
                    .fixedSize()
                }
                if case .failed(let msg) = d.advisoryState {
                    ShieldedWalletProblemText(message: msg)
                } else if case .loaded = d.advisoryState {
                    Text(verbatim: "Verified directly against local cloak-wallet bn254Advisory schema \(adv.schemaVersion).")
                        .font(.caption2)
                        .foregroundStyle(.green)
                }
            }
            .padding(.vertical, 4)
        } header: {
            Text("Ethereum Foundation BN254 Advisory")
        }

        Section("Cloak Ethereum Privacy & Post-Quantum Matrix") {
            matrixRow(
                title: "Privacy Pools v2 (0xbow)",
                badge: "Groth16 BN254 · Live",
                color: .green,
                detail: "Base, Ethereum, Sepolia · bulk ASP screening + sandboxed worker over Tor. Keep balances modest.",
                actionLabel: "Open",
                action: { onSelectRail(.privacyPools) }
            )
            matrixRow(
                title: "RAILGUN (Kohaku)",
                badge: "Groth16 BN254 · Live",
                color: .blue,
                detail: "Ethereum, Arbitrum, Polygon, Sepolia · local Merkle POI + CoW/Across quotes over Tor. Keep balances modest.",
                actionLabel: "Open",
                action: { onSelectRail(.railgun) }
            )
            matrixRow(
                title: "Daisugi Devnet-0 (EIP-8141/8250)",
                badge: "LeanSPHINCS · Devnet",
                color: .teal,
                detail: "Layer 1 post-quantum account signing (7,740 B stateless hash-based signatures, Protocol v5). Disposable devnet keys only.",
                actionLabel: "Inspect",
                action: { session.selectedTab = .daisugi }
            )
            matrixRow(
                title: "leanPCS / WHIR Lab",
                badge: "Hash-Based PCS · Non-ZK",
                color: .orange,
                detail: "Synthetic GF(2^64)/GF(2^192) polynomial commitment opening benchmarks (PcsOpeningVerified).",
                actionLabel: "Open Lab",
                action: { session.selectedTab = .whirLab }
            )
            #if CLOAK_DEV_PRIVATE_FUNDS
            matrixRow(
                title: "Tacit (Starfish V2 & ERC-8810)",
                badge: "WHIR + SP1 · ML-KEM-768",
                color: .orange,
                detail: "Dual-leg Ziren WHIR + Groth16 archive verification, ML-KEM-768 + secp256k1 note sealing, and 4-chain ERC-8810 PQ recovery.",
                actionLabel: "Open Tacit",
                action: { onSelectRail(.tacit) }
            )
            let sealLink = PqaiCrossLinkDescriptor.sealSepolia
            matrixRow(
                title: sealLink.title,
                badge: sealLink.badge,
                color: .indigo,
                detail: sealLink.detail,
                actionLabel: sealLink.actionLabel,
                action: { onSelectRail(.seal) }
            )
            #endif
        }

        Section("Cloak Post-Quantum Transport & Storage Hardening") {
            LabeledContent("Sync Cache v2") {
                if let sc = d.syncCacheStatus {
                    Text(
                        sc.installed
                            ? "Ed25519 + ML-DSA-65 · block \((sc.finalizedBlockNumber ?? 0).formatted())"
                            : "Ed25519 + ML-DSA-65 ready (not installed)"
                    )
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
                } else {
                    Text("Ed25519 + ML-DSA-65 dual-signed snapshots + RPC quorum anchor")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
            ForEach(Self.hardeningRows, id: \.title) { row in
                LabeledContent(row.title) {
                    Text(row.detail)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
        }

        Section("Upstream Specifications & Testnet Links") {
            TMFlowLayout(spacing: 8, lineSpacing: 8) {
                ForEach(postureLinks) { link in
                    externalLinkButton(link.title, url: link.url)
                }
            }
        }
    }

    // MARK: - Helpers

    private func pqHeroCard(
        title: String,
        symbol: String,
        badge: String,
        badgeColor: Color,
        subtitle: String?,
        detail: LocalizedStringKey,
        links: [ExternalLinkSpec]
    ) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            AdaptiveSplitRow(alignment: .firstTextBaseline, verticalSpacing: 6, minSpacer: 8) {
                Label(title, systemImage: symbol)
                    .font(.headline)
            } trailing: {
                ShieldedWalletPill(words: badge, color: badgeColor, flexible: true)
            }
            if let subtitle {
                Text(subtitle)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Text(detail)
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            TMFlowLayout(spacing: 8, lineSpacing: 6) {
                ForEach(links) { link in
                    externalLinkButton(link.title, url: link.url)
                }
            }
        }
        .padding(.vertical, 4)
    }

    private func spinnerRow(_ label: String) -> some View {
        HStack(spacing: 8) {
            ProgressView().controlSize(.small)
            Text(verbatim: label)
                .font(.caption)
                .monospacedDigit()
                .foregroundStyle(.secondary)
        }
    }

    private func bulletList(
        title: String,
        items: [String],
        remaining: Int = 0,
        onShowMore: (() -> Void)? = nil
    ) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(verbatim: title)
                .font(.caption.weight(.semibold))
                .foregroundStyle(.secondary)
            ForEach(Array(items.enumerated()), id: \.offset) { _, line in
                Text(verbatim: "• \(line)")
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if remaining > 0, let onShowMore {
                ShieldedShowMoreButton(remaining: remaining, action: onShowMore)
            }
        }
    }

    private func frameSummaryRow(_ frame: PqFramesFrameSummary) -> some View {
        let trimmedLabel = frame.label.trimmingCharacters(in: .whitespacesAndNewlines)
        let displayLabel = trimmedLabel.isEmpty ? "Untitled call" : trimmedLabel
        return VStack(alignment: .leading, spacing: 3) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 2, minSpacer: 6) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text(verbatim: "#\(frame.index)")
                        .font(.caption.monospacedDigit().weight(.semibold))
                        .foregroundStyle(.secondary)
                        .fixedSize()
                    ShieldedWalletPill(
                        words: frame.mode.rawValue,
                        color: frameModeColor(frame.mode)
                    )
                    Text(verbatim: displayLabel)
                        .font(.callout.weight(.medium))
                        .fixedSize(horizontal: false, vertical: true)
                }
            } trailing: {
                Text(verbatim: "\(frame.calldataBytes.formatted()) B · flags 0x\(String(frame.flags, radix: 16))")
                    .font(.caption2.monospacedDigit())
                    .foregroundStyle(.secondary)
                    .fixedSize()
            }
            Text(
                verbatim: "Target \(ShieldedWalletAddress.short(frame.target))\(frame.selectorHex.map { " · selector \($0)" } ?? "") · value \(PqFramesDisclosure.formatWeiDisplay(frame.valueWei))"
            )
            .font(.caption2.monospaced())
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.vertical, 2)
    }

    private func benchmarkResultCard(
        title: String,
        symbol: String,
        verified: Bool,
        badge: String?,
        metrics: String,
        warning: String
    ) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            if let badge {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 2, minSpacer: 6) {
                    Label(title, systemImage: symbol)
                        .font(.callout.weight(.medium))
                        .foregroundStyle(verified ? .green : .orange)
                } trailing: {
                    ShieldedWalletPill(words: badge, color: .teal, flexible: true)
                }
            } else {
                Label(title, systemImage: symbol)
                    .font(.callout.weight(.medium))
                    .foregroundStyle(verified ? .green : .orange)
            }
            Text(verbatim: metrics)
                .font(.caption.monospacedDigit())
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            Text(verbatim: warning)
                .font(.caption2)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.vertical, 2)
    }

    private func monoRow(_ title: String, value: String, trailingWrap: Bool = false) -> some View {
        LabeledContent(title) {
            Text(verbatim: value)
                .font(.caption.monospaced())
                .foregroundStyle(.secondary)
                .multilineTextAlignment(trailingWrap ? .trailing : .leading)
        }
    }

    private func endpointRow(_ title: String, url: String) -> some View {
        AdaptiveSplitRow(verticalSpacing: 4, minSpacer: 8) {
            Text(title)
                .foregroundStyle(.primary)
                .fixedSize()
        } trailing: {
            HStack(spacing: 4) {
                Text(verbatim: url)
                    .font(.caption.monospaced())
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .help(url)
                ShieldedCopyButton(text: url, sensitive: false, accessibilityCopyLabel: "Copy \(title)")
                    .buttonStyle(.borderless)
                    .fixedSize()
            }
        }
    }

    private func externalLinkButton(_ title: String, url: String, prominent: Bool = false) -> some View {
        Button {
            openExternal(url)
        } label: {
            HStack(spacing: 4) {
                Text(title)
                Image(systemName: "arrow.up.right")
                    .font(.caption2.weight(.semibold))
            }
        }
        .controlSize(.small)
        .buttonStyle(prominent ? .cloakProminent : .cloakPush)
        .fixedSize()
    }

    private func addressRow(_ title: String, value: String) -> some View {
        AdaptiveSplitRow(verticalSpacing: 4, minSpacer: 8) {
            Text(title)
                .foregroundStyle(.primary)
        } trailing: {
            ShieldedWalletAddress(address: value, sensitive: false, copyLabel: "Copy \(title)")
        }
    }

    private func matrixRow(
        title: String,
        badge: String,
        color: Color,
        detail: String,
        actionLabel: String,
        action: @escaping () -> Void
    ) -> some View {
        HStack(alignment: .top, spacing: 10) {
            VStack(alignment: .leading, spacing: 3) {
                TMFlowLayout(spacing: 6, lineSpacing: 4) {
                    Text(verbatim: title)
                        .font(.callout.weight(.medium))
                    ShieldedWalletPill(words: badge, color: color, flexible: true)
                }
                Text(verbatim: detail)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Button(actionLabel, action: action)
                .controlSize(.small)
                .buttonStyle(.cloakPush)
                .fixedSize()
        }
        .padding(.vertical, 2)
    }

    private func frameModeColor(_ mode: PqFramesFrameMode) -> Color {
        switch mode {
        case .proof: .teal
        case .verify: .blue
        case .sender: .green
        case .default: .orange
        }
    }

    private static func formatMicrosMs(_ micros: UInt64) -> String {
        (Double(micros) / 1000).formatted(.number.precision(.fractionLength(2)))
    }

    private static func formatRssMb(_ bytes: UInt64) -> String {
        (Double(bytes) / 1_048_576).formatted(.number.precision(.fractionLength(1)))
    }
}
#endif
