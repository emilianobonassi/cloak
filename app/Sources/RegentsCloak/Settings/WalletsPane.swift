import CloakChat
import CloakControl
import CloakSupervisor
import SwiftUI

struct WalletsPane: View {
    @Bindable var wallet: Wallet; let veniceMode: VeniceMode; let surplusMode: SurplusMode; let arcMode: ArcMode
    let payer: Payer; @Bindable var settings: AppSettings; let nearMode: NearMode; let supervisor: Supervisor; let download: ModelDownload
    let showFunds: () -> Void; let showGeneral: () -> Void; let showStatus: () -> Void
    let openCloudProvider: (SettingsView.CloudProviderTab) -> Void
    private enum ActiveSheet: Identifiable {
        case terms, recovery, crossRailBridge
        var id: String { switch self { case .terms: "terms"; case .recovery: "recovery"; case .crossRailBridge: "cross-rail-bridge" } }
    }
    @State private var activeSheet: ActiveSheet?; @State private var confirmExternalURL: URL?; @State private var showInspectBridgeAndBackup = false
    @State private var refreshingAll = false; @State private var lastRefreshedAt: Date?
    @State private var compatKeys: [SettingsView.CloudProviderTab: Bool] = [:]
    @State private var selectedTypes: Set<SettingsView.CloudPrivacyTag> = []
    @State private var onlyReady = false
    @State private var providerQuery = ""
    var previewHoveredProvider: SettingsView.CloudProviderTab? = nil; var previewSelectedTypes: Set<SettingsView.CloudPrivacyTag>? = nil; var previewBypassTerms = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion; @Environment(\.colorScheme) private var colorScheme
    private enum OverviewStatus { case amount(String), state(String, Tone) }

    private var boundlessStatus: OverviewStatus {
        if let d = wallet.look?.deposit, d.gone != true, d.left.units > 0 { return .amount("\(d.left.text) active") }
        if wallet.rootKeyRetired { return .state("Key retired", .attention) }
        if let b = wallet.look?.balance { return .amount("\(b.text) Tempo") }
        return wallet.readStop != nil ? .state("Check failed", .attention) : Self.walletState(wallet.presence)
    }
    private var nearStatus: OverviewStatus {
        switch nearMode.hasKey {
        case true: switch nearMode.keyVerification { case .verified: .state("Verified", .ready); case .rejected: .state("Key rejected", .blocked); case .unchecked: .state("Key saved", .off) }
        case false: .state("Key missing", .attention); case nil: .state("Checking", .working)
        }
    }
    private var surplusStatus: OverviewStatus {
        if settings.surplusPays == .key {
            if let usd = surplusMode.keyAccount?.usd { return .amount("API key · \(usd.formatted(.currency(code: "USD")))") }
            return surplusMode.hasKey == true ? .state("Key saved", .ready) : .state("Key missing", .attention)
        }
        return surplusMode.funds.map { .amount("\($0.usdcText) Base") } ?? Self.walletState(surplusMode.presence)
    }
    private var veniceStatus: OverviewStatus {
        if settings.venicePays == .key {
            switch veniceMode.accountReadiness() {
            case .ready(let a):
                if let d = a.diem, d > 0 {
                    if let u = a.usd, u > 0 { return .amount("\(VeniceAccountCreditSection.formatDIEM(d)) DIEM · \(u.formatted(.currency(code: "USD")))") }
                    return .amount("\(VeniceAccountCreditSection.formatDIEM(d)) DIEM")
                }
                if let u = a.usd, u > 0 { return .amount("\(u.formatted(.currency(code: "USD"))) credit") }
                if let b = a.bundledCredits, b > 0 { return .amount("\(b.formatted(.currency(code: "USD"))) bundled") }
                return .state("Ready", .ready)
            case .zeroCredit: return .state("No credit", .attention); case .expired: return .state("Key expired", .blocked)
            case .accessDenied: return .state("Access denied", .blocked); case .checkFailed: return .state("Check failed", .attention)
            case .uncheckedSaved: return .state("Key saved", .off); case .noKey: return .state("Key missing", .attention); case .keychainUnreadable: return .state("Unavailable", .attention)
            }
        }
        if let usd = veniceMode.credit?.usd, usd > 0 { return .amount("\(usd.formatted(.currency(code: "USD"))) credit") }
        return veniceMode.funds.map { .amount("\($0.usdcText) Base") } ?? Self.walletState(veniceMode.presence)
    }
    private var zkAPIStatus: OverviewStatus {
        if payer.state == .taken { return .state("Deposit closed", .attention) }
        if payer.band(at: .now) == .due { return .state("Deposit expired", .blocked) }
        if let b = payer.withdrawal?.privateBalance, b > 0 { return .amount("\(Ether.text(gwei: b)) deposit") }
        if let f = payer.funding, let eth = Ether.text(wei: f.ethBalance) { return .amount("\(eth) wallet") }
        if payer.readStop != nil { return .state("Check failed", .attention) }
        return supervisor.phase == .running ? .state("No deposit", .off) : .state("Stopped", .off)
    }
    private var orbioStatus: OverviewStatus {
        let st = AppDelegate.current?.madeOrbioMode?.status?.connection
        switch st?.state {
        case "connected": return st?.keyInfo?.balanceUsd.map { .amount("\($0.formatted(.currency(code: "USD"))) Orbio") } ?? .state("Connected", .ready)
        case "refreshUncertain": return .state("Reconnect", .attention); case "suspendedByProfile": return .state("Paused", .off)
        default: return .state("Not connected", .off)
        }
    }
    private static let compatKeychains: [(SettingsView.CloudProviderTab, ProviderKeychain)] = [(.pearl, .pearl), (.chutes, .chutes), (.primeInference, .prime), (.openRouter, .openrouter), (.engy, .engy), (.deepInfra, .deepinfra), (.akashMl, .akashml), (.malibu, .malibu), (.phala, .phala)]
    private func compatStatus(_ tab: SettingsView.CloudProviderTab) -> OverviewStatus { switch compatKeys[tab] { case true: .state("Key saved", .ready); case false: .state("Not set", .off); case nil: .state("Checking", .working) } }
    private func refreshCompatKeys() async { var next: [SettingsView.CloudProviderTab: Bool] = [:]; for (tab, kc) in Self.compatKeychains { next[tab] = (try? await kc.has()) ?? false }; compatKeys = next }
    private static func walletState(_ p: WalletPresence) -> OverviewStatus { switch p { case .held: .state("Ready", .ready); case .absent: .state("Not created", .off); case .creating: .state("Creating", .working); case .looking: .state("Checking", .working); case .unreadable: .state("Unavailable", .attention) } }

