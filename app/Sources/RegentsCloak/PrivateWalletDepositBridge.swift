import AppKit
import CloakChat
import CloakControl
import CloakFFI
import CloakSupervisor
import Foundation
import Observation
import SwiftUI

struct CloakFundedSourceWallet: Identifiable, Equatable, Sendable {
    enum SourceKind: String, Sendable {
        case taskmarket, poidh, darkbloom, antseed, venice, surplus, openGradient
    }
    enum ReadState: Equatable, Sendable { case unchecked, loaded, unavailable(String) }
    let id: String; let kind: SourceKind; let category, label: String; let address: String?; let stableMicroUsd: UInt64; let nativeWei: String
    let readState: ReadState
    init(id: String, kind: SourceKind, category: String, label: String, address: String?, stableMicroUsd: UInt64, nativeWei: String, readState: ReadState = .loaded) {
        self.id = id; self.kind = kind; self.category = category; self.label = label; self.address = address; self.stableMicroUsd = stableMicroUsd; self.nativeWei = nativeWei; self.readState = readState
    }
    var hasNonZeroNativeWei: Bool {
        let clean = nativeWei.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty, clean.allSatisfy(\.isASCII), clean.allSatisfy(\.isNumber) else { return false }
        return clean.contains { $0 != "0" }
    }
    var hasNonZeroBalance: Bool { stableMicroUsd > 0 || hasNonZeroNativeWei }
    var hasBaseEthGas: Bool { hasNonZeroNativeWei && (Double(nativeWei.trimmingCharacters(in: .whitespacesAndNewlines)) ?? 0) >= 100_000_000_000_000 }
    var balanceSummary: String {
        if case .unchecked = readState { return "Not checked" }
        if case .unavailable = readState { return hasNonZeroBalance ? "\(loadedAmountSummary) (stale)" : "Unavailable" }
        return loadedAmountSummary
    }
    private var loadedAmountSummary: String {
        var parts: [String] = []
        if stableMicroUsd > 0 { parts.append("\(TaskmarketHelpers.formatMicro(stableMicroUsd)) \(kind == .darkbloom ? "USD" : "USDC")") }
        if hasNonZeroNativeWei { parts.append("\(VeniceBaseTokens.format18Decimal(nativeWei, maxFractionDigits: 5)) ETH") }
        return parts.isEmpty ? "$0.00" : parts.joined(separator: " · ")
    }
}

@MainActor @Observable final class CloakFundedWalletsStore {
    static let shared = CloakFundedWalletsStore()
    private(set) var allSources: [CloakFundedSourceWallet] = []; private(set) var localPersonas: [KnownPersonaAddress] = []; private(set) var isScanning = false; private(set) var lastCheckedAt: Date?
    var fundedSources: [CloakFundedSourceWallet] { allSources.filter(\.hasNonZeroBalance) }
    func knownPersonaAddresses() -> [KnownPersonaAddress] {
        var seen = Set<String>(), out: [KnownPersonaAddress] = []
        for p in allSources.compactMap({ s in s.address.map { KnownPersonaAddress(label: s.label, address: $0) } }) + localPersonas {
            if seen.insert(p.address.lowercased()).inserted { out.append(p) }
        }
        return out
    }
    private static func discoverLocalSources(priority: TaskPriority) async -> [(CloakFundedSourceWallet.SourceKind, String, String, String)] {
        let dataDir = Launch.layout.support.path
        let tmAddr: String? = await Task.detached(priority: priority) {
            struct R: Encodable { let dataDir: String }
            let s: TMSnapshot? = try? CloakFFI.invoke("taskmarket.snapshot", params: R(dataDir: dataDir))
            return s?.walletStatus?.walletAddress ?? s?.config.wallet.walletAddress
        }.value
        let poidhAddr: String? = await Task.detached(priority: priority) {
            struct R: Encodable { let dataDir: String }
            let s: PoidhWalletStatusDTO? = try? CloakFFI.invoke("poidh.wallet_status", params: R(dataDir: dataDir))
            return s?.configured == true ? s?.walletAddress : nil
        }.value
        var found: [(CloakFundedSourceWallet.SourceKind, String, String, String)] = []
        if let tmAddr, !tmAddr.isEmpty { found.append((.taskmarket, "Work", "Taskmarket · Base", tmAddr)) }
        if let poidhAddr, !poidhAddr.isEmpty { found.append((.poidh, "Work", "POIDH · Base", poidhAddr)) }
        if let v = try? await VeniceWalletKeychain.address(), !v.isEmpty { found.append((.venice, "Cloud", "Venice · Base", v)) }
        if let s = try? await SurplusWalletKeychain.address(), !s.isEmpty { found.append((.surplus, "Cloud", "Surplus · Base", s)) }
        if let og = try? await OpenGradientWalletKeychain.address(), !og.isEmpty { found.append((.openGradient, "Cloud", "OpenGradient · Base", og)) }
        return found
    }

    func ensureLocalPersonaAddressesLoaded() async {
        guard localPersonas.isEmpty else { return }
        localPersonas = await Self.discoverLocalSources(priority: .utility).map {
            KnownPersonaAddress(label: $0.2, address: $0.3)
        }
    }

