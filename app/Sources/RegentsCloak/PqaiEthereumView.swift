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
    private var overrideState: PqaiBreakUIOverride? { breakUI.pqaiOverride }
    private var effectiveCapabilitiesState: PqaiEthereumSession.CapabilitiesState {
        overrideState?.capabilitiesState ?? session.capabilitiesState
    }
    private var effectivePlanPreviewState: PqaiEthereumSession.PlanPreviewState {
        overrideState?.planPreviewState ?? session.planPreviewState
    }
    private var effectiveIsEvmVaultReady: Bool {
        overrideState?.isEvmVaultReady ?? session.isEvmVaultReady
    }
    private var effectiveWhirLabState: PqaiEthereumSession.WhirLabState {
        overrideState?.whirLabState ?? session.whirLabState
    }
    private var effectiveLeanPcsStatus: LeanPcsStatusResponse? {
        overrideState != nil ? overrideState?.leanPcsStatus : session.leanPcsStatus
    }
    private var effectiveWhirResult: LeanPcsWhirResponse? {
        overrideState != nil ? overrideState?.whirResult : session.whirResult
    }
    private var effectivePrototypeResult: LeanPcsProveResponse? {
        overrideState != nil ? overrideState?.prototypeResult : session.prototypeResult
    }
    private var effectiveAdvisory: ShieldedBn254Advisory {
        overrideState?.advisory ?? session.advisory
    }
    private var effectiveAdvisoryState: PqaiEthereumSession.AdvisoryState {
        overrideState?.advisoryState ?? session.advisoryState
    }
    private var effectiveSyncCacheStatus: ShieldedSyncCacheStatus? {
        overrideState != nil ? overrideState?.syncCacheStatus : ShieldedWallet.ifInitialized?.syncCacheStatus
    }
    #else
    private var effectiveCapabilitiesState: PqaiEthereumSession.CapabilitiesState { session.capabilitiesState }
    private var effectivePlanPreviewState: PqaiEthereumSession.PlanPreviewState { session.planPreviewState }
    private var effectiveIsEvmVaultReady: Bool { session.isEvmVaultReady }
    private var effectiveWhirLabState: PqaiEthereumSession.WhirLabState { session.whirLabState }
    private var effectiveLeanPcsStatus: LeanPcsStatusResponse? { session.leanPcsStatus }
    private var effectiveWhirResult: LeanPcsWhirResponse? { session.whirResult }
    private var effectivePrototypeResult: LeanPcsProveResponse? { session.prototypeResult }
    private var effectiveAdvisory: ShieldedBn254Advisory { session.advisory }
    private var effectiveAdvisoryState: PqaiEthereumSession.AdvisoryState { session.advisoryState }
    private var effectiveSyncCacheStatus: ShieldedSyncCacheStatus? { ShieldedWallet.ifInitialized?.syncCacheStatus }
    #endif

    private struct LocalExternalURL: Identifiable {
        let url: URL
        var id: String { url.absoluteString }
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
        VStack(spacing: 0) {
            SettingsSubTabBar(
                tabs: PqaiEthereumSession.Tab.allCases,
                selection: initialTab != nil ? .constant(activeTab) : $session.selectedTab,
                title: \.rawValue,
                showsTrafficSigil: false
            )
            switch activeTab {
            case .daisugi:
                daisugiForm
            case .whirLab:
                whirLabForm
            case .posture:
                postureForm
            }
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

    private var daisugiForm: some View {
        let manifest = PqFramesDaisugiManifest.pinned
        return Form {
            Section {
                VStack(alignment: .leading, spacing: 8) {
                    AdaptiveSplitRow(alignment: .firstTextBaseline, verticalSpacing: 6, minSpacer: 8) {
                        Label("Daisugi Devnet-0 · EIP-8141/8250 Frames", systemImage: "atom")
                            .font(.headline)
                    } trailing: {
                        ShieldedWalletPill(
                            words: "Devnet Only · Offline Engine",
                            color: .teal,
                            flexible: true
                        )
                    }
                    Text(PqFramesDisclosure.honestSecurityLabel)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    Text(
                        "Layer 1 account signing and EIP-8141 Frame encoding only. Native Frames are fail-closed blocked on Ethereum Mainnet (1), Base (8453), and Sepolia (11155111). Zero background network calls."
                    )
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    TMFlowLayout(spacing: 8, lineSpacing: 6) {
                        externalLinkButton("daisugi.fyi", url: "https://daisugi.fyi")
                        externalLinkButton("Dora Explorer", url: "https://dora.daisugi-devnet-0.ethpandaops.io")
                        externalLinkButton("Devnet Faucet", url: "https://faucet.daisugi-devnet-0.ethpandaops.io")
                    }
                }
                .padding(.vertical, 4)
            }

            Section("Pinned Daisugi Devnet-0 Manifest") {
                LabeledContent("Chain ID") {
                    Text(verbatim: "\(manifest.chainId) (\(manifest.networkName))")
                        .monospacedDigit()
                        .foregroundStyle(.secondary)
                }
                LabeledContent("Account scheme") {
                    Text(
                        verbatim: "\(manifest.nativeAccountScheme) · \(manifest.eip8288Format) · Protocol v\(manifest.pinnedProtocolVersion)"
                    )
                    .font(.caption.monospaced())
                    .foregroundStyle(.secondary)
                }
                LabeledContent("Signature & key size") {
                    Text(
                        verbatim: "\(PqFramesDisclosure.pinnedSignatureBytes.formatted()) B sig · 32 B pubkey · 515 Keccak perms"
                    )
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
                LabeledContent("Pinned upstream commits") {
                    Text(
                        verbatim: "leanVM \(manifest.pinnedLeanVmCommit.prefix(8)) · EIP-8141 \(PqaiEthereumSession.pinnedEip8141Commit.prefix(8))"
                    )
                    .font(.caption.monospaced())
                    .foregroundStyle(.secondary)
                }
            }

            Section("Engine Capability Matrix Probe (Offline)") {
                AdaptiveSplitRow(spacing: 10, verticalSpacing: 8, minSpacer: 8) {
                    Picker("Target chain", selection: $session.selectedProbeChain) {
                        ForEach(PqaiEthereumSession.ProbeChain.allCases) { item in
                            Text(item.title).tag(item)
                        }
                    }
                    .pickerStyle(.menu)
                    .labelsHidden()
                    .accessibilityLabel("Target chain for capability probe")
                } trailing: {
                    let isChecking: Bool = if case .checking = effectiveCapabilitiesState { true } else { false }
                    Button(isChecking ? "Checking…" : "Check Capabilities") {
                        session.checkCapabilities()
                    }
                    .buttonStyle(.cloakProminent)
                    .controlSize(.small)
                    .disabled(isChecking)
                    .fixedSize()
                }

                switch effectiveCapabilitiesState {
                case .idle:
                    Text("Queries local cloak-wallet `pqFramesCapabilities` with zero Keychain access and zero network sockets.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                case .checking(let chainId):
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        Text(verbatim: "Checking engine capabilities for chain \(chainId)…")
                            .font(.caption)
                            .monospacedDigit()
                            .foregroundStyle(.secondary)
                    }
                case .failed(let msg):
                    ShieldedWalletProblemText(message: msg)
                case .loaded(let caps):
                    LabeledContent("Native EIP-8141 Frames") {
                        ShieldedWalletPill(
                            words: caps.nativeFrames ? "Enabled (Daisugi Devnet)" : "Fail-Closed Blocked",
                            color: caps.nativeFrames ? .green : .orange
                        )
                    }
                    LabeledContent("Allowed profiles") {
                        let profiles = caps.allowedFramesProfiles.map(\.rawValue).joined(separator: ", ")
                        Text(verbatim: profiles.isEmpty ? "None (blocked)" : profiles)
                            .font(.caption.monospaced())
                            .foregroundStyle(.secondary)
                    }
                    LabeledContent("Protocol & wire sizes") {
                        Text(
                            verbatim: "v\(caps.protocolVersion) · \(caps.signatureBytes.formatted()) B sig · \(caps.publicKeyBytes) B pubkey"
                        )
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
                    ForEach(PqaiEthereumSession.ProbeChain.allCases) { item in
                        Text(item.title).tag(item)
                    }
                }
                .pickerStyle(.menu)
                Toggle("Include first-use CREATE2 smart-account deploy frame", isOn: Binding(
                    get: { !session.dryRunAccountDeployed },
                    set: { session.dryRunAccountDeployed = !$0 }
                ))
                Toggle("Enable EIP-8141 ATOMIC_BATCH_FLAG", isOn: $session.dryRunAtomicBatch)
                Toggle("Simulate 2-call batch (Approve + Execute)", isOn: $session.dryRunTwoCallBatch)
                Toggle("Simulate owner Touch ID approval for policy check", isOn: $session.dryRunOwnerAuthenticated)

                AdaptiveSplitRow(spacing: 10, verticalSpacing: 6, minSpacer: 8) {
                    Text("Uses a synthetic 32-byte PQ pubkey (`0xabab…`). No key material or broadcast.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                } trailing: {
                    let isBuilding: Bool = if case .building = effectivePlanPreviewState { true } else { false }
                    Button(isBuilding ? "Building…" : "Build Dry-Run Plan") {
                        session.buildDryRunPlan()
                    }
                    .buttonStyle(.cloakProminent)
                    .controlSize(.small)
                    .disabled(isBuilding)
                    .fixedSize()
                }

                switch effectivePlanPreviewState {
                case .idle:
                    EmptyView()
                case .building:
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        Text("Computing CREATE2 routing address, EIP-8141 sigHash, and intent SHA-256…")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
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
                        let trimmedLabel = frame.label.trimmingCharacters(in: .whitespacesAndNewlines)
                        let displayLabel = trimmedLabel.isEmpty ? "Untitled call" : trimmedLabel
                        VStack(alignment: .leading, spacing: 3) {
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
                                verbatim: "Target \(ShieldedWalletAddress.short(frame.target))\(frame.selectorHex.map { " · selector \($0)" } ?? "") · value \(Self.formatWeiDisplay(frame.valueWei))"
                            )
                            .font(.caption2.monospaced())
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                        }
                        .padding(.vertical, 2)
                    }
                    if plan.frameSummaries.count > visibleFrames {
                        let remaining = plan.frameSummaries.count - visibleFrames
                        Button("Show 25 more (\(remaining.formatted()) remaining)") {
                            visibleFrames += 25
                        }
                        .controlSize(.small)
                        .buttonStyle(.cloakPush)
                    }
                    if !decision.disclosures.isEmpty {
                        VStack(alignment: .leading, spacing: 4) {
                            Text("Required disclosures")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(.secondary)
                            ForEach(Array(decision.disclosures.enumerated()), id: \.offset) { _, line in
                                Text(verbatim: "• \(line)")
                                    .font(.caption2)
                                    .foregroundStyle(.secondary)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                    }
                }
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .contentMargins(.top, 8, for: .scrollContent)
    }

    // MARK: - Tab 2: WHIR & leanPCS Lab (Non-ZK Prototype)

    private var whirLabForm: some View {
        let isBusy: Bool = switch effectiveWhirLabState {
        case .checkingStatus, .runningWhir, .runningPrototype: true
        case .idle, .failed: false
        }
        return Form {
            Section {
                VStack(alignment: .leading, spacing: 8) {
                    AdaptiveSplitRow(alignment: .firstTextBaseline, verticalSpacing: 6, minSpacer: 8) {
                        Label("leanPCS / WHIR Component Lab", systemImage: "cpu")
                            .font(.headline)
                    } trailing: {
                        ShieldedWalletPill(
                            words: "Non-ZK Prototype · Synthetic Only",
                            color: .orange,
                            flexible: true
                        )
                    }
                    Text(
                        "Runs upstream leanEthereum/leanPCS WHIR `pcs_claim` commit, open, and verify benchmarks on synthetic GF(2^64) / GF(2^192) vectors (`EvidenceLevel::PcsOpeningVerified`). NOT zero-knowledge and NOT a full application relation prover — real wallet notes are strictly blocked."
                    )
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    TMFlowLayout(spacing: 8, lineSpacing: 6) {
                        externalLinkButton("leanEthereum/leanPCS", url: "https://github.com/leanEthereum/leanPCS")
                        externalLinkButton("leanEthereum/leanVM", url: "https://github.com/leanEthereum/leanVM")
                    }
                }
                .padding(.vertical, 4)
            }

            Section("Live Engine leanPCS / WHIR Runner") {
                if !effectiveIsEvmVaultReady {
                    VStack(alignment: .leading, spacing: 8) {
                        Text(
                            "Live leanPCS RPCs require an unlocked local EVM wallet engine. PQAI Ethereum stays zero-key by default so entering this screen never pops a Keychain prompt."
                        )
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                        TMFlowLayout(spacing: 8, lineSpacing: 6) {
                            Button("Open Privacy Pools v2") { onSelectRail(.privacyPools) }
                                .buttonStyle(.cloakProminent)
                                .controlSize(.small)
                                .fixedSize()
                            Button("Open RAILGUN") { onSelectRail(.railgun) }
                                .buttonStyle(.cloakPush)
                                .controlSize(.small)
                                .fixedSize()
                        }
                    }
                    .padding(.vertical, 2)
                } else {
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
                            Button(effectiveWhirLabState == .runningWhir ? "Proving…" : "Run WHIR pcs_claim") {
                                session.runWhirClaim()
                            }
                            .controlSize(.small)
                            .buttonStyle(.cloakProminent)
                            .disabled(isBusy)
                            .fixedSize()
                            Button(effectiveWhirLabState == .runningPrototype ? "Running…" : "Run Prototype") {
                                session.runPrototypeMembership()
                            }
                            .controlSize(.small)
                            .buttonStyle(.cloakPush)
                            .disabled(isBusy)
                            .fixedSize()
                        }
                    }

                    if case .failed(let msg) = effectiveWhirLabState {
                        ShieldedWalletProblemText(message: msg)
                    } else if isBusy {
                        HStack(spacing: 8) {
                            ProgressView().controlSize(.small)
                            Text("Running local leanPCS computation on synthetic vectors…")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    }

                    if let status = effectiveLeanPcsStatus {
                        LabeledContent("Experimental feature") {
                            ShieldedWalletPill(
                                words: status.experimentalEnabled ? "Enabled in Engine" : "Disabled in Engine",
                                color: status.experimentalEnabled ? .green : .secondary
                            )
                        }
                        LabeledContent("Profile & dialect") {
                            Text(verbatim: "\(status.profileId) · \(status.dialect)")
                                .font(.caption.monospaced())
                                .foregroundStyle(.secondary)
                                .multilineTextAlignment(.trailing)
                        }
                        LabeledContent("Hiding mode") {
                            Text(verbatim: "\(status.hidingMode) · ZK: \(status.isZeroKnowledge ? "yes" : "no")")
                                .font(.caption.monospaced())
                                .foregroundStyle(.secondary)
                        }
                        if !status.unsatisfiedProductionGates.isEmpty {
                            let shownGates = Array(status.unsatisfiedProductionGates.prefix(visibleGates))
                            VStack(alignment: .leading, spacing: 4) {
                                Text("Unsatisfied production gates (\(status.unsatisfiedProductionGates.count.formatted()))")
                                    .font(.caption.weight(.semibold))
                                    .foregroundStyle(.secondary)
                                ForEach(Array(shownGates.enumerated()), id: \.offset) { _, gate in
                                    Text(verbatim: "• \(gate)")
                                        .font(.caption2)
                                        .foregroundStyle(.secondary)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                                if status.unsatisfiedProductionGates.count > visibleGates {
                                    let remaining = status.unsatisfiedProductionGates.count - visibleGates
                                    Button("Show 25 more (\(remaining.formatted()) remaining)") {
                                        visibleGates += 25
                                    }
                                    .controlSize(.small)
                                    .buttonStyle(.cloakPush)
                                }
                            }
                        }
                    }

                    if let w = effectiveWhirResult {
                        let fmtMs: (UInt64) -> String = {
                            (Double($0) / 1000).formatted(.number.precision(.fractionLength(2)))
                        }
                        let rssMb = (Double(w.peakRssBytes) / 1_048_576)
                            .formatted(.number.precision(.fractionLength(1)))
                        let level = w.evidenceLevel ?? "pcs_opening_verified"
                        VStack(alignment: .leading, spacing: 4) {
                            AdaptiveSplitRow(spacing: 8, verticalSpacing: 2, minSpacer: 6) {
                                Label(
                                    "WHIR pcs_claim (n=\(w.numVariables), \(w.committedWords.formatted()) \(w.committedWords == 1 ? "word" : "words"))",
                                    systemImage: w.verifiedByUpstreamWhir ? "checkmark.seal.fill" : "exclamationmark.triangle"
                                )
                                .font(.callout.weight(.medium))
                                .foregroundStyle(w.verifiedByUpstreamWhir ? .green : .orange)
                            } trailing: {
                                ShieldedWalletPill(words: level, color: .teal, flexible: true)
                            }
                            Text(
                                "commit \(fmtMs(w.commitTimeUs)) ms · open \(fmtMs(w.openTimeUs)) ms · verify \(fmtMs(w.verifyTimeUs)) ms · wire \(w.claimWireBytes.formatted()) B · RSS \(rssMb) MB"
                            )
                            .font(.caption.monospacedDigit())
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                            Text(verbatim: w.warning)
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .padding(.vertical, 2)
                    }

                    if let p = effectivePrototypeResult {
                        let fmtMs: (UInt64) -> String = {
                            (Double($0) / 1000).formatted(.number.precision(.fractionLength(2)))
                        }
                        let rssMb = (Double(p.peakRssBytes) / 1_048_576)
                            .formatted(.number.precision(.fractionLength(1)))
                        VStack(alignment: .leading, spacing: 4) {
                            Label(
                                "Prototype Membership (\(p.evidenceLevel ?? p.hidingMode))",
                                systemImage: p.verifiedLocally ? "checkmark.circle.fill" : "exclamationmark.triangle"
                            )
                            .font(.callout.weight(.medium))
                            .foregroundStyle(p.verifiedLocally ? .green : .orange)
                            Text(
                                "prove \(fmtMs(p.proveTimeUs)) ms · verify \(fmtMs(p.verifyTimeUs)) ms · calldata \(p.calldataBytes.formatted()) B · RSS \(rssMb) MB"
                            )
                            .font(.caption.monospacedDigit())
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                            Text(verbatim: p.warning)
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .padding(.vertical, 2)
                    }
                }
            }

            Section("Tracked PQ Ethereum Compatibility Profiles") {
                profileRow(
                    id: "daisugi-devnet-0-abc42c65",
                    dialect: "daisugi_devnet0 · eip-8288/leanSPHINCS-leanvm-daisugi-devnet0",
                    detail: "Pinned single client (Nethermind af50ed19 + Lighthouse 4b0a11e). Live EVM LeanSPHINCS verify interop proven."
                )
                profileRow(
                    id: "leanpcs-draft-20261206-pr15-db77697f",
                    dialect: "lean_pcs_draft_pr15 · GF(2^64) / GF(2^192)",
                    detail: "Upstream leanPCS WHIR rate 1/2 synthetic opening baseline (non-hiding, non-ZK prototype)."
                )
                profileRow(
                    id: "ethrex-eip8288-candidate-efe722b2",
                    dialect: "ethrex_eip8288_candidate · eip-8288/leanSPHINCS-leanvm-v0",
                    detail: "Tracked secondary client dialect for multi-client EIP-8141/8288 conformance."
                )
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .contentMargins(.top, 8, for: .scrollContent)
    }

    // MARK: - Tab 3: BN254 & PQ Migration Posture

    private var postureForm: some View {
        let isRefreshing: Bool = if case .refreshing = effectiveAdvisoryState { true } else { false }
        let adv = effectiveAdvisory
        return Form {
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
                    if case .failed(let msg) = effectiveAdvisoryState {
                        ShieldedWalletProblemText(message: msg)
                    } else if case .loaded = effectiveAdvisoryState {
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
                #endif
            }

            Section("Cloak Post-Quantum Transport & Storage Hardening") {
                LabeledContent("Sync Cache v2") {
                    if let sc = effectiveSyncCacheStatus {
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
                LabeledContent("Sparkle App Updates") {
                    Text("3-stage EdDSA + ML-DSA-65 archive verification")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                LabeledContent("Zcash Vault Derivation") {
                    Text("Isolated 24-word ZIP-32 with QSK support")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                LabeledContent("EVM Execution Guards") {
                    Text("EIP-7702 collision guard ON · raw tail-calls BLOCKED")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }

            Section("Upstream Specifications & Testnet Links") {
                TMFlowLayout(spacing: 8, lineSpacing: 8) {
                    externalLinkButton("daisugi.fyi", url: "https://daisugi.fyi")
                    externalLinkButton("Daisugi Explorer", url: "https://dora.daisugi-devnet-0.ethpandaops.io")
                    externalLinkButton("Daisugi Faucet", url: "https://faucet.daisugi-devnet-0.ethpandaops.io")
                    externalLinkButton("EF BN254 Warning", url: adv.referenceUrl)
                    externalLinkButton("EIP-8141 Spec", url: "https://github.com/ethereum/EIPs/blob/7188434ff8a816c192663fb8b150ae344ad52fa3/EIPS/eip-8141.md")
                    externalLinkButton("leanPCS", url: "https://github.com/leanEthereum/leanPCS")
                    externalLinkButton("leanVM", url: "https://github.com/leanEthereum/leanVM")
                }
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .contentMargins(.top, 8, for: .scrollContent)
    }

    // MARK: - Helpers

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

    private static func formatWeiDisplay(_ raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return "0 wei" }
        if let val = UInt64(trimmed) {
            return "\(val.formatted()) wei"
        }
        if trimmed.count > 20 {
            return "\(trimmed.prefix(10))…\(trimmed.suffix(6)) wei"
        }
        return "\(trimmed) wei"
    }

    private func addressRow(_ title: String, value: String) -> some View {
        AdaptiveSplitRow(verticalSpacing: 4, minSpacer: 8) {
            Text(title)
                .foregroundStyle(.primary)
        } trailing: {
            ShieldedWalletAddress(address: value, sensitive: false, copyLabel: "Copy \(title)")
        }
    }

    private func profileRow(id: String, dialect: String, detail: String) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(verbatim: id)
                .font(.callout.monospaced().weight(.medium))
                .fixedSize(horizontal: false, vertical: true)
            Text(verbatim: dialect)
                .font(.caption.monospaced())
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            Text(detail)
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.vertical, 2)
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
}
#endif