    var body: some View {
        let running = supervisor.phase == .running, tokenReady = !settings.tokenTor || running
        Group {
            if !settings.effectiveSecurityProfile.allowsAnyCloud {
                LocalOnlyDisabledPane(
                    title: "Wallets",
                    message: settings.offlineSessionEnforced
                        ? "Strict Offline Session is active — wallets and cloud keys are paused until you end the offline session."
                        : "\(settings.securityProfile.title) turns off wallets and cloud keys. Choose \(SecurityProfile.anonCloud.title) or \(SecurityProfile.privateCloud.title) to use them.",
                    profile: settings.effectiveSecurityProfile, showGeneral: showGeneral, arrivalTarget: .cloudAndFundsOverview)
            } else {
                let termsAccepted = settings.walletTermsAccepted || previewBypassTerms || breakUIBypassTerms
                let unified = breakUIUnified ?? UnifiedBalanceBuilder.snapshot(settings: settings, wallet: wallet, veniceMode: veniceMode, surplusMode: surplusMode, arcMode: arcMode, payer: payer, nearMode: nearMode)
                let activeFilter = previewSelectedTypes ?? selectedTypes
                let taxonomy = SettingsView.CloudPrivacyTaxonomy.evaluate(settings: settings, torRunning: running)
                let allowedProviders = SettingsView.CloudProviderTab.allProviders.filter { $0.isAllowed(in: settings.effectiveSecurityProfile) }
                let readiness = buildReadinessOverview(allowed: allowedProviders)
                let q = providerQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                let visibleProviders = allowedProviders
                    .filter { provider in
                        if onlyReady && !isProviderReady(provider) { return false }
                        if !activeFilter.isEmpty && !taxonomy.matches(provider: provider, selected: activeFilter) { return false }
                        guard !q.isEmpty else { return true }
                        return provider.title.lowercased().contains(q) || providerRail(for: provider).lowercased().contains(q)
                    }
                    .sorted { settings.isSphereAppPinned("cloud.\($0.rawValue)") && !settings.isSphereAppPinned("cloud.\($1.rawValue)") }
                ScrollView {
                    VStack(alignment: .leading, spacing: 14) {
                        if termsAccepted {
                            UnifiedBalanceCard(
                                summary: unified,
                                readiness: readiness,
                                primaryActionTitle: (running || tokenReady) ? "Refresh" : nil,
                                primaryActionBusy: refreshingAll,
                                secondaryActionTitle: settings.effectiveSecurityProfile == .privateCloud ? "Bridge…" : nil,
                                secondaryAction: settings.effectiveSecurityProfile == .privateCloud ? { activeSheet = .crossRailBridge } : nil,
                                lastRefreshedAt: lastRefreshedAt,
                                arrivalTarget: .cloudAndFundsOverview,
                                primaryAction: (running || tokenReady) ? { Task { await refreshAll() } } : nil,
                                onSelectProvider: openCloudProvider,
                                embeddedInForm: false
                            )
                        } else {
                            HStack(spacing: 10) {
                                Image(systemName: "doc.text").foregroundStyle(.secondary).accessibilityHidden(true)
                                Text("API-key and OAuth providers work right away (\(readiness.readyCount) of \(readiness.totalCount) ready). Accept Beta Wallet Terms to create or spend from self-custodial wallets.").font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                                Spacer(minLength: 8)
                                Button("Review Terms…") { activeSheet = .terms }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                            }.cloudOverviewSurface()
                        }
                        if let breakVenice = breakUIVeniceMode {
                            VeniceAccountCreditSection(venice: breakVenice, running: tokenReady, compact: true, onManage: { openCloudProvider(.venice) }, embeddedInForm: false)
                        } else if settings.effectiveSecurityProfile.allowsTokenInference && settings.venicePays == .key && veniceMode.hasKey == true {
                            VeniceAccountCreditSection(venice: veniceMode, running: tokenReady, compact: true, onManage: { openCloudProvider(.venice) }, embeddedInForm: false)
                        }
                        if !running { StartRow(supervisor: supervisor, download: download, showDetails: showStatus).cloudOverviewSurface() }
                        providersGallerySection(allowed: allowedProviders, visible: visibleProviders, readyCount: readiness.readyCount, activeFilter: activeFilter, taxonomy: taxonomy, torRunning: running)
                        if settings.effectiveSecurityProfile == .privateCloud { secretsBrokerCard }
                        if termsAccepted { inspectBridgeAndBackupCard }
                        if settings.effectiveSecurityProfile == .anonCloud {
                            HStack(spacing: 8) {
                                Image(systemName: "theatermasks").foregroundStyle(.secondary).accessibilityHidden(true)
                                Text("Other cloud providers are hidden under \(SecurityProfile.anonCloud.title).").font(.caption).foregroundStyle(.secondary)
                                Spacer(); Button("Change…", action: showGeneral).controlSize(.small)
                            }.cloudOverviewSurface()
                        }
                    }.frame(maxWidth: 960).padding(.horizontal, 24).padding(.vertical, 16).frame(maxWidth: .infinity)
                }
                .onChange(of: "\(selectedTypes.map(\.rawValue).sorted().joined(separator: ","))|\(q)") { _, _ in
                    AccessibilityNotification.Announcement("\(visibleProviders.count) of \(allowedProviders.count) cloud providers shown").post()
                }
            }
        }
        .sheet(item: $activeSheet) { sheet in
            switch sheet {
            case .terms: WalletTermsGateView(settings: settings, readOnly: settings.walletTermsAccepted) { activeSheet = nil }.frame(minWidth: 320, idealWidth: 640, maxWidth: 680, minHeight: 420, idealHeight: 580)
            case .recovery: WalletRecoverySheet(wallet: wallet, veniceMode: veniceMode, surplusMode: surplusMode, arcMode: arcMode)
            case .crossRailBridge: CrossRailBridgeSheet(supervisor: supervisor, settings: settings, wallet: wallet, veniceMode: veniceMode, arcMode: arcMode, payer: payer, openZkAPITab: { activeSheet = nil; openCloudProvider(.zkapi) }, onClose: { activeSheet = nil })
            }
        }
        .cloakExternalBrowserSheet($confirmExternalURL)
        .onChange(of: settings.walletTermsAccepted) { _, accepted in if accepted, case .terms = activeSheet { activeSheet = nil } }
        .task(id: "\(settings.walletTermsAccepted)-\(settings.effectiveSecurityProfile.rawValue)-\(running)-\(tokenReady)") { await refreshOnActive(running: running, tokenReady: tokenReady) }
        .onReturn { Task { await refreshOnActive(running: running, tokenReady: tokenReady) } }
    }