    func refresh(settings: AppSettings = .standard, supervisor: Supervisor = Launch.supervisor) async {
        guard !isScanning else { return }; isScanning = true; defer { isScanning = false }
        let torSocket = supervisor.torSocket, profile = settings.effectiveSecurityProfile, profileRaw = profile.rawValue, dataDir = Launch.layout.support.path
        let canQueryOverTor = !settings.offlineSessionEnforced
            && profile == .privateCloud
            && settings.tokenTor
            && supervisor.phase == .running
            && torSocket != nil
        let candidates = await Self.discoverLocalSources(priority: .userInitiated)
        let prevByID = Dictionary(uniqueKeysWithValues: allSources.map { ($0.id, $0) })
        var results: [CloakFundedSourceWallet] = []
        var anyRpcSucceeded = false
        for (kind, cat, label, addr) in candidates {
            let id = "\(kind.rawValue)-\(addr.lowercased())", prev = prevByID[id]
            var stable: UInt64 = prev?.stableMicroUsd ?? 0; var wei = prev?.nativeWei ?? "0"
            var readState: CloakFundedSourceWallet.ReadState = prev?.readState ?? .unchecked
            if canQueryOverTor, let sock = torSocket {
                let bal: TMWalletBalance? = await Task.detached(priority: .userInitiated) { struct U: Encodable { let dataDir, securityProfile: String; let torSocksUnixPath: String? }; struct P: Encodable { let dataDir: String; let chainId: UInt64; let walletAddress: String }; _ = try? CloakFFI.invoke("taskmarket.update_config", params: U(dataDir: dataDir, securityProfile: profileRaw, torSocksUnixPath: sock)) as TMSnapshot; return try? CloakFFI.invoke("taskmarket.wallet_balance", params: P(dataDir: dataDir, chainId: 8453, walletAddress: addr)) as TMWalletBalance }.value
                if let bal, bal.rpcError == nil {
                    stable = bal.stableMicroUsd; wei = bal.nativeWei; readState = .loaded; anyRpcSucceeded = true
                } else {
                    readState = .unavailable(bal?.rpcError ?? "Base RPC read failed over Tor")
                }
            } else if prev == nil {
                readState = .unchecked
            }
            results.append(CloakFundedSourceWallet(id: id, kind: kind, category: cat, label: label, address: addr, stableMicroUsd: stable, nativeWei: wei, readState: readState))
        }
        #if DARKBLOOM
        if let db = AppDelegate.current?.madeDarkbloomMode, let bal = db.cloudEarnings?.balanceMicroUsd, bal > 0 { results.append(CloakFundedSourceWallet(id: "darkbloom-payout", kind: .darkbloom, category: "Work", label: "Darkbloom · Payout Balance", address: nil, stableMicroUsd: bal, nativeWei: "0", readState: .loaded)) }
        #endif
        allSources = results
        if anyRpcSucceeded || candidates.isEmpty { lastCheckedAt = .now }
    }
}

struct SendToPrivateWalletSheet: View {
    let initialSourceKind: CloakFundedSourceWallet.SourceKind; var onClose: (() -> Void)? = nil
    @Environment(\.dismiss) private var dismiss
    @Bindable var settings: AppSettings = .standard; @Bindable var shielded: ShieldedWallet = .shared; @Bindable var fundedStore: CloakFundedWalletsStore = .shared
    let supervisor: Supervisor = Launch.supervisor
    @State private var rail: PrivateDepositRailChoice = PrivateDepositRailChoice.saved; @State private var selectedSourceID = ""; @State private var asset = "USDC"; @State private var amountText = ""; @State private var useGaslessEthPPv2 = false
    @State private var busy = false; @State private var statusMessage: String?; @State private var errorMessage: String?; @State private var step1TxRef: String?; @State private var completedShield: ShieldedWallet.PendingShieldDeposit?
    @State private var directShieldReceipt: (txHash: String, detail: String, tone: Tone)?
    @State private var freshDarkbloomDest: String?
    @State private var allocatingDarkbloom = false
    @State private var allocateGeneration: UInt64 = 0
    @State private var sweepingVaultIndex: UInt32?
    @State private var vaultsLimit = 4
    @State private var openedShieldedPane = false
    @State private var navigatingToPrivate = false
    @State private var showDarkbloomPayoutsBrowser = false
    private var isBusyAction: Bool { busy || allocatingDarkbloom || sweepingVaultIndex != nil }

    private var selectableSources: [CloakFundedSourceWallet] {
        var list = fundedStore.allSources
        if initialSourceKind == .darkbloom && !list.contains(where: { $0.kind == .darkbloom }) {
            list.insert(CloakFundedSourceWallet(id: "darkbloom-payout", kind: .darkbloom, category: "Work", label: "Darkbloom · Payout Balance", address: nil, stableMicroUsd: 0, nativeWei: "0"), at: 0)
        }
        if initialSourceKind == .antseed && !list.contains(where: { $0.kind == .antseed }) {
            list.insert(CloakFundedSourceWallet(
                id: "antseed-payout", kind: .antseed, category: "Work",
                label: "Antseed · Colony & Earnings", address: nil, stableMicroUsd: 0, nativeWei: "0"
            ), at: 0)
        }
        return list
    }
    private var isExternalPayout: Bool { activeSource?.kind == .darkbloom || activeSource?.kind == .antseed }
    private var activeSource: CloakFundedSourceWallet? { selectableSources.first(where: { $0.id == selectedSourceID }) ?? selectableSources.first(where: { $0.kind == initialSourceKind }) ?? selectableSources.first }
    private var needsGaslessFallback: Bool {
        rail == .privacyPoolsV2 && asset == "USDC" && activeSource != nil
            && !isExternalPayout && activeSource?.hasBaseEthGas == false
    }
    private var willUseRelayPermit: Bool { rail == .railgun || (needsGaslessFallback && useGaslessEthPPv2) }
    private var profileAllowed: Bool { !settings.offlineSessionEnforced && settings.effectiveSecurityProfile == .privateCloud }
    private var torReady: Bool { settings.tokenTor && !shielded.allowDirectWithoutTor && supervisor.phase == .running && supervisor.torSocket != nil }
    private var privateDest: String? { if case .ready(let opened) = shielded.phase { return opened.publicAddress }; return nil }
    private var guardsReady: Bool { profileAllowed && torReady && settings.anonFundsTermsAccepted && privateDest != nil }
    private var activePoolSnap: PoolAnonymitySnapshot? { rail == .privacyPoolsV2 ? (shielded.privacyPoolsPoolSnapshot ?? shielded.privacyPoolsState?.poolStats) : shielded.poolSnapshot }
    private var privacyBucketHint: CleanBucketSnap? {
        let sym = (rail == .privacyPoolsV2 && asset == "ETH") ? "ETH" : "USDC"
        return ShieldedPoolAdvisor.snapToCleanBucket(amountDecimal: amountText.replacingOccurrences(of: "$", with: ""), tokenSymbol: sym, snapshot: activePoolSnap, isExit: false)
    }

