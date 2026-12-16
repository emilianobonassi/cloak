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

    private static let hegotaLinks: [ExternalLinkSpec] = [
        .init(title: "hegota-devnet-0", url: PqFramesHegotaManifest.pinned.portalUrl),
        .init(title: "Dora Explorer", url: PqFramesHegotaManifest.pinned.doraUrl),
        .init(title: "Devnet Faucet", url: PqFramesHegotaManifest.pinned.faucetUrl),
        .init(title: "hegota-devnets", url: "https://github.com/ethpandaops/hegota-devnets"),
        .init(title: "EIP-8182 Spec", url: "https://github.com/ethereum/EIPs/blob/da5347cd8fa69c1f1f526258d47836128ec24b5c/EIPS/eip-8182.md"),
    ]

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
            id: "hegota-devnet-0-7a37676b",
            dialect: "hegota_devnet0 · eip-8141/leansphincs-hashed-key-hegota-devnet0",
            detail: "Live 7-client Ethereum devnet (Chain 705632405, Bogota fork). EIP-8141 Expiry Verifier deployed live; EIP-8250/8272/8182 not yet deployed."
        ),
        .init(
            id: "eip8182-draft-20261215-da5347cd",
            dialect: "eip8182_draft · eip-8182/rule-leanSPHINCS-keccak256-v0",
            detail: "Draft 6-frame ShieldedPool combining EIP-8141, EIP-8250 single-use nullifiers, EIP-8272 recent roots, and EIP-8288 leanPCS (offline structural dry-run only)."
        ),
        .init(
            id: "daisugi-devnet-0-abc42c65",
            dialect: "daisugi_devnet0 · eip-8288/leanSPHINCS-leanvm-daisugi-devnet0",
            detail: "Archived single-client spec (Nethermind af50ed19 + Lighthouse 4b0a11e; retired Dec 14, 2026). Historical EVM LeanSPHINCS verify interop reference."
        ),
        .init(
            id: "leanpcs-draft-20261206-pr15-db77697f",
            dialect: "lean_pcs_draft_pr15 · GF(2^64) / GF(2^192)",
            detail: "Upstream leanPCS WHIR rate 1/2 synthetic opening baseline (non-hiding, non-ZK prototype)."
        ),
        .init(
            id: "ethrex-eip8288-candidate-efe722b2",
            dialect: "ethrex_eip8288_candidate · eip-8288/leanSPHINCS-leanvm-v0",
            detail: "Tracked secondary client dialect (ethrex 4bbb4453 on Hegota) for multi-client EIP-8141/8288 conformance."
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

    // MARK: - Tab 1: Hegota Devnet-0 & Daisugi Devnet-0 (EIP-8141 / EIP-8182)

    @ViewBuilder
    private func daisugiSections(_ d: PqaiEthereumSession.Snapshot) -> some View {
        let hegota = PqFramesHegotaManifest.pinned
        let daisugi = PqFramesDaisugiManifest.pinned
        Section {
            AdaptiveSegmentedPicker(
                title: "Active Devnet-0",
                selection: Binding(
                    get: { session.selectedDevnet },
                    set: { session.selectDevnet($0) }
                ),
                labelsHidden: false
            ) {
                ForEach(PqaiEthereumSession.SelectedDevnet.allCases) { devnet in
                    Text(devnet.rawValue).tag(devnet)
                }
            }
            .accessibilityLabel("Select PQAI Ethereum Devnet-0 manifest")

            if session.selectedDevnet == .hegota {
                pqHeroCard(
                    title: "Hegota Devnet-0 · Live EIP-8141 Multi-Client Devnet",
                    symbol: "atom",
                    badge: "Live Devnet · Chain 705632405",
                    badgeColor: .green,
                    subtitle: "7 execution clients · Bogota fork active · EIP-8141 Expiry Verifier live on-chain",
                    detail: "Tracks live ethpandaops/hegota-devnets alongside offline EIP-8182 ShieldedPool policy verification. EIP-8250, EIP-8272, and EIP-8182 ShieldedPool are not yet deployed on-chain. Devnet frame transactions are automatically blocked on Ethereum Mainnet (1), Base (8453), and Sepolia (11155111). Zero background network calls.",
                    links: Self.hegotaLinks
                )
            } else {
                pqHeroCard(
                    title: "Daisugi Devnet-0 · EIP-8141/8250 Frames",
                    symbol: "atom",
                    badge: "Archived Spec · Retired Dec 14, 2026",
                    badgeColor: .orange,
                    subtitle: PqFramesDisclosure.honestSecurityLabel,
                    detail: "Daisugi Devnet-0 RPC was retired Dec 14, 2026 (daisugi-devnets @ 4501c56a). Retained as a pinned offline reference for CREATE2 + LeanSPHINCS EIP-8141 frame plans. Automatically blocked on Ethereum Mainnet (1), Base (8453), and Sepolia (11155111). Zero background network calls.",
                    links: Self.daisugiLinks
                )
            }
        }

        if session.selectedDevnet == .hegota {
            Section("Pinned Hegota Devnet-0 Manifest (Live-Verified 2026-12-15)") {
                LabeledContent("Chain ID") {
                    Text(verbatim: "\(hegota.chainId) (\(hegota.networkName))")
                        .monospacedDigit()
                        .foregroundStyle(.secondary)
                }
                monoRow("Fork schedule", value: hegota.forkSchedule, trailingWrap: true)
                LabeledContent("Execution clients (\(hegota.interoperatingExecutionClients))") {
                    Text(verbatim: hegota.executionClientsSummary)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.trailing)
                        .fixedSize(horizontal: false, vertical: true)
                }
                endpointRow("Live RPC endpoint", url: hegota.rpcUrl)
                endpointRow("Live Dora explorer", url: hegota.doraUrl)
                endpointRow("Live faucet", url: hegota.faucetUrl)
                addressRow("EL genesis hash", value: hegota.elGenesisBlockHash)
                addressRow("CL validators root", value: hegota.clGenesisValidatorsRoot)
                addressRow("EIP-8141 Expiry Verifier (live)", value: hegota.eip8141ExpiryVerifier)
                addressRow("Deposit Contract (live)", value: hegota.depositContract)
                addressRow("CREATE2 Deployer (live)", value: hegota.create2Deployer)
                addressRow("EIP-8182 ShieldedPool (draft, not deployed)", value: hegota.provisionalShieldedPool)
                addressRow("EIP-8250 Nonce Manager (not deployed)", value: hegota.eip8250NonceManager)
                addressRow("EIP-8272 Recent Root (not deployed)", value: hegota.eip8272RecentRoot)
                monoRow(
                    "Pinned upstream commits",
                    value: "hegota-devnets \(hegota.pinnedHegotaDevnetsCommit.prefix(8)) · EELS \(hegota.pinnedEelsCommit.prefix(8)) · ethrex \(hegota.pinnedEthrexCommit.prefix(8)) · EIP-8182 \(hegota.pinnedEip8182Commit.prefix(8))",
                    trailingWrap: true
                )
            }
        } else {
            Section("Pinned Daisugi Devnet-0 Manifest (Archived)") {
                LabeledContent("Chain ID") {
                    Text(verbatim: "\(daisugi.chainId) (\(daisugi.networkName))")
                        .monospacedDigit()
                        .foregroundStyle(.secondary)
                }
                monoRow(
                    "Account scheme",
                    value: "\(daisugi.nativeAccountScheme) · \(daisugi.eip8288Format) · Protocol v\(daisugi.pinnedProtocolVersion)"
                )
                LabeledContent("Signature & key size") {
                    Text(verbatim: "\(PqFramesDisclosure.pinnedSignatureBytes.formatted()) B sig · 32 B pubkey · 515 Keccak perms")
                        .monospacedDigit()
                        .foregroundStyle(.secondary)
                }
                endpointRow("Archived RPC endpoint", url: PqaiEthereumSession.daisugiRpcUrl)
                addressRow("Genesis hash", value: PqaiEthereumSession.daisugiGenesisHash)
                addressRow("EntryPoint", value: daisugi.entryPoint)
                addressRow("Native LeanSPHINCS Verifier", value: daisugi.nativeVerifier)
                addressRow("Native Factory (CREATE2)", value: daisugi.nativeFactory)
                addressRow("Native Implementation", value: daisugi.nativeImplementation)
                addressRow("EIP-8141 Expiry Verifier", value: daisugi.eip8141ExpiryVerifier)
                addressRow("EIP-8250 Nonce Manager", value: daisugi.eip8250NonceManager)
                monoRow(
                    "Pinned upstream commits",
                    value: "leanVM \(daisugi.pinnedLeanVmCommit.prefix(8)) · EIP-8141 \(PqaiEthereumSession.pinnedEip8141Commit.prefix(8))"
                )
            }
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
                    let enabledLabel = caps.chainId == PqFramesDisclosure.pinnedHegotaChainId
                        ? "Enabled (Hegota Devnet-0)"
                        : "Enabled (Daisugi Devnet-0)"
                    ShieldedWalletPill(
                        words: caps.nativeFrames ? enabledLabel : "Automatically Blocked",
                        color: caps.nativeFrames ? .green : .orange,
                        flexible: true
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

        Section("EIP-8182 ShieldedPool Dry-Run & Policy Verifier (Offline)") {
            Picker("EIP-8182 target chain", selection: $session.eip8182Chain) {
                ForEach(PqaiEthereumSession.ProbeChain.allCases) { Text($0.title).tag($0) }
            }
            .pickerStyle(.menu)
            .onChange(of: session.eip8182Chain) { _, _ in session.didEditEip8182Config() }
            eip8182Toggle("Include 0.5 ETH public withdrawal (synthetic recipient)", isOn: $session.eip8182PublicWithdraw)
            eip8182Toggle("Include trailing ShieldedPool.claim DEFAULT frame (#5)", isOn: $session.eip8182IncludeTrailingClaim)
            eip8182Toggle("Simulate owner Touch ID approval", isOn: $session.eip8182OwnerAuthenticated)
            eip8182Toggle("Simulate duplicate EIP-8250 nullifier (block test)", isOn: $session.eip8182SimulateDuplicateNullifier)
            eip8182Toggle("Exceed EIP-8141 100k verify-gas cap (block test)", isOn: $session.eip8182SimulateVerifyGasOverCap)

            AdaptiveSplitRow(spacing: 10, verticalSpacing: 6, minSpacer: 8) {
                Text("Verifies EIP-8182 §5.2/§6.5 6-frame layout, 3 single-use EIP-8250 nullifiers, and EIP-8141 gas caps locally. Zero keys or broadcast.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            } trailing: {
                Button("Verify EIP-8182 Plan") {
                    session.runEip8182DryRun()
                }
                .buttonStyle(.cloakProminent)
                .controlSize(.small)
                .fixedSize()
            }

            if case .ready(let summary, let decision) = d.eip8182DryRunState {
                LabeledContent("EIP-8182 policy decision") {
                    ShieldedWalletPill(
                        words: decision.isAllowed
                            ? "Allowed (Offline Dry-Run)"
                            : "Blocked (\(decision.blockCode ?? "policy"))",
                        color: decision.isAllowed ? .green : .orange,
                        flexible: true
                    )
                }
                if let reason = decision.blockReason {
                    ShieldedWalletProblemText(message: reason)
                }
                monoRow("Profile & target chain", value: "\(summary.profileId) · chain \(summary.chainId)", trailingWrap: true)
                addressRow("Provisional ShieldedPool", value: summary.shieldedPool)
                LabeledContent("Validation prefix gas") {
                    Text(
                        verbatim: "\(summary.verifyPrefixExecGas.formatted()) / \(Eip8182ClientPolicy.maxVerifyExecGas.formatted()) exec · \(summary.verifyPrefixStateGas.formatted()) / \(Eip8182ClientPolicy.maxVerifyStateGas.formatted()) state"
                    )
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
                }
                monoRow("EIP-8250 nonce sequence", value: "2^64 - 1 (single-use nullifier mode)")
                monoRow("Public withdrawal", value: summary.publicWithdrawSummary, trailingWrap: true)
                LabeledContent("Canonical EIP-8182 frames") {
                    Text(verbatim: "\(summary.frames.count) frames · \(summary.sortedNullifiers.count) sorted nullifiers")
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                ForEach(summary.frames) { frame in
                    eip8182FrameRow(frame)
                }
                if !decision.disclosures.isEmpty {
                    bulletList(title: "Required EIP-8182 disclosures", items: decision.disclosures)
                }
            }
        }

        Section("Daisugi EIP-8141 Frame Plan Dry-Run & Policy Verifier (Offline)") {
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
        let postureLinks: [ExternalLinkSpec] = Self.hegotaLinks + Self.daisugiLinks + [
            .init(title: "EF BN254 Warning", url: adv.referenceUrl),
            .init(title: "EIP-8141 Spec", url: "https://github.com/ethereum/EIPs/blob/2a8d5a46622e01fe04eb602965c33fdd1cc6d57f/EIPS/eip-8141.md"),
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
                title: "Hegota Devnet-0 & EIP-8182 Draft",
                badge: "EIP-8141 · 7 EL Clients · Live",
                color: .green,
                detail: "Live Chain 705632405 with EIP-8141 Expiry Verifier deployed + offline EIP-8182 6-frame ShieldedPool policy verifier (ShieldedPool/EIP-8250/8272 not yet deployed).",
                actionLabel: "Inspect",
                action: {
                    session.selectDevnet(.hegota)
                    session.selectedTab = .daisugi
                }
            )
            matrixRow(
                title: "Daisugi Devnet-0 (Archived Reference)",
                badge: "LeanSPHINCS · Archived",
                color: .teal,
                detail: "Historical Layer 1 post-quantum account signing manifest (7,740 B stateless hash-based signatures, Protocol v5). Retired Dec 14, 2026.",
                actionLabel: "Inspect",
                action: {
                    session.selectDevnet(.daisugi)
                    session.selectedTab = .daisugi
                }
            )
            matrixRow(
                title: "leanPCS / WHIR Lab",
                badge: "Hash-Based PCS · Non-ZK",
                color: .orange,
                detail: "Synthetic GF(2^64)/GF(2^192) polynomial commitment opening benchmarks (PcsOpeningVerified).",
                actionLabel: "Open Lab",
                action: { session.selectedTab = .whirLab }
            )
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

    private func eip8182Toggle(_ title: String, isOn: Binding<Bool>) -> some View {
        Toggle(title, isOn: isOn)
            .onChange(of: isOn.wrappedValue) { _, _ in session.didEditEip8182Config() }
    }

    private func frameRow(
        index: Int,
        mode: PqFramesFrameMode,
        label: String,
        trailing: String,
        subtitle: String
    ) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 2, minSpacer: 6) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text(verbatim: "#\(index)")
                        .font(.caption.monospacedDigit().weight(.semibold))
                        .foregroundStyle(.secondary)
                        .fixedSize()
                    ShieldedWalletPill(words: mode.rawValue, color: frameModeColor(mode))
                    Text(verbatim: label)
                        .font(.callout.weight(.medium))
                        .fixedSize(horizontal: false, vertical: true)
                }
            } trailing: {
                Text(verbatim: trailing)
                    .font(.caption2.monospacedDigit())
                    .foregroundStyle(.secondary)
                    .fixedSize()
            }
            Text(verbatim: subtitle)
                .font(.caption2.monospaced())
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.vertical, 2)
    }

    private func frameSummaryRow(_ frame: PqFramesFrameSummary) -> some View {
        let trimmedLabel = frame.label.trimmingCharacters(in: .whitespacesAndNewlines)
        return frameRow(
            index: frame.index,
            mode: frame.mode,
            label: trimmedLabel.isEmpty ? "Untitled call" : trimmedLabel,
            trailing: "\(frame.calldataBytes.formatted()) B · flags 0x\(String(frame.flags, radix: 16))",
            subtitle: "Target \(ShieldedWalletAddress.short(frame.target))\(frame.selectorHex.map { " · selector \($0)" } ?? "") · value \(PqFramesDisclosure.formatWeiDisplay(frame.valueWei))"
        )
    }

    private func eip8182FrameRow(_ frame: Eip8182FrameSlotSummary) -> some View {
        let statePart = frame.stateGas > 0 ? " · \(frame.stateGas.formatted()) state" : ""
        return frameRow(
            index: frame.index,
            mode: frame.mode,
            label: frame.label,
            trailing: "\(frame.execGas.formatted()) exec\(statePart) · flags 0x\(String(frame.flags, radix: 16))",
            subtitle: "Target \(ShieldedWalletAddress.short(frame.target))\(frame.selectorHex.map { " · id \($0)" } ?? "")"
        )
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