    private func refreshOnActive(running: Bool, tokenReady: Bool) async {
        guard settings.effectiveSecurityProfile.allowsAnyCloud else { return }
        await refreshCompatKeys()
        AppDelegate.current?.madeOrbioMode?.refreshStatus()
        AppDelegate.current?.madeOpenGradientMode?.refreshStatus()
        guard settings.walletTermsAccepted else { return }
        if settings.effectiveSecurityProfile.allowsTokenInference { await wallet.ensureLoaded() }
        if running || tokenReady { await refreshAll() }
    }

    private static let galleryColumns = [GridItem(.adaptive(minimum: 190, maximum: 260), spacing: 10, alignment: .top)]

    @ViewBuilder
    private func providersGallerySection(allowed: [SettingsView.CloudProviderTab], visible: [SettingsView.CloudProviderTab], readyCount: Int, activeFilter: Set<SettingsView.CloudPrivacyTag>, taxonomy: SettingsView.CloudPrivacyTaxonomy.Snapshot, torRunning: Bool) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            AdaptiveSplitRow(trailingWrap: .trailing) {
                HStack(spacing: 8) {
                    Text("Cloud Providers").font(.subheadline.weight(.semibold))
                    Text(activeFilter.isEmpty && providerQuery.isEmpty && !onlyReady ? "\(allowed.count)" : "\(visible.count) of \(allowed.count)")
                        .font(.caption2.weight(.semibold).monospacedDigit()).foregroundStyle(.secondary)
                        .padding(.horizontal, 6).padding(.vertical, 1.5).background(Color.primary.opacity(0.07), in: Capsule())
                    if readyCount > 0 && readyCount < allowed.count {
                        Button {
                            withAnimation(reduceMotion ? nil : Motion.quick) { onlyReady.toggle() }
                        } label: {
                            Text("Ready (\(readyCount))")
                                .font(.caption.weight(onlyReady ? .semibold : .medium))
                                .foregroundStyle(onlyReady ? Color.accentColor : .secondary)
                                .padding(.horizontal, 8).padding(.vertical, 3)
                                .background(onlyReady ? Color.accentColor.opacity(0.14) : Color.primary.opacity(0.045), in: Capsule())
                                .overlay(Capsule().strokeBorder(onlyReady ? Color.accentColor.opacity(0.45) : Color.primary.opacity(0.09), lineWidth: 0.75))
                        }
                        .buttonStyle(.plain)
                        .tip("Show only configured or funded providers")
                    }
                    if !activeFilter.isEmpty || !providerQuery.isEmpty || onlyReady {
                        Button("Clear filters") { withAnimation(reduceMotion ? nil : Motion.quick) { selectedTypes.removeAll(); providerQuery = ""; onlyReady = false } }.buttonStyle(.borderless).font(.caption)
                    }
                }
            } trailing: {
                SphereGallerySearchBar(placeholder: "Filter providers", text: $providerQuery)
            }
            TMFlowLayout(spacing: 6) {
                Text("Filter by type").font(.caption.weight(.medium)).foregroundStyle(.secondary).padding(.trailing, 4).padding(.vertical, 4)
                ForEach(SettingsView.CloudPrivacyTag.allCases) { kind in
                    let isOn = activeFilter.contains(kind), tint = kind.color(for: colorScheme)
                    Button {
                        withAnimation(reduceMotion ? nil : Motion.quick) { if selectedTypes.contains(kind) { selectedTypes.remove(kind) } else { selectedTypes.insert(kind) } }
                    } label: {
                        HStack(spacing: 5) {
                            Image(systemName: isOn ? "checkmark.square.fill" : "square").font(.caption).foregroundStyle(isOn ? tint : .secondary)
                            Capsule().fill(tint).frame(width: 11, height: 5).accessibilityHidden(true)
                            Text(kind.title).font(.caption.weight(isOn ? .semibold : .medium)).foregroundStyle(isOn ? .primary : .secondary)
                        }
                        .padding(.horizontal, 8).padding(.vertical, 4)
                        .background(isOn ? tint.opacity(0.16) : Color.primary.opacity(0.045), in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 7, style: .continuous).strokeBorder(isOn ? tint.opacity(0.5) : Color.primary.opacity(0.09), lineWidth: 0.75))
                    }.buttonStyle(.plain).tip(kind.summary).accessibilityLabel("Filter by \(kind.title)").accessibilityAddTraits(isOn ? .isSelected : [])
                }
            }
            if activeFilter.contains(.anonNet) && !torRunning && settings.effectiveSecurityProfile != .localOnly {
                InlineStartTorBanner(message: "Tor is stopped — start Tor to include Tor-routed providers under Anon Net.", supervisor: supervisor, settings: settings).cloudOverviewSurface()
            }
            let canUnlockZDR = activeFilter.contains(.zdr) && settings.effectiveSecurityProfile == .privateCloud && (!settings.openrouterRequireZDR || !settings.engyRequireZDR || !settings.surplusRequireZDR)
            if canUnlockZDR {
                HStack(spacing: 8) {
                    Label("ZDR enforcement is off for some providers (OpenRouter, Engy, or Surplus).", systemImage: "slider.horizontal.3").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 8)
                    Button("Enable ZDR") { settings.openrouterRequireZDR = true; settings.engyRequireZDR = true; settings.surplusRequireZDR = true }.controlSize(.small).buttonStyle(.cloakProminent).fixedSize()
                }.cloudOverviewSurface()
            }
            if visible.isEmpty {
                HStack(spacing: 8) {
                    Text(settings.effectiveSecurityProfile != .privateCloud
                         ? "No provider matches these filters under \(settings.effectiveSecurityProfile.title). Switch to All modes or clear filters."
                         : "No provider matches the selected filters.")
                        .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 8)
                    if settings.effectiveSecurityProfile != .privateCloud && !settings.offlineSessionEnforced {
                        Button("Switch to All modes") { settings.securityProfile = .privateCloud }.controlSize(.small).buttonStyle(.cloakProminent).fixedSize()
                    }
                    Button("Show All") { withAnimation(reduceMotion ? nil : Motion.quick) { selectedTypes.removeAll(); providerQuery = ""; onlyReady = false } }.controlSize(.small).fixedSize()
                }.cloudOverviewSurface()
            } else {
                LazyVGrid(columns: Self.galleryColumns, spacing: 10) { ForEach(visible) { providerCard(for: $0, activeFilter: activeFilter, taxonomy: taxonomy) } }
                    .animation(reduceMotion ? nil : Motion.quick, value: visible.map(\.rawValue))
            }
        }
    }

    private var secretsBrokerCard: some View {
        let sb = SecretsBrokerService.ifInitialized
        let tunnelActive = sb?.tunnelState.isActive ?? false
        let remoteHost = sb?.remoteHost.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let brokerRunning = sb?.isRunning ?? false
        let actions = HStack(spacing: 8) {
            if let sb, tunnelActive { Button("Stop Tunnel") { sb.stopTunnel() }.controlSize(.small).fixedSize() }
            else if let sb, !remoteHost.isEmpty { Button("Start Tunnel") { sb.startTunnel() }.controlSize(.small).fixedSize() }
            Button("Manage…") { AppDelegate.current?.showLocalWorkspace(page: .secretsBroker, returnTo: CloakReturnLink(sphere: .cloudAndCredits, label: "Cloud AI")) }.controlSize(.small).fixedSize()
        }
        let header = HStack(alignment: .top, spacing: 10) {
            Image(systemName: "key.viewfinder").font(.callout.weight(.medium)).foregroundStyle(.tint)
                .frame(width: 28, height: 28).background(Color.primary.opacity(0.055), in: RoundedRectangle(cornerRadius: 7, style: .continuous))
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text("Secrets & SSH Broker").fontWeight(.medium)
                    StatusPill(tunnelActive ? (sb?.tunnelState.badgeTitle ?? "SSH running") : (brokerRunning ? "Local Ready" : "Stopped"), tunnelActive ? (sb?.tunnelState.badgeTone ?? .working) : (brokerRunning ? .ready : .off)).fixedSize()
                }
                Text("Touch ID approval for 1Password secrets & hostbound SSH keys on remote Linux cloud VMs or local agents (credited to nearai/op-broker, MIT).")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
        }
        return VStack(alignment: .leading, spacing: 8) {
            Text("Remote Cloud Host Credentials").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
            AdaptiveSplitRow(spacing: 10, verticalSpacing: 8, minSpacer: 8, trailingWrap: .trailing) { header } trailing: { actions }
        }.cloudOverviewSurface()
    }

    private var inspectBridgeAndBackupCard: some View {
        DisclosureGroup(isExpanded: Binding(get: { showInspectBridgeAndBackup }, set: { next in withAnimation(reduceMotion ? nil : Motion.settle) { showInspectBridgeAndBackup = next } })) {
            VStack(alignment: .leading, spacing: 10) {
                BetaWalletNotice(includeZkAPILimit: true)
                Text("All Cloak wallets stay on this Mac only (never synced to iCloud).").font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                TMFlowLayout(spacing: 8) {
                    if settings.effectiveSecurityProfile == .privateCloud {
                        Button { activeSheet = .crossRailBridge } label: { Label("Bridge…", systemImage: "arrow.left.arrow.right") }
                            .buttonStyle(.cloakProminent).controlSize(.small)
                            .tip("Move funds between Arc USDC, Venice Base USDC (gasless outbound), Boundless Tempo USDC.e and Anon Inference ETH in 1–5 seconds through Relay.link.")
                    }
                    Button {
                        let isAnon = settings.effectiveSecurityProfile == .anonCloud
                        ShieldedWallet.shared.pendingPrivateFund = .init(network: isAnon ? .ethereum : .base, target: isAnon ? "zkapi" : "venice")
                        AppDelegate.current?.showShieldedWallet(rail: .evm)
                    } label: { Label("Fund Privately…", systemImage: "lock.shield") }
                        .controlSize(.small).tip("Top up Venice, Surplus, OpenGradient, or zkAPI from Privacy Pools Wallet via a fresh zero-ETH ephemeral address over Tor.")
                    Button { activeSheet = .recovery } label: { Label("Encrypted Backup…", systemImage: "lock.shield") }
                        .controlSize(.small).tip("Export or restore a password-encrypted .cloakvault backup of your self-custodial EVM wallets.")
                    Button("Terms & Privacy") { activeSheet = .terms }.controlSize(.small)
                }
                if settings.effectiveSecurityProfile == .privateCloud {
                    Divider()
                    HStack(alignment: .top, spacing: 10) {
                        Image(systemName: "arrow.triangle.2.circlepath.circle").font(.title3).foregroundStyle(.tint).frame(width: 24).padding(.top, 1).accessibilityHidden(true)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Arc").font(.headline)
                            Text("A USDC wallet on Arc, with a quick bridge to Base. Arc is a public ledger.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        }
                    }.padding(.vertical, 2)
                    ArcFundsSections(arc: arcMode, veniceAddress: veniceMode.presence.address, settings: settings)
                }
            }.padding(.top, 10)
        } label: {
            HStack(spacing: 6) {
                Image(systemName: "arrow.left.arrow.right.circle").foregroundStyle(.secondary)
                Text("Inspect, Bridge & Backup").fontWeight(.medium); Spacer()
                Text("Arc · Cross-Rail · .cloakvault").font(.caption).foregroundStyle(.secondary)
            }
        }.cloudOverviewSurface()
    }

    private func providerRail(for provider: SettingsView.CloudProviderTab) -> String {
        switch provider {
        case .wallets: ""; case .zkapi: "Unlinkable ZK ETH proofs over Tor"; case .near: "Hardware-verified TEE · API key"; case .phala: "Verified TEE · API key"
        case .boundless: "Pay per message · Tempo USDC.e"
        case .venice: settings.venicePays == .key ? "DIEM / credits · Private ZDR" : "Base USDC · Private ZDR"
        case .surplus: settings.surplusPays == .key ? "500+ models · Surplus API key" : "500+ models · Base USDC x402"
        case .chutes: settings.chutesE2EEEnabled ? "Attested E2EE required (501)" : "Standard HTTPS · API key"; case .orbio: "Attested Incognito & Gateway"
        case .openGradient: "OHTTP Relay & Base $OPG x402"; case .primeInference: "Prime Hosted & Gateway · API key"
        case .openRouter: settings.openrouterRequireZDR ? "ZDR pinned · API key" : "Multi-host router · API key"
        case .engy: settings.engyRequireZDR ? "Certified ZDR · API key" : "Worker pool · API key"
        case .deepInfra: "Direct OpenAI-compatible host"; case .akashMl: "Direct AkashML host · API key"; case .malibu: "Apple Silicon pool · 1M free tokens/day"
        case .pearl: "Prepaid USD · Dynamic /models · Global/EU"
        }
    }

    private func isProviderReady(_ provider: SettingsView.CloudProviderTab) -> Bool {
        switch provider {
        case .wallets: false
        case .zkapi: (payer.withdrawal?.privateBalance ?? 0) > 0 && payer.state != .taken && payer.band(at: .now) != .due
        case .boundless: ((wallet.look?.deposit).flatMap { $0.gone == true ? nil : $0.left.units } ?? 0) > 0 || (wallet.look?.balance.units ?? 0) > 0
        case .near: nearMode.hasKey == true && nearMode.keyVerification != .rejected
        case .venice:
            if settings.venicePays == .key {
                switch veniceMode.accountReadiness() { case .ready, .uncheckedSaved: true; default: false }
            } else { (veniceMode.credit?.usd ?? 0) > 0 || (veniceMode.funds?.units ?? 0) > 0 }
        case .surplus:
            settings.surplusPays == .key
                ? (surplusMode.hasKey == true && surplusMode.keyAccountStop == nil && surplusMode.keyAccount?.canSpend != false)
                : ((surplusMode.funds?.units ?? 0) > 0)
        case .orbio: AppDelegate.current?.madeOrbioMode?.isConnected == true
        case .openGradient:
            AppDelegate.current?.madeOpenGradientMode.map { og in
                og.isPrivateConfigured || (og.opgWallet.map { !$0.opgBalanceWei.isEmpty && $0.opgBalanceWei != "0" } ?? false)
            } ?? false
        case .chutes: !settings.chutesE2EEEnabled && compatKeys[.chutes] == true
        case .phala, .pearl, .primeInference, .openRouter, .engy, .deepInfra, .akashMl, .malibu: compatKeys[provider] == true
        }
    }

    private func buildReadinessOverview(allowed: [SettingsView.CloudProviderTab]) -> CloudReadinessOverview {
        var ready = 0, fundedWallets = 0, keyOrAccount = 0
        var credits: [CloudReadinessOverview.CreditChip] = []
        for p in allowed {
            guard isProviderReady(p) else { continue }
            ready += 1
            let isWalletBacked: Bool = switch p {
            case .zkapi, .boundless: true
            case .venice: settings.venicePays == .wallet
            case .surplus: settings.surplusPays == .wallet
            default: false
            }
            if isWalletBacked { fundedWallets += 1 } else { keyOrAccount += 1 }
        }
        if allowed.contains(.venice), settings.venicePays == .key, case .ready(let a) = veniceMode.accountReadiness() {
            if let d = a.diem, d > 0 { credits.append(.init(id: .venice, title: "Venice", value: "\(VeniceAccountCreditSection.formatDIEM(d)) DIEM")) }
            else if let u = a.usd, u > 0 { credits.append(.init(id: .venice, title: "Venice", value: u.formatted(.currency(code: "USD")))) }
        }
        if allowed.contains(.surplus), settings.surplusPays == .key, let usd = surplusMode.keyAccount?.usd, usd > 0 {
            credits.append(.init(id: .surplus, title: "Surplus", value: usd.formatted(.currency(code: "USD"))))
        }
        if allowed.contains(.orbio), let bal = AppDelegate.current?.madeOrbioMode?.status?.connection.keyInfo?.balanceUsd, bal.isFinite, bal > 0 {
            credits.append(.init(id: .orbio, title: "Orbio", value: bal.formatted(.currency(code: "USD"))))
        }
        if allowed.contains(.openGradient), let og = AppDelegate.current?.madeOpenGradientMode?.opgWallet,
           !og.opgBalanceWei.isEmpty, og.opgBalanceWei != "0", !og.opgBalanceDisplay.isEmpty {
            credits.append(.init(id: .openGradient, title: "OpenGradient", value: og.opgBalanceDisplay))
        }
        return CloudReadinessOverview(readyCount: ready, totalCount: allowed.count, fundedWalletCount: fundedWallets, apiKeyOrAccountCount: keyOrAccount, accountCredits: credits)
    }

    private func providerStatus(for provider: SettingsView.CloudProviderTab) -> OverviewStatus {
        switch provider {
        case .wallets: return .state("", .off)
        case .zkapi: return zkAPIStatus
        case .near: return nearStatus
        case .boundless: return boundlessStatus
        case .venice: return veniceStatus
        case .surplus: return surplusStatus
        case .orbio: return orbioStatus
        case .openGradient:
            let og = AppDelegate.current?.madeOpenGradientMode
            if og?.status?.paymentUncertainPending == true { return .state("Payment pending", .attention) }
            return (og?.isPrivateConfigured == true || og?.walletAddress != nil) ? .state("Configured", .ready) : .state("Not set up", .off)
        case .chutes: return settings.chutesE2EEEnabled ? .state("E2EE blocked (501)", .attention) : compatStatus(.chutes)
        case .phala:
            if AppDelegate.current?.phalaMode.proof != nil { return .state("Verified", .ready) }
            if AppDelegate.current?.phalaMode.checkStop != nil { return .state("Check failed", .attention) }
            return compatStatus(.phala)
        case .pearl, .primeInference, .openRouter, .engy, .deepInfra, .akashMl, .malibu: return compatStatus(provider)
        }
    }

    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    private var breakUIBypassTerms: Bool { BreakUIStore.shared.isActive }
    private var breakUIUnified: UnifiedBalanceSummary? { BreakUIStore.shared.cloudUnifiedSummary }
    private var breakUIVeniceMode: VeniceMode? { BreakUIStore.shared.cloudVeniceMode(supervisor: supervisor, settings: settings) }
    #else
    private var breakUIBypassTerms: Bool { false }; private var breakUIUnified: UnifiedBalanceSummary? { nil }; private var breakUIVeniceMode: VeniceMode? { nil }
    #endif

    private func providerCard(for provider: SettingsView.CloudProviderTab, activeFilter: Set<SettingsView.CloudPrivacyTag>, taxonomy: SettingsView.CloudPrivacyTaxonomy.Snapshot) -> some View {
        let status = providerStatus(for: provider); var rail = providerRail(for: provider)
        var amount: String? = { if case .amount(let a) = status { return a }; return nil }()
        var pill: (String, Tone)? = { if case .state(let w, let t) = status { return (w, t) }; return nil }()
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let ov = BreakUIStore.shared.cloudCardOverride(for: provider) { rail = ov.rail; amount = ov.amount; pill = ov.pill }
        #endif
        let mode = taxonomy.displayMode(for: provider, selected: activeFilter)
        let multiMode = taxonomy.modes(for: provider).filter(\.runnable).count > 1
        let pinKey = "cloud.\(provider.rawValue)"
        return CloudProviderGalleryCard(
            provider: provider, rail: rail, displayMode: mode, showModeLabel: multiMode && !activeFilter.isEmpty,
            statusAmount: amount, statusPill: pill, activeFilter: activeFilter,
            previewHovered: previewHoveredProvider == provider,
            isPinned: settings.isSphereAppPinned(pinKey),
            onTogglePin: { settings.toggleSphereAppPin(pinKey) },
            onConfigure: { openCloudProvider(provider) },
            onOpenWebsite: { if let url = provider.websiteURL { confirmExternalURL = url } })
    }

    private func refreshAll() async {
        let profile = settings.effectiveSecurityProfile
        guard profile.allowsAnyCloud, settings.walletTermsAccepted, !refreshingAll else { return }
        refreshingAll = true; defer { refreshingAll = false }
        if supervisor.phase == .running && profile.allowsZkAPI { payer.follow() }
        if profile.allowsTokenInference, !settings.tokenTor || supervisor.phase == .running {
            await withTaskGroup(of: Void.self) { group in
                group.addTask { await veniceMode.refresh() }; group.addTask { await surplusMode.refresh() }; group.addTask { await wallet.refresh() }
                if profile == .privateCloud { group.addTask { await arcMode.refresh() } }
            }
        } else if profile == .privateCloud { await arcMode.refresh() }
        lastRefreshedAt = .now; await refreshCompatKeys()
    }
}