    var body: some View {
        ActionSheetChrome(title: "Deposit into Private Funds", subtitle: "2-step deposit over Tor: Step 1 transfers publicly to staging, Step 2 shields into the pool.", symbol: "lock.shield.fill", width: 600, minWidth: 320, minHeight: 460, height: 680, maxHeight: 740, onDismissRequest: { if !isBusyAction { close() } }) {
            Form {
                Section("2-Step Deposit Progress") {
                    let step1Done = step1TxRef != nil || directShieldReceipt?.tone == .ready
                    let step2Done = directShieldReceipt?.tone == .ready
                    let step1Label = Label(step1Done ? "Step 1 of 2 · Public transfer ✓" : "Step 1 of 2 · Public transfer", systemImage: step1Done ? "checkmark.circle.fill" : "1.circle.fill").font(.caption.weight(.semibold)).foregroundStyle(step1Done ? .green : .accentColor)
                    let step2Label = Label(step2Done ? "Step 2 of 2 · Shielded into pool ✓" : "Step 2 of 2 · Shield into pool (required)", systemImage: step2Done ? "checkmark.circle.fill" : "2.circle.fill").font(.caption.weight(.semibold)).foregroundStyle(step2Done ? .green : (step1Done ? .orange : .secondary))
                    VStack(alignment: .leading, spacing: 6) {
                        ViewThatFits(in: .horizontal) {
                            HStack(spacing: 6) {
                                step1Label.fixedSize()
                                Image(systemName: "arrow.forward").font(.caption2).foregroundStyle(.secondary).accessibilityHidden(true)
                                step2Label.fixedSize()
                            }
                            VStack(alignment: .leading, spacing: 4) {
                                step1Label.fixedSize(horizontal: false, vertical: true)
                                step2Label.fixedSize(horizontal: false, vertical: true)
                            }
                        }
                        Label(step2Done ? "Step 2 complete: funds were shielded directly into \(rail.shortTitle) over Tor." : (step1Done ? "Step 1 complete — NOT private yet! Funds are sitting on your public 0x staging address. Complete Step 2 below to shield into \(rail.shortTitle)." : (activeSource?.kind == .darkbloom ? "Not private after Step 1: withdrawing from console.darkbloom.dev to a fresh 0x staging address is public on-chain. Complete Step 2 (Shield into pool) for privacy." : "Not private after Step 1: moving funds to your Private Funds 0x staging address is public on-chain. Complete Step 2 (Shield into pool) for privacy.")), systemImage: step2Done ? "checkmark.shield.fill" : (step1Done ? "exclamationmark.triangle.fill" : "info.circle.fill")).font(.caption).foregroundStyle(step2Done ? .green : (step1Done ? .orange : .secondary)).fixedSize(horizontal: false, vertical: true)
                    }.padding(.vertical, 2)
                }
                Section("Privacy & Tor Gate (Required)") {
                    if guardsReady {
                        Label("All privacy gates verified · \(settings.securityProfile.title) · Isolated Tor · Vault ready", systemImage: "checkmark.shield.fill").font(.caption).foregroundStyle(.green).fixedSize(horizontal: false, vertical: true)
                    } else {
                        guardRow(
                            "Security profile",
                            ok: profileAllowed,
                            detail: profileAllowed
                                ? settings.securityProfile.title
                                : (settings.offlineSessionEnforced
                                    ? "Blocked by Offline Session"
                                    : "Requires All modes (currently \(settings.effectiveSecurityProfile.title))")
                        ) {
                            if settings.offlineSessionEnforced {
                                Button("End Offline Session") { settings.offlineSessionEnforced = false }.controlSize(.small)
                            } else {
                                Button("Open Settings") { AppDelegate.current?.showSettings(on: .general) }.controlSize(.small)
                            }
                        }
                        guardRow("Tor isolation", ok: torReady, detail: torReady ? "Tor active · isolated circuits" : (!settings.tokenTor || shielded.allowDirectWithoutTor ? "Tor must be ON (clearnet blocked)" : "Cloak Tor not running")) { Button("Turn On Tor & Start") { settings.tokenTor = true; shielded.allowDirectWithoutTor = false; _ = supervisor.send(.start) }.buttonStyle(.cloakProminent).controlSize(.small).disabled(!profileAllowed) }
                        let vaultDetail = !settings.anonFundsTermsAccepted ? "Accept Private Funds Beta Terms first"
                            : privateDest.map { "Ready (\(ShieldedWalletAddress.short($0)))" } ?? {
                                switch shielded.phase {
                                case .noWallet: "No Private Funds wallet yet — create or import one first"
                                case .locked: "Private Funds wallet is locked — unlock with Touch ID"
                                case .opening: "Opening Private Funds vault…"
                                case .ready(let o) where !o.canSend: "View-only wallet cannot receive staging deposits"
                                case .failed(let m): m
                                default: "Open & unlock Private Funds first"
                                }
                            }()
                        guardRow("Private Funds vault", ok: settings.anonFundsTermsAccepted && privateDest != nil, detail: vaultDetail) {
                            if case .locked = shielded.phase {
                                Button(shielded.unlocking ? "Unlocking…" : "Unlock…") { shielded.unlock() }
                                    .buttonStyle(.cloakProminent)
                                    .controlSize(.small)
                                    .disabled(shielded.unlocking)
                            } else {
                                Button("Open Private Funds") { closeAndOpenPrivate(prefill: nil) }.controlSize(.small)
                            }
                        }
                    }
                }
                Section("Private Destination Rail") {
                    ViewThatFits(in: .horizontal) {
                        Picker("Private Rail", selection: $rail) { ForEach(PrivateDepositRailChoice.allCases) { Text($0.title).tag($0) } }.pickerStyle(.segmented).labelsHidden().fixedSize()
                        Picker("Private Rail", selection: $rail) { ForEach(PrivateDepositRailChoice.allCases) { Text($0.shortTitle).tag($0) } }.pickerStyle(.segmented).labelsHidden()
                    }.disabled(isBusyAction)
                    Text(rail.subtitle).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    if let dest = privateDest { LabeledContent("Staging 0x address (Step 1 · public)") { ShieldedWalletAddress(address: dest, sensitive: false, copyLabel: "Copy staging address") } }
                }
                Section("Source Wallet & Amount") {
                    if !selectableSources.isEmpty {
                        LabeledContent("From") {
                            HStack(spacing: 8) {
                                Picker("From", selection: $selectedSourceID) {
                                    ForEach(selectableSources) { w in
                                        Text(verbatim: "\(w.label) (\(w.balanceSummary))").tag(w.id)
                                    }
                                }
                                .pickerStyle(.menu)
                                .labelsHidden()
                                .disabled(isBusyAction)
                                if fundedStore.isScanning {
                                    ProgressView().controlSize(.small)
                                } else {
                                    Button { Task { await fundedStore.refresh() } } label: {
                                        Image(systemName: "arrow.clockwise")
                                    }
                                    .buttonStyle(.borderless)
                                    .fixedSize()
                                    .disabled(isBusyAction)
                                    .help("Refresh balances over Tor")
                                    .accessibilityLabel("Refresh balances over Tor")
                                }
                            }
                        }
                    }
                    if isExternalPayout { darkbloomGuideRow }
                    else if let src = activeSource {
                        if let addr = src.address { LabeledContent("Source address") { ShieldedWalletAddress(address: addr, sensitive: false) } }
                        LabeledContent("Available") { Text(src.balanceSummary).font(.callout.weight(.semibold)).monospacedDigit().multilineTextAlignment(.trailing).fixedSize(horizontal: false, vertical: true) }
                        if rail == .privacyPoolsV2 {
                            LabeledContent("Asset") {
                                AdaptiveSegmentedPicker(title: "Asset", selection: $asset) {
                                    Text("Base USDC").tag("USDC")
                                    Text("Base ETH").tag("ETH")
                                }.disabled(isBusyAction)
                            }
                        }
                        else { LabeledContent("Bridge route") { Text("Base USDC → Ethereum ETH (gasless EIP-3009 over Tor)").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) } }
                        if needsGaslessFallback {
                            let gaslessCopy = "\(src.label) has 0 Base ETH for L2 gas. Cross-wallet gas sponsoring is "
                                + "disabled to keep Work and Cloud addresses unlinkable — bridge gaslessly via EIP-3009 over Tor instead."
                            Toggle(isOn: $useGaslessEthPPv2) {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text("Gasless Tor Permit ($0 Base ETH needed)")
                                        .font(.callout.weight(.medium))
                                        .fixedSize(horizontal: false, vertical: true)
                                    Text(gaslessCopy)
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                            }
                            .toggleStyle(.switch)
                            .disabled(isBusyAction)
                        }
                        let hasSelectedBalance = (rail == .privacyPoolsV2 && asset == "ETH") ? src.hasNonZeroNativeWei : (src.stableMicroUsd > 0)
                        let amountField = TextField("Amount", text: $amountText, prompt: Text(asset == "ETH" && rail == .privacyPoolsV2 ? "0.05" : "10.00")).labelsHidden().textFieldStyle(.roundedBorder).monospacedDigit().disabled(busy)
                        let presetButtons = HStack(spacing: 6) {
                            Button("50%") { fillFraction(0.5, from: src) }.controlSize(.small).fixedSize().disabled(!hasSelectedBalance || busy)
                            Button("Max") { fillFraction(1.0, from: src) }.controlSize(.small).fixedSize().disabled(!hasSelectedBalance || busy)
                        }
                        LabeledContent("Amount (\(rail == .railgun ? "USDC" : asset))") {
                            AdaptiveSplitRow(spacing: 6, verticalSpacing: 6, minSpacer: nil, stackedAlignment: .trailing) {
                                amountField.frame(minWidth: 96, maxWidth: 150)
                            } trailing: { presetButtons }
                        }
                        if let hint = privacyBucketHint {
                            let sym = rail == .privacyPoolsV2 && asset == "ETH" ? "ETH" : "USDC"
                            AdaptiveSplitRow(verticalSpacing: 5, minSpacer: 6) {
                                Label("Unique amount reduces anonymity set.", systemImage: "eye.trianglebadge.exclamationmark").font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                            } trailing: {
                                Button("Snap to \(hint.suggestedAmount) \(sym)\(hint.remainderText.map { " (leave \($0))" } ?? "")") { amountText = hint.suggestedAmount }.buttonStyle(.cloakPush).controlSize(.mini).fixedSize()
                            }
                        }
                    } else { Text("Create or fund a Work or Cloud Base wallet first.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
                }
                if let statusMessage { Section { Label { Text(verbatim: statusMessage) } icon: { Image(systemName: "checkmark.circle.fill") }.font(.callout).foregroundStyle(.green).fixedSize(horizontal: false, vertical: true) } }
                if let errorMessage { Section { Label { Text(verbatim: errorMessage) } icon: { Image(systemName: "exclamationmark.triangle.fill") }.font(.callout).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true) } }
                if let ds = directShieldReceipt {
                    Section("Step 2 Direct Shield Result") {
                        InlineNoticeBanner(ds.detail, tone: ds.tone)
                        LabeledContent("Shield Transaction") { ShieldedWalletAddress(address: ds.txHash, sensitive: false) }
                    }
                }
                if let tx = step1TxRef { Section("Step 2 of 2 — Shield into \(rail.shortTitle) (Required for Privacy)") { LabeledContent("Step 1 Transfer / Intent") { ShieldedWalletAddress(address: tx, sensitive: false) }; Button { closeAndOpenPrivate(prefill: completedShield) } label: { Label("Step 2: Open Private Funds & Shield Now", systemImage: "lock.shield.fill") }.buttonStyle(.cloakProminent) } }
            }.formStyle(.grouped).scrollContentBackground(.hidden).contentMargins(.top, 8, for: .scrollContent)
        } footer: {
            let showPrimary = !isExternalPayout && step1TxRef == nil
            let primaryDisabled = !guardsReady || activeSource == nil || amountText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || busy
            let closeBtn = Button("Close") { if !isBusyAction { close() } }.keyboardShortcut(.cancelAction).disabled(isBusyAction).fixedSize()
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 10) {
                    if busy { ProgressView().controlSize(.small); Text("Submitting Step 1 over Tor…").font(.caption).foregroundStyle(.secondary).lineLimit(1).fixedSize() }
                    Spacer(minLength: 4)
                    closeBtn
                    if showPrimary { Button(willUseRelayPermit ? "Step 1: Bridge to Staging (Tor · $0 ETH)" : "Step 1: Transfer to Staging (Tor)") { Task { await executeTransfer() } }.buttonStyle(.cloakProminent).disabled(primaryDisabled).fixedSize() }
                }
                HStack(spacing: 8) {
                    if busy { ProgressView().controlSize(.small) }
                    Spacer(minLength: 4)
                    closeBtn
                    if showPrimary { Button(willUseRelayPermit ? "Step 1: Bridge (Tor)" : "Step 1: Transfer (Tor)") { Task { await executeTransfer() } }.buttonStyle(.cloakProminent).disabled(primaryDisabled).fixedSize() }
                }
                VStack(alignment: .trailing, spacing: 8) {
                    if busy { HStack(spacing: 6) { ProgressView().controlSize(.small); Text("Submitting Step 1 over Tor…").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }.frame(maxWidth: .infinity, alignment: .leading) }
                    HStack(spacing: 8) {
                        Spacer(minLength: 0); closeBtn
                        if showPrimary { Button(willUseRelayPermit ? "Bridge (Tor)" : "Transfer (Tor)") { Task { await executeTransfer() } }.buttonStyle(.cloakProminent).disabled(primaryDisabled).fixedSize() }
                    }
                }
            }
        }
        .onChange(of: rail) { _, next in
            PrivateDepositRailChoice.saved = next
            if next == .railgun { asset = "USDC" }
            resetTransientStepState()
            if guardsReady && isExternalPayout {
                let net: ShieldedWalletNetwork = next == .privacyPoolsV2 ? .base : .ethereum
                Task { do { try await shielded.switchNetworkAndAwaitReady(net); _ = try await shielded.loadEphemeralVaults() } catch { errorMessage = ShieldedWallet.message(for: error) ?? error.localizedDescription } }
            }
        }
        .onChange(of: selectedSourceID) { resetTransientStepState() }
        .onChange(of: asset) { resetTransientStepState() }
        .modalEditingGuard(isBusyAction || !amountText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        .onChange(of: PrivateFundsLifecycle.shared.sessionGeneration) { _, _ in if !isBusyAction { close() } }
        .onChange(of: needsGaslessFallback, initial: true) { _, need in if need { useGaslessEthPPv2 = true } }
        .task {
            if settings.anonFundsTermsAccepted {
                if case .closed = shielded.phase { openedShieldedPane = true }
                shielded.setPaneVisible(true)
            }
            await fundedStore.refresh()
            if selectedSourceID.isEmpty, let match = selectableSources.first(where: { $0.kind == initialSourceKind }) ?? selectableSources.first { selectedSourceID = match.id }
            if initialSourceKind == .poidh {
                rail = .privacyPoolsV2
                asset = "ETH"
            }
            if needsGaslessFallback { useGaslessEthPPv2 = true }
            if guardsReady { _ = try? await shielded.loadEphemeralVaults() }
        }
        .onDisappear { if openedShieldedPane && !navigatingToPrivate { shielded.setPaneVisible(false); openedShieldedPane = false } }
        .cloakExternalBrowserSheet(Binding(
            get: { showDarkbloomPayoutsBrowser ? URL(string: "https://console.darkbloom.dev/") : nil },
            set: { if $0 == nil { showDarkbloomPayoutsBrowser = false } }
        ))
    }

    private var externalPayoutTag: String { activeSource?.kind == .antseed ? "antseed" : "darkbloom" }
    private var externalPayoutName: String { activeSource?.kind == .antseed ? "Antseed" : "Darkbloom" }
    private var darkbloomVaults: [EphemeralVaultStatus] {
        shielded.ephemeralVaults.filter { $0.target.lowercased().contains(externalPayoutTag) && !$0.isSwept }
    }
    private var darkbloomGuideRow: some View {
        let isAntseed = activeSource?.kind == .antseed
        let intro = isAntseed
            ? "Step 1 (Public): Derive a fresh Base staging 0x address below so Antseed Colony payouts or CLI withdrawals "
                + "never cluster with personal wallets, then bind it in Colony → Payout wallet link or withdraw to it. "
                + "Step 2 (Private): Once settled, shield directly below into \(rail.shortTitle) over Tor."
            : "Step 1 (Public): Derive a fresh one-time staging 0x address below (so Darkbloom payouts never cluster "
                + "with Taskmarket or personal deposits) and withdraw a round bucket amount from console.darkbloom.dev. "
                + "Step 2 (Private): Once settled, shield directly below into \(rail.shortTitle) over Tor."
        return VStack(alignment: .leading, spacing: 8) {
            Text(intro).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            Label(rail == .privacyPoolsV2 ? "Gas tip (Base): ETH payouts shield directly. For Base USDC, include ~0.0002 Base ETH on that same fresh staging address (never from your main wallet) so Step 2 can approve & shield." : "Gas tip (Ethereum): ETH payouts shield directly into RAILGUN 0zk. ERC-20 USDC requires ETH gas on that same fresh staging address (never from your main wallet).", systemImage: "fuelpump").font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            if let addr = freshDarkbloomDest {
                LabeledContent("Fresh \(externalPayoutName) staging 0x") {
                    ShieldedWalletAddress(address: addr, sensitive: false, copyLabel: "Copy fresh \(externalPayoutName) address")
                }
            }
            TMFlowLayout(spacing: 8) {
                Button(allocatingDarkbloom ? "Deriving…" : (freshDarkbloomDest == nil ? "Step 1: Fresh Staging Address" : "New Staging Address")) {
                    allocateGeneration &+= 1
                    let gen = allocateGeneration
                    let expectedKind = activeSource?.kind
                    let expectedRail = rail
                    allocatingDarkbloom = true
                    errorMessage = nil
                    let cid: UInt64 = expectedRail == .privacyPoolsV2 ? 8453 : 1
                    let purpose = isAntseed ? "antseed_payout" : "darkbloom_payout"
                    let label = "\(externalPayoutName) Payout"
                    Task {
                        defer {
                            if gen == allocateGeneration && activeSource?.kind == expectedKind && rail == expectedRail {
                                allocatingDarkbloom = false
                            }
                        }
                        do {
                            let addr = try await shielded.allocateEphemeralRecipient(
                                purpose: purpose, destinationLabel: label, chainId: cid
                            ).address
                            guard gen == allocateGeneration, activeSource?.kind == expectedKind, rail == expectedRail else { return }
                            freshDarkbloomDest = addr
                            _ = try? await shielded.loadEphemeralVaults()
                        } catch {
                            guard gen == allocateGeneration, activeSource?.kind == expectedKind, rail == expectedRail else { return }
                            errorMessage = ShieldedWallet.message(for: error)
                        }
                    }
                }.controlSize(.small).disabled(!guardsReady || allocatingDarkbloom)
                if !isAntseed {
                    Button { showDarkbloomPayoutsBrowser = true } label: {
                        Label("Open Darkbloom Payouts", systemImage: "arrow.up.right.square")
                    }.controlSize(.small)
                }
                Button("Refresh Balances") { Task { _ = try? await shielded.loadEphemeralVaults() } }.controlSize(.small).disabled(!guardsReady || sweepingVaultIndex != nil)
                Button("Step 2: Open Private Funds…") { closeAndOpenPrivate(prefill: .init(rail: rail, network: rail == .privacyPoolsV2 ? .base : .ethereum, symbol: "USDC", amount: "")) }.controlSize(.small).disabled(!guardsReady)
            }
            if !darkbloomVaults.isEmpty {
                Divider()
                Text("\(externalPayoutName) Staging Addresses (Step 2 Direct Shield)")
                    .font(.caption.weight(.semibold)).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                LazyVStack(alignment: .leading, spacing: 8) {
                    ForEach(darkbloomVaults.prefix(vaultsLimit)) { v in
                        let balancesText = ShieldedEphemeralVaultFormatter.liveBalances(v, includePrefix: false)
                        let vaultAction = Group {
                            if sweepingVaultIndex == v.addressIndex { ProgressView().controlSize(.small) }
                            else if v.hasRecoverableBalance {
                                Button("Step 2: Shield into \(rail == .privacyPoolsV2 ? "PPv2" : "0zk")") {
                                    sweepingVaultIndex = v.addressIndex; errorMessage = nil; statusMessage = nil; directShieldReceipt = nil
                                    let net: ShieldedWalletNetwork = rail == .privacyPoolsV2 ? .base : .ethereum
                                    Task {
                                        defer { sweepingVaultIndex = nil }
                                        do {
                                            try await shielded.switchNetworkAndAwaitReady(net)
                                            let r = try await shielded.sweepEphemeralVault(addressIndex: v.addressIndex)
                                            let outcome = ShieldedEphemeralVaultFormatter.sweepOutcome(r, index: v.addressIndex, step2: true)
                                            directShieldReceipt = (r.txHash, outcome.text, outcome.tone)
                                        } catch { errorMessage = ShieldedWallet.message(for: error) ?? error.localizedDescription }
                                    }
                                }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize().disabled(!guardsReady || sweepingVaultIndex != nil)
                            } else if let blocked = v.sweepBlockedReason {
                                Text(verbatim: blocked).font(.caption2).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                            } else { Text("Awaiting payout").font(.caption2).foregroundStyle(.tertiary).fixedSize() }
                        }
                        AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, minSpacer: 8, trailingWrap: .trailing) {
                            VStack(alignment: .leading, spacing: 2) {
                                HStack(spacing: 6) {
                                    Text("Vault #\(v.addressIndex.formatted())").font(.caption.weight(.semibold)).monospacedDigit().fixedSize()
                                    ShieldedWalletAddress(address: v.ephemeralAddress, sensitive: false)
                                }
                                Text(balancesText).font(.caption2.monospacedDigit()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            }
                        } trailing: {
                            vaultAction
                        }
                        .padding(8).background(Color.primary.opacity(0.035), in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                    }
                }
                PagedListFooter(total: darkbloomVaults.count, visible: $vaultsLimit, step: 10, suffix: "left", style: .link)
            }
        }
    }
    private func guardRow<Action: View>(_ title: String, ok: Bool, detail: String, @ViewBuilder action: () -> Action) -> some View {
        ViewThatFits(in: .horizontal) {
            LabeledContent(title) { HStack(spacing: 8) { Label(detail, systemImage: ok ? "checkmark.circle.fill" : "exclamationmark.triangle.fill").font(.caption).foregroundStyle(ok ? .green : .orange).fixedSize(); if !ok { action().fixedSize() } } }
            VStack(alignment: .leading, spacing: 4) { Text(title).font(.callout); Label(detail, systemImage: ok ? "checkmark.circle.fill" : "exclamationmark.triangle.fill").font(.caption).foregroundStyle(ok ? .green : .orange).fixedSize(horizontal: false, vertical: true); if !ok { action() } }
        }
    }
    private func resetTransientStepState() {
        errorMessage = nil
        statusMessage = nil
        step1TxRef = nil
        completedShield = nil
        directShieldReceipt = nil
        freshDarkbloomDest = nil
        allocatingDarkbloom = false
        allocateGeneration &+= 1
    }
    private func fillFraction(_ fraction: Double, from src: CloakFundedSourceWallet) {
        if rail == .privacyPoolsV2 && asset == "ETH" {
            let digits = src.nativeWei.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !digits.isEmpty, digits.allSatisfy(\.isNumber) else { return }
            let spendableWei = Self.subtractGasReserveWei(digits, reserveWei: fraction >= 1.0 ? 200_000_000_000_000 : 0)
            let targetWei = fraction < 1.0 ? Self.divideDecimalByTwoFloor(spendableWei) : spendableWei
            amountText = Self.formatDecimalFloor(atomic: targetWei, decimals: 18, maxFractionDigits: 6)
        } else if src.stableMicroUsd > 0 {
            let targetMicros = fraction < 1.0 ? (src.stableMicroUsd / 2) : src.stableMicroUsd
            amountText = Self.formatDecimalFloor(atomic: String(targetMicros), decimals: 6, maxFractionDigits: 6, minFractionDigits: 2)
        }
    }
    private static func subtractGasReserveWei(_ digits: String, reserveWei: UInt64) -> String {
        guard reserveWei > 0 else { return digits }
        if let val = UInt64(digits) { return String(val > reserveWei ? val - reserveWei : 0) }
        // Balance exceeds UInt64.max (~18.4 ETH): subtract reserve from low 18 digits via Decimal.
        guard let dec = Decimal(string: digits) else { return digits }
        let rem = max(Decimal(0), dec - Decimal(reserveWei))
        return NSDecimalNumber(decimal: rem).stringValue
    }
    private static func divideDecimalByTwoFloor(_ digits: String) -> String {
        var out = ""; var rem = 0
        for ch in digits { let d = rem * 10 + Int(ch.asciiValue! - 48); let q = d / 2; rem = d % 2; if !(out.isEmpty && q == 0) { out.append(String(q)) } }
        return out.isEmpty ? "0" : out
    }
    private static func formatDecimalFloor(atomic: String, decimals: Int, maxFractionDigits: Int, minFractionDigits: Int = 0) -> String {
        let s = String(atomic.drop { $0 == "0" }); guard !s.isEmpty else { return minFractionDigits > 0 ? "0." + String(repeating: "0", count: minFractionDigits) : "0" }
        let padded = s.count <= decimals ? String(repeating: "0", count: decimals - s.count + 1) + s : s
        let split = padded.index(padded.endIndex, offsetBy: -decimals)
        let whole = String(padded[..<split]); var frac = String(padded[split...].prefix(maxFractionDigits))
        while frac.count > minFractionDigits && frac.last == "0" { frac.removeLast() }
        return frac.isEmpty ? whole : "\(whole).\(frac)"
    }
    nonisolated private static func loadSourceKeyHex(_ kind: CloakFundedSourceWallet.SourceKind) throws -> String? {
        let raw: Data? = switch kind {
        case .taskmarket, .poidh, .darkbloom, .antseed: nil
        case .venice: try VeniceWalletKeychain.key()
        case .surplus: try SurplusWalletKeychain.key()
        case .openGradient: try OpenGradientWalletKeychain.key()
        }
        guard var data = raw else { return nil }
        defer { Places.zeroize(&data) }
        return "0x" + data.cloakHexString
    }
    private func executeTransfer() async {
        guard !busy else { return }
        guard guardsReady, let src = activeSource, let dest = privateDest, let torSock = supervisor.torSocket else { errorMessage = "Tor and Private Funds prerequisites must all be green before depositing."; return }
        errorMessage = nil; statusMessage = nil; busy = true; defer { busy = false }
        let useRelay = willUseRelayPermit, selAsset = asset, approvedAmount = amountText
        guard (try? await OwnerAuth.authenticateForSigning(reason: "Deposit \(approvedAmount) \(useRelay ? "USDC" : selAsset) from \(src.label) to Cloak Private Funds staging address over Tor", bypassGrace: true)) != nil else { errorMessage = "Touch ID / password authentication cancelled."; return }
        guard guardsReady, activeSource?.id == src.id, privateDest == dest, supervisor.torSocket == torSock, asset == selAsset, amountText == approvedAmount, willUseRelayPermit == useRelay else {
            errorMessage = "Transfer parameters or Tor posture changed during authentication. Review and retry."; return
        }
        let dir = Launch.layout.support.path, profile = settings.effectiveSecurityProfile.rawValue, offlineEnforced = settings.offlineSessionEnforced
        let keyHex: String?; do { keyHex = try Self.loadSourceKeyHex(src.kind) } catch { errorMessage = "Could not read \(src.label) key from Keychain."; return }
        if !useRelay {
            guard let atomic = parseAtomic(amountText, decimals: selAsset == "ETH" ? 18 : 6) else { errorMessage = "Enter a valid positive \(selAsset) amount."; return }
            do {
                let txHash: String
                if src.kind == .poidh {
                    guard selAsset == "ETH" else { errorMessage = "POIDH Work Wallet holds native ETH — select Base ETH to deposit into Private Funds."; return }
                    struct PoidhShieldReq: Encodable { let dataDir, to, amountWei, securityProfile, torSocksProxy: String; let offlineSessionEnforced: Bool }
                    struct PoidhShieldResp: Decodable { let txHash: String }
                    let r: PoidhShieldResp = try await Task.detached(priority: .userInitiated) {
                        try CloakFFI.invoke("poidh.shield_step1_transfer_tor", params: PoidhShieldReq(dataDir: dir, to: dest, amountWei: atomic, securityProfile: profile, torSocksProxy: torSock, offlineSessionEnforced: offlineEnforced))
                    }.value
                    txHash = r.txHash
                } else {
                    let r: TMBaseTorTransferReceipt = try await Task.detached(priority: .userInitiated) { struct P: Encodable { let dataDir: String; let chainId: UInt64; let to, asset, amountAtomic, securityProfile, torSocksUnixPath: String; let privateKeyHex: String? }; return try CloakFFI.invoke("taskmarket.base_transfer_tor", params: P(dataDir: dir, chainId: 8453, to: dest, asset: selAsset, amountAtomic: atomic, securityProfile: profile, torSocksUnixPath: torSock, privateKeyHex: keyHex)) }.value
                    txHash = r.txHash
                }
                let cleanAmt = ShieldedPoolAdvisor.snapToCleanBucket(amountDecimal: amountText, tokenSymbol: selAsset, snapshot: activePoolSnap)?.suggestedAmount ?? amountText
                step1TxRef = txHash; completedShield = .init(rail: .privacyPoolsV2, network: .base, symbol: selAsset, amount: cleanAmt)
                statusMessage = "Step 1 complete (public transfer of \(amountText) Base \(selAsset) over Tor — NOT private yet). Finish Step 2 below to shield into clean bucket \(cleanAmt) \(selAsset)."; await fundedStore.refresh()
            } catch { errorMessage = error.localizedDescription }
        } else {
            guard let micros = BridgeAsset.baseUSDC.parseStablecoinMicros(amountText) else { errorMessage = "Enter a valid positive USDC amount."; return }
            do {
                let r: TMRelayBasePermitReceipt = try await Task.detached(priority: .userInitiated) { struct P: Encodable { let dataDir, to, destinationAsset, securityProfile, torSocksUnixPath: String; let amountMicroUsd: UInt64; let privateKeyHex: String? }; return try CloakFFI.invoke("taskmarket.relay_base_permit_tor", params: P(dataDir: dir, to: dest, destinationAsset: "ETH", securityProfile: profile, torSocksUnixPath: torSock, amountMicroUsd: micros, privateKeyHex: keyHex)) }.value
                let snapped = ShieldedPoolAdvisor.snapToCleanBucket(amountDecimal: r.amountOutFormatted, tokenSymbol: "ETH", snapshot: activePoolSnap)
                let cleanEth = snapped?.suggestedAmount ?? r.amountOutFormatted
                step1TxRef = r.requestId; completedShield = .init(rail: rail, network: .ethereum, symbol: "ETH", amount: cleanEth)
                statusMessage = "Step 1 complete (gasless bridge of \(amountText) Base USDC → ~\(r.amountOutFormatted) Ethereum ETH over Tor — NOT private yet). Settlement takes ~5–30s on Ethereum; once ETH arrives, finish Step 2 below to shield into clean bucket \(cleanEth) ETH."; await fundedStore.refresh()
            } catch { errorMessage = error.localizedDescription }
        }
    }
    private func parseAtomic(_ raw: String, decimals: Int) -> String? {
        var s = raw.trimmingCharacters(in: .whitespacesAndNewlines).replacingOccurrences(of: "$", with: "")
        if let lastComma = s.lastIndex(of: ","), let lastDot = s.lastIndex(of: ".") {
            s = lastComma > lastDot ? s.replacingOccurrences(of: ".", with: "").replacingOccurrences(of: ",", with: ".") : s.replacingOccurrences(of: ",", with: "")
        } else if s.contains(",") {
            let parts = s.split(separator: ",", omittingEmptySubsequences: false)
            let isGrouping = parts.count >= 2 && (1...3).contains(parts[0].count) && parts[0] != "0" && parts.dropFirst().allSatisfy { $0.count == 3 }
            s = isGrouping ? s.replacingOccurrences(of: ",", with: "") : (parts.count == 2 ? s.replacingOccurrences(of: ",", with: ".") : s)
        }
        let parts = s.split(separator: ".", maxSplits: 1, omittingEmptySubsequences: false)
        guard let whole = parts.first, !whole.isEmpty || (parts.count == 2 && !parts[1].isEmpty), whole.allSatisfy(\.isNumber) else { return nil }
        let frac = parts.count == 2 ? String(parts[1]) : ""; guard frac.count <= decimals, frac.allSatisfy(\.isNumber) else { return nil }
        let stripped = String(((whole.isEmpty ? "0" : String(whole)) + frac.padding(toLength: decimals, withPad: "0", startingAt: 0)).drop { $0 == "0" }); return stripped.isEmpty ? nil : stripped
    }
    private func closeAndOpenPrivate(prefill: ShieldedWallet.PendingShieldDeposit?) {
        navigatingToPrivate = true
        if let prefill {
            PrivateDepositRailChoice.saved = prefill.rail
            shielded.network = prefill.network
            shielded.pendingShieldDeposit = prefill
        }
        close()
        let targetRail: PrivateFundsRail = (prefill?.rail == .railgun) ? .railgun : .privacyPools
        AppDelegate.current?.showShieldedWallet(rail: targetRail)
    }
    private func close() { if openedShieldedPane && !navigatingToPrivate { shielded.setPaneVisible(false); openedShieldedPane = false }; onClose?(); dismiss() }
}

struct FundedWorkCloudWalletsSection: View {
    @Bindable var store: CloakFundedWalletsStore = .shared; @Bindable var settings: AppSettings = .standard; @State private var depositSource: CloakFundedSourceWallet.SourceKind?
    private var offlineOrLocalOnly: Bool {
        settings.offlineSessionEnforced || settings.effectiveSecurityProfile != .privateCloud
    }
    private var pausedStatusText: String {
        if settings.offlineSessionEnforced {
            return "Work & Cloud wallet checks are paused in Offline Session mode."
        }
        if settings.effectiveSecurityProfile == .localOnly {
            return "Work & Cloud wallet checks are paused in Local only mode."
        }
        return "Work & Cloud wallet checks require Cloud allowed."
    }
    var body: some View {
        Section {
            if store.fundedSources.isEmpty {
                let torPaused = !offlineOrLocalOnly
                    && (!settings.tokenTor || Launch.supervisor.phase != .running || Launch.supervisor.torSocket == nil)
                HStack(spacing: 8) {
                    Text(offlineOrLocalOnly
                        ? pausedStatusText
                        : (torPaused
                            ? "Start Cloak Tor to check Work & Cloud balances."
                            : (store.isScanning
                                ? "Checking Work & Cloud wallets over Tor…"
                                : (store.allSources.isEmpty
                                    ? "No Work or Cloud Base wallets created yet."
                                    : "No non-zero Work or Cloud balances detected right now."))))
                        .font(.caption).foregroundStyle(.secondary)
                    Spacer()
                    if torPaused {
                        Button("Start Tor") {
                            settings.tokenTor = true
                            _ = Launch.supervisor.send(.start)
                        }
                        .controlSize(.small)
                        .fixedSize()
                    } else if !offlineOrLocalOnly && store.isScanning { ProgressView().controlSize(.small) }
                    else if !offlineOrLocalOnly { Button("Refresh") { Task { await store.refresh() } }.controlSize(.small) }
                }
            } else {
                ForEach(store.fundedSources) { w in
                    AdaptiveSplitRow(spacing: 10, minSpacer: 6) {
                        VStack(alignment: .leading, spacing: 2) {
                            HStack(spacing: 6) {
                                Text(verbatim: w.label).font(.callout.weight(.medium)).lineLimit(1).truncationMode(.tail).help(w.label)
                                Text(verbatim: "· \(w.category)").font(.caption).foregroundStyle(.secondary).fixedSize()
                            }
                            if let addr = w.address { Text(ShieldedWalletAddress.short(addr)).font(.caption2.monospaced()).foregroundStyle(.secondary) }
                        }
                    } trailing: {
                        HStack(spacing: 8) {
                            Text(w.balanceSummary).font(.callout.weight(.semibold)).monospacedDigit().fixedSize()
                            Button("Deposit…") { depositSource = w.kind }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                        }
                    }.padding(.vertical, 2)
                }
            }
        } header: { HStack { Text("Deposit from Work & Cloud Wallets"); Spacer(); if !offlineOrLocalOnly && !store.fundedSources.isEmpty && !store.isScanning { Button("Refresh") { Task { await store.refresh() } }.buttonStyle(.borderless).font(.caption) } } }
        footer: { Text("Funded Work (Taskmarket, POIDH, Darkbloom) and Cloud (Venice, Surplus, OpenGradient) wallets can be deposited into Privacy Pools v2 or RAILGUN over Tor (Step 1: public transfer to staging 0x → Step 2: shield into pool — required for privacy).") }
        .task { guard !offlineOrLocalOnly else { return }; if store.lastCheckedAt == nil { await store.refresh() } }
        .sheet(item: Binding(get: { depositSource.map { IdentKind(kind: $0) } }, set: { depositSource = $0?.kind })) { SendToPrivateWalletSheet(initialSourceKind: $0.kind) }
    }
    private struct IdentKind: Identifiable { let kind: CloakFundedSourceWallet.SourceKind; var id: String { kind.rawValue } }
}