private struct CloudProviderGalleryCard: View {
    let provider: SettingsView.CloudProviderTab; let rail: String; let displayMode: SettingsView.CloudPrivacyTaxonomy.Mode?; let showModeLabel: Bool
    let statusAmount: String?; let statusPill: (String, Tone)?
    let activeFilter: Set<SettingsView.CloudPrivacyTag>; let previewHovered: Bool
    let isPinned: Bool; let onTogglePin: () -> Void
    let onConfigure: () -> Void; let onOpenWebsite: () -> Void
    @State private var isHovered = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion; @Environment(\.colorScheme) private var colorScheme; @FocusState private var isFocused: Bool

    var body: some View {
        let active = previewHovered || isHovered || isFocused, tags = displayMode?.enforcedTags ?? [.standard]
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .top, spacing: 6) {
                CloudProviderLogo(provider: provider, size: 19).frame(width: 32, height: 32).background(Color.primary.opacity(0.065), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                Spacer(minLength: 4)
                HStack(spacing: 3) {
                    ForEach(tags) { kind in
                        let dim = !activeFilter.isEmpty && !activeFilter.contains(kind)
                        let modeNote = displayMode.map { " (\($0.label))" } ?? ""
                        Capsule().fill(kind.color(for: colorScheme).opacity(dim ? 0.25 : 0.95)).frame(width: 12, height: 5).tip("\(kind.title)\(modeNote): \(kind.summary)").accessibilityLabel("\(kind.title)\(modeNote)")
                    }
                }.padding(.top, 3)
            }
            VStack(alignment: .leading, spacing: 3) {
                Text(verbatim: provider.title).font(.callout.weight(.semibold)).foregroundStyle(.primary).lineLimit(1).truncationMode(.tail)
                ZStack(alignment: .topLeading) {
                    Text(verbatim: showModeLabel && displayMode != nil ? "Via \(displayMode!.label)" : rail).font(.caption).foregroundStyle(.secondary).lineLimit(2).fixedSize(horizontal: false, vertical: true).opacity(active ? 0 : 1)
                    if active { Button("Configure…", action: onConfigure).buttonStyle(.cloakProminent).controlSize(.small).transition(.opacity).accessibilityIdentifier("cloak.cloud.configure.\(provider.rawValue)") }
                }.frame(minHeight: 30, alignment: .topLeading)
            }
            Spacer(minLength: 2)
            HStack(alignment: .bottom, spacing: 5) {
                Spacer(minLength: 0)
                if let statusAmount { Text(verbatim: statusAmount).font(.caption.weight(.medium)).monospacedDigit().foregroundStyle(.secondary).multilineTextAlignment(.trailing).fixedSize(horizontal: false, vertical: true) }
                else if let statusPill { StatusPill(statusPill.0, statusPill.1).fixedSize(horizontal: true, vertical: false) }
                PinToggleButton(pinned: isPinned, title: provider.title, action: onTogglePin)
                if provider.websiteURL != nil {
                    Button(action: onOpenWebsite) {
                        Image(systemName: "arrow.up.right").flipsForRightToLeftLayoutDirection(true).font(.caption2.weight(.semibold)).foregroundStyle(active ? Color.primary : Color.secondary)
                            .frame(width: 22, height: 22).background(Color.primary.opacity(active ? 0.11 : 0.055), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                    }.buttonStyle(.plain).tip("Open \(provider.websiteURL?.host() ?? provider.title) in default browser…").accessibilityLabel("Open \(provider.title) website").accessibilityIdentifier("cloak.cloud.openSite.\(provider.rawValue)")
                }
            }
        }
        .padding(12).frame(maxWidth: .infinity, minHeight: 146, alignment: .topLeading)
        .background(Color.primary.opacity(active ? 0.075 : 0.045), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(active ? Color.accentColor.opacity(0.45) : Color.primary.opacity(0.085), lineWidth: active ? 1 : 0.75))
        .contentShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .focusable().focused($isFocused).onKeyPress(.return) { onConfigure(); return .handled }.onKeyPress(.space) { onConfigure(); return .handled }.onTapGesture { onConfigure() }.onHover { isHovered = $0 }.onDisappear { isHovered = false }
        .accessibilityElement(children: .contain).accessibilityAction(named: "Configure") { onConfigure() }.animation(reduceMotion ? nil : .easeOut(duration: 0.14), value: active)
    }
}

private extension View {
    func cloudOverviewSurface() -> some View {
        self.padding(14).frame(maxWidth: .infinity, alignment: .leading)
            .background(Color.primary.opacity(0.045), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75))
    }
}
