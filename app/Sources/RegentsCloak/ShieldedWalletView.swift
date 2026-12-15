#if CLOAK_DEV_PRIVATE_FUNDS
import AppKit
#endif
import CloakChat
import CloakControl
import SwiftUI
struct ShieldedWalletView: View {
    static var isAvailable: Bool { true }
    var embeddedInSettings = true; var anonFundsTermsAccepted: Binding<Bool> = .constant(true); var anonFundsTermsAcceptedAt: Date? = nil; var onAcceptAnonFundsTerms: (() -> Void)? = nil
    @Binding var rail: PrivateFundsRail
    @Binding var requestedEVMTab: ShieldedWalletTab?
    #if CLOAK_DEV_PRIVATE_FUNDS
    @State private var sidebarOpen = true
    @State private var confirmExternalURL: URL?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    #endif

    var body: some View {
        Group {
            if !anonFundsTermsAccepted.wrappedValue {
                VStack(spacing: 0) {
                    NetworkTrafficTopStrip(title: "Private Funds Wallet")
                    ShieldedAnonFundsTermsGateView(embeddedInForm: embeddedInSettings, onAccept: {
                        anonFundsTermsAccepted.wrappedValue = true
                        onAcceptAnonFundsTerms?()
                        PrivateFundsLifecycle.shared.handleSphereChange(
                            sphere: .privateFunds,
                            activeRail: rail,
                            termsAccepted: true
                        )
                    })
                }
            } else {
                #if CLOAK_DEV_PRIVATE_FUNDS
                GeometryReader { geo in
                    let showSidebar = sidebarOpen && geo.size.width >= 900
                    HStack(spacing: 0) {
                        if showSidebar {
                            PrivateFundsSidebar(selection: $rail)
                                .frame(width: 196)
                                .background(.bar)
                            Divider()
                        }
                        VStack(spacing: 0) {
                            privateFundsDevHeader(showCompactPicker: !showSidebar)
                            Divider()
                            privateRailContent
                                .frame(maxWidth: .infinity, maxHeight: .infinity)
                        }
                    }
                }
                .onChange(of: rail) { _, next in
                    PrivateFundsLifecycle.shared.handleRailPickerChange(
                        to: next,
                        termsAccepted: anonFundsTermsAccepted.wrappedValue
                    )
                }
                .cloakExternalBrowserSheet($confirmExternalURL)
                .onChange(of: PrivateFundsLifecycle.shared.sessionGeneration) { _, _ in
                    confirmExternalURL = nil
                }
                #else
                VStack(spacing: 0) {
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: 12) {
                            railPicker
                                .pickerStyle(.segmented)
                                .fixedSize()
                            Spacer()
                            RegentsAgentsButton()
                            NetworkTrafficSigil()
                        }
                        VStack(alignment: .leading, spacing: 8) {
                            railPicker
                                .pickerStyle(.menu)
                            HStack {
                                RegentsAgentsButton()
                                Spacer()
                                NetworkTrafficSigil()
                            }
                        }
                    }
                    .padding(.horizontal, 16)
                    .padding(.vertical, 8)
                    .background(.bar)
                    Divider()
                    privateRailContent
                }
                .onChange(of: rail) { _, next in
                    PrivateFundsLifecycle.shared.handleRailPickerChange(
                        to: next,
                        termsAccepted: anonFundsTermsAccepted.wrappedValue
                    )
                }
                #endif
            }
        }
    }

    @ViewBuilder
    private var privateRailContent: some View {
        switch rail {
        case .overview:
            #if CLOAK_DEV_PRIVATE_FUNDS
            PrivateFundsOverviewView(
                onSelect: { rail = $0 },
                onExternalURL: { confirmExternalURL = $0 }
            )
            #else
            walletChooser
            #endif
        case .zcash:
            ZcashWalletView()
        case .privacyPools:
            WalletScreens(
                wallet: .shared,
                mode: .privacyPools,
                termsAcceptedAt: anonFundsTermsAcceptedAt,
                requestedTab: $requestedEVMTab,
                onSwitchRail: { rail = $0 }
            )
            .id("privacyPools-\(ShieldedWallet.shared.visit)")
        case .railgun:
            WalletScreens(
                wallet: .shared,
                mode: .railgun,
                termsAcceptedAt: anonFundsTermsAcceptedAt,
                requestedTab: $requestedEVMTab,
                onSwitchRail: { rail = $0 }
            )
            .id("railgun-\(ShieldedWallet.shared.visit)")
        #if CLOAK_DEV_PRIVATE_FUNDS || DEBUG || CLOAK_SHIELDED_WALLET_DEV
        case .pqaiEthereum:
            #if CLOAK_DEV_PRIVATE_FUNDS
            PqaiEthereumView(
                onSelectRail: { rail = $0 },
                onExternalURL: { confirmExternalURL = $0 }
            )
            #else
            PqaiEthereumView(
                onSelectRail: { rail = $0 },
                onExternalURL: nil
            )
            #endif
        #endif
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        case .aztec:
            AztecWalletView()
        #endif
        #if CLOAK_DEV_PRIVATE_FUNDS
        case .tacit:
            TacitWorkspaceView()
        case .seal:
            SealWorkspaceView()
        case .zama:
            ZamaWorkspaceView()
        #endif
        }
    }

    #if CLOAK_DEV_PRIVATE_FUNDS
    private func privateFundsDevHeader(showCompactPicker: Bool) -> some View {
        HStack(spacing: 8) {
            Button {
                withAnimation(reduceMotion ? nil : Motion.quick) {
                    sidebarOpen.toggle()
                }
            } label: {
                Image(systemName: "sidebar.left")
                    .font(.callout)
                    .padding(5)
            }
            .buttonStyle(.tactile(cornerRadius: 6))
            .help(sidebarOpen ? "Hide Private Funds sidebar" : "Show Private Funds sidebar")
            .accessibilityLabel(sidebarOpen ? "Hide Private Funds sidebar" : "Show Private Funds sidebar")

            if showCompactPicker {
                Picker("Private Funds Wallet Rail", selection: $rail) {
                    ForEach(PrivateFundsRail.allCases) { item in
                        Text(item.rawValue).tag(item)
                    }
                }
                .pickerStyle(.menu)
                .labelsHidden()
                .fixedSize()
            } else if rail != .overview {
                Button {
                    withAnimation(reduceMotion ? nil : Motion.quick) {
                        rail = .overview
                    }
                } label: {
                    Label("Overview", systemImage: "chevron.left")
                        .font(.callout.weight(.medium))
                        .padding(.horizontal, 8)
                        .padding(.vertical, 4)
                }
                .buttonStyle(.tactile(cornerRadius: 6))
                .help("Return to Private Funds Overview (⌘[)")
            } else {
                Text("Private Funds Overview")
                    .font(.callout.weight(.medium))
            }
            Spacer(minLength: 8)
            RegentsAgentsButton()
            NetworkTrafficSigil()
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .background(.bar)
    }
    #else
    private var railPicker: some View {
        Picker("Private Funds", selection: $rail) {
            ForEach(PrivateFundsRail.allCases) { item in
                Text(item.rawValue).tag(item)
            }
        }
        .labelsHidden()
    }

    private var walletChooser: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                Text("Choose a wallet")
                    .font(.title2.weight(.semibold))
                    .accessibilityAddTraits(.isHeader)
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 220), spacing: 12)], spacing: 12) {
                    walletButton(.privacyPools, detail: "0xbow Privacy Pools v2 on Base, Ethereum & Sepolia")
                    walletButton(.railgun, detail: "Kohaku 0zk shielded wallet on Ethereum, Arbitrum & Polygon")
                    walletButton(.zcash, detail: "Shielded ZEC on the Zcash testnet")
                }
            }
            .frame(maxWidth: 640, alignment: .leading)
            .padding(16)
        }
    }

    private func walletButton(_ destination: PrivateFundsRail, detail: String) -> some View {
        Button {
            rail = destination
        } label: {
            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    PrivateRailIcon(rail: destination, size: 22, paired: true)
                    Spacer()
                    Image(systemName: "chevron.forward").foregroundStyle(.secondary)
                }
                .accessibilityHidden(true)
                Text(destination.rawValue).font(.headline)
                Text(detail).font(.callout).foregroundStyle(.secondary)
            }
            .multilineTextAlignment(.leading)
            .fixedSize(horizontal: false, vertical: true)
            .padding(14)
            .frame(maxWidth: .infinity, minHeight: 124, alignment: .topLeading)
            .background(Color.primary.opacity(0.045), in: RoundedRectangle(cornerRadius: 12))
            .contentShape(.rect)
        }
        .buttonStyle(.tactile(RoundedRectangle(cornerRadius: 12)))
        .accessibilityLabel(destination.rawValue)
        .accessibilityHint(detail)
    }
    #endif
}

private struct PrivateRailIcon: View {
    let rail: PrivateFundsRail; var size: CGFloat = 18; var paired = false
    private var asset: BrandLogoAsset? {
        switch rail {
        case .overview: nil
        case .privacyPools: .privacyPools
        case .railgun: .railgun
        case .zcash: .zcash
        #if CLOAK_DEV_PRIVATE_FUNDS || DEBUG || CLOAK_SHIELDED_WALLET_DEV
        case .pqaiEthereum: nil
        #endif
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        case .aztec: .aztec
        #endif
        #if CLOAK_DEV_PRIVATE_FUNDS
        case .tacit: .tacit
        case .seal: .seal
        case .zama: nil
        #endif
        }
    }
    private var fallbackSymbol: String {
        #if CLOAK_DEV_PRIVATE_FUNDS
        if rail == .zama { return "lock.doc" }
        #endif
        #if CLOAK_DEV_PRIVATE_FUNDS || DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if rail == .pqaiEthereum { return "atom" }
        #endif
        return "square.grid.2x2"
    }
    var body: some View {
        if let asset {
            BrandLogoView(asset: asset, size: size)
        } else {
            Image(systemName: fallbackSymbol).font(.system(size: size * 0.85, weight: .semibold)).frame(width: size, height: size)
        }
    }
}

#if CLOAK_DEV_PRIVATE_FUNDS
private struct PrivateFundsSidebar: View {
    @Binding var selection: PrivateFundsRail
    private let settings = AppSettings.standard

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 3) {
                sidebarButton(.overview)
                Text("Private Rails")
                    .font(.caption.weight(.medium))
                    .foregroundStyle(.secondary)
                    .padding(.leading, 10)
                    .padding(.top, 12)
                sidebarButton(.privacyPools)
                sidebarButton(.railgun)
                sidebarButton(.zcash)
                sidebarButton(.pqaiEthereum)
                sidebarButton(.tacit)
                sidebarButton(.seal)
                #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
                sidebarButton(.aztec)
                #endif
                sidebarButton(.zama)
            }
            .padding(10)
        }
    }

    private func sidebarButton(_ item: PrivateFundsRail) -> some View {
        let active = selection == item
        let pinned = item != .overview && settings.isSphereAppPinned(item.pinKey)
        return Button {
            selection = item
        } label: {
            HStack(spacing: 8) {
                PrivateRailIcon(rail: item, size: 15, paired: false)
                    .frame(width: 16)
                Text(item.rawValue)
                    .lineLimit(1)
                Spacer(minLength: 4)
                if pinned {
                    Image(systemName: "pin.fill")
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                        .accessibilityHidden(true)
                }
            }
            .font(.callout.weight(active ? .semibold : .regular))
            .padding(.horizontal, 10)
            .padding(.vertical, 7)
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(Rectangle())
            .foregroundStyle(active ? Color.accentColor : .primary)
            .background(
                active ? Color.accentColor.opacity(0.13) : .clear,
                in: RoundedRectangle(cornerRadius: 7)
            )
        }
        .buttonStyle(.tactile(cornerRadius: 7))
        .accessibilityAddTraits(active ? .isSelected : [])
    }
}

private struct PrivateRailCatalogItem: Identifiable {
    let rail: PrivateFundsRail
    let badge: String
    let badgeColor: Color
    let subtitle: String
    let websiteURL: URL?

    var id: PrivateFundsRail { rail }
}

private struct PrivateFundsOverviewView: View {
    let onSelect: (PrivateFundsRail) -> Void
    let onExternalURL: (URL) -> Void
    private let settings = AppSettings.standard
    @State private var searchQuery = ""
    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    @State private var breakUI = BreakUIStore.shared
    init(onSelect: @escaping (PrivateFundsRail) -> Void, onExternalURL: @escaping (URL) -> Void, initialSearchQuery: String = "") {
        self.onSelect = onSelect
        self.onExternalURL = onExternalURL
        _searchQuery = State(initialValue: initialSearchQuery)
    }
    #endif

    private func pinKey(for rail: PrivateFundsRail) -> String {
        rail.pinKey
    }

    private static let cards: [PrivateRailCatalogItem] = {
        var items: [PrivateRailCatalogItem] = [
            PrivateRailCatalogItem(
                rail: .privacyPools,
                badge: "Over Tor · Base & ETH",
                badgeColor: .green,
                subtitle: "0xbow Privacy Pools v2 with bulk ASP screening and relayed exits over Tor (Base, Ethereum, Sepolia).",
                websiteURL: URL(string: "https://privacypools.com")
            ),
            PrivateRailCatalogItem(
                rail: .railgun,
                badge: "Over Tor · Multi-Chain",
                badgeColor: .blue,
                subtitle: "Kohaku 0zk shielded balances, local Merkle POI, and private swaps over Tor (Ethereum, Arbitrum, Polygon).",
                websiteURL: URL(string: "https://railgun.org")
            ),
            PrivateRailCatalogItem(
                rail: .zcash,
                badge: "Isolated Vault",
                badgeColor: .blue,
                subtitle: "Shielded-only Zcash (Orchard) with isolated 24-word ZIP-32 vault over Tor.",
                websiteURL: URL(string: "https://z.cash")
            ),
            PrivateRailCatalogItem(
                rail: .pqaiEthereum,
                badge: "Dev Preview · Daisugi & WHIR",
                badgeColor: .teal,
                subtitle: "Daisugi devnet-0 (EIP-8141/8250 Frames & LeanSPHINCS), leanPCS WHIR lab, and BN254 post-quantum posture.",
                websiteURL: URL(string: "https://daisugi.fyi")
            ),
            PrivateRailCatalogItem(
                rail: .tacit,
                badge: "Dev Preview · Offline",
                badgeColor: .orange,
                subtitle: "Starfish V2 dual-leg archive verifier, Swarm prover, and ERC-8810 PQ.",
                websiteURL: URL(string: "https://tacit.finance/")
            ),
            PrivateRailCatalogItem(
                rail: .seal,
                badge: "Sepolia Preview · Tor",
                badgeColor: .indigo,
                subtitle: "Post-quantum hash-based SNARK pool (zero ASPs / viewing keys), Aave V3 earn, reclaimable/final sends, and RFQ quotes.",
                websiteURL: URL(string: "https://sealpool.app")
            ),
            PrivateRailCatalogItem(
                rail: .zama,
                badge: "Sepolia Preview · All modes",
                badgeColor: .teal,
                subtitle: "Confidential tokens — encrypted amounts with Cloak review, Access view, and agent proposals (addresses stay public).",
                websiteURL: URL(string: "https://docs.zama.org")
            ),
        ]
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        items.append(
            PrivateRailCatalogItem(
                rail: .aztec,
                badge: "Dev Alpha · Tor",
                badgeColor: .purple,
                subtitle: "Sandboxed Aztec v6 private notes, BN254 UltraHonk, and single-use receive requests over Tor.",
                websiteURL: URL(string: "https://docs.aztec.network")
            )
        )
        #endif
        return items
    }()

    private static let grid = [
        GridItem(.adaptive(minimum: 250), spacing: 12, alignment: .top)
    ]

    private var sourceCards: [PrivateRailCatalogItem] {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let overrides = breakUI.privateOverviewCatalogOverrides {
            return overrides.map {
                PrivateRailCatalogItem(
                    rail: $0.rail,
                    badge: $0.badge,
                    badgeColor: $0.badgeColor,
                    subtitle: $0.subtitle,
                    websiteURL: $0.websiteURL
                )
            }
        }
        #endif
        return Self.cards
    }

    private var filteredCards: [PrivateRailCatalogItem] {
        let query = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let matching = query.isEmpty ? sourceCards : sourceCards.filter { card in
            card.rail.rawValue.lowercased().contains(query)
                || card.subtitle.lowercased().contains(query)
                || card.badge.lowercased().contains(query)
        }
        let pinned = matching.filter { settings.isSphereAppPinned(pinKey(for: $0.rail)) }
        let unpinned = matching.filter { !settings.isSphereAppPinned(pinKey(for: $0.rail)) }
        return pinned + unpinned
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                SphereGallerySearchBar(placeholder: "Filter private rails", text: $searchQuery, width: 220)
                    .onChange(of: searchQuery) { _, next in
                        if next.count > 120 { searchQuery = String(next.prefix(120)) }
                    }

                if filteredCards.isEmpty {
                    RexEmptyStateCard(
                        symbol: "magnifyingglass",
                        title: "No Matching Private Rails",
                        message: "No private rails match “\(searchQuery)”.",
                        actionTitle: "Clear Filter",
                        action: { searchQuery = "" }
                    )
                } else {
                    LazyVGrid(columns: Self.grid, alignment: .leading, spacing: 12) {
                        ForEach(filteredCards) { item in
                            let key = pinKey(for: item.rail)
                            PrivateRailCatalogCard(
                                item: item,
                                isPinned: settings.isSphereAppPinned(key),
                                onTogglePin: { settings.toggleSphereAppPin(key) },
                                onOpen: { onSelect(item.rail) },
                                onExternalURL: onExternalURL
                            )
                        }
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 16)
            .padding(.top, 16)
            .padding(.bottom, 52)
        }
        .onChange(of: PrivateFundsLifecycle.shared.sessionGeneration) { _, _ in
            searchQuery = ""
        }
    }
}

private struct PrivateRailCatalogCard: View {
    let item: PrivateRailCatalogItem
    let isPinned: Bool
    let onTogglePin: () -> Void
    let onOpen: () -> Void
    let onExternalURL: (URL) -> Void
    @State private var isHovered = false

    var body: some View {
        ZStack(alignment: .bottomTrailing) {
            Button(action: onOpen) {
                VStack(alignment: .leading, spacing: 10) {
                    HStack(alignment: .top, spacing: 10) {
                        PrivateRailIcon(rail: item.rail, size: 22, paired: true)
                        VStack(alignment: .leading, spacing: 3) {
                            Text(verbatim: item.rail.rawValue)
                                .font(.headline)
                                .foregroundStyle(.primary)
                                .fixedSize(horizontal: false, vertical: true)
                            ShieldedWalletPill(
                                words: item.badge,
                                color: item.badgeColor,
                                flexible: true
                            )
                        }
                        Spacer(minLength: 28)
                    }
                    Text(verbatim: item.subtitle)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(3)
                        .fixedSize(horizontal: false, vertical: true)
                        .help(item.subtitle)
                    Spacer(minLength: 0)
                    HStack(spacing: 8) {
                        HStack(spacing: 4) {
                            Text("Open").font(.caption.weight(.semibold))
                            Image(systemName: "chevron.right").flipsForRightToLeftLayoutDirection(true).font(.caption2.weight(.semibold))
                        }
                        .foregroundStyle(.white)
                        .padding(.horizontal, 10).padding(.vertical, 4)
                        .background(Color.accentColor, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                        Spacer(minLength: 0)
                        if item.websiteURL != nil { Color.clear.frame(width: 72, height: 22) }
                    }
                }
                .padding(14)
                .frame(maxWidth: .infinity, minHeight: 140, alignment: .topLeading)
                .background(
                    RoundedRectangle(cornerRadius: 10)
                        .fill(isHovered ? Color.primary.opacity(0.06) : Color.primary.opacity(0.03))
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 10)
                        .strokeBorder(
                            isHovered ? Color.accentColor.opacity(0.35) : Color.primary.opacity(0.08),
                            lineWidth: 1
                        )
                )
                .contentShape(RoundedRectangle(cornerRadius: 10))
                .textSelection(.disabled)
            }
            .buttonStyle(.plain)
            .overlay(alignment: .topTrailing) {
                PinToggleButton(pinned: isPinned, title: item.rail.rawValue, action: onTogglePin)
                    .padding(10)
            }

            if let url = item.websiteURL {
                Button {
                    onExternalURL(url)
                } label: {
                    HStack(spacing: 3) {
                        Text("Website")
                        Image(systemName: "arrow.up.right").flipsForRightToLeftLayoutDirection(true).font(.caption2.weight(.semibold))
                    }
                }
                .buttonStyle(.cloakPush)
                .controlSize(.small)
                .fixedSize()
                .padding(.trailing, 14)
                .padding(.bottom, 14)
            }
        }
        .onHover { hovering in
            isHovered = hovering
        }
        .onDisappear { isHovered = false }
    }
}
#endif
enum ShieldedWalletTab: String, CaseIterable, Identifiable {
    case overview = "Overview"
    case privacyPools = "Pools & Notes"
    case poolAndNotes = "Pool & Notes"
    case swap = "Swap"
    case fundAI = "Fund AI"
    case walletAndNodes = "Wallet & Nodes"
    var id: Self { self }
}

private enum EvmRailMode: Equatable {
    case privacyPools
    case railgun

    var networks: [ShieldedWalletNetwork] {
        switch self {
        case .privacyPools: ShieldedWalletNetwork.privacyPoolsCases
        case .railgun: ShieldedWalletNetwork.railgunCases
        }
    }

    var tabs: [ShieldedWalletTab] {
        switch self {
        case .privacyPools: [.privacyPools, .fundAI, .walletAndNodes]
        case .railgun: [.overview, .poolAndNotes, .swap, .fundAI]
        }
    }

    var defaultTab: ShieldedWalletTab {
        switch self {
        case .privacyPools: .privacyPools
        case .railgun: .overview
        }
    }

    var emptyStateHeadline: String {
        switch self {
        case .privacyPools: "Hold and send Base and Ethereum ETH and USDC privately through Privacy Pools v2 over Tor."
        case .railgun: "Hold and send ERC-20 tokens and ETH privately through RAILGUN (Kohaku) over Tor."
        }
    }

    var emptyStateSymbol: String {
        switch self {
        case .privacyPools: "shield.lefthalf.filled"
        case .railgun: "lock.shield"
        }
    }
}

private struct WalletScreens: View {
    private enum NoWalletSheet: String, Identifiable { case add, hardware; var id: String { rawValue } }
    let wallet: ShieldedWallet
    let mode: EvmRailMode
    var termsAcceptedAt: Date? = nil
    @Binding var requestedTab: ShieldedWalletTab?
    var onSwitchRail: (PrivateFundsRail) -> Void
    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    var previewWallet: ShieldedWallet? = nil
    @State private var breakUI = BreakUIStore.shared
    private var activeWallet: ShieldedWallet {
        previewWallet ?? (breakUI.shieldedWallet(forPrivacyPools: mode == .privacyPools) ?? wallet)
    }
    #else
    private var activeWallet: ShieldedWallet { wallet }
    #endif
    @State private var selectedTab: ShieldedWalletTab
    @State private var creating = false
    @State private var noWalletSheet: NoWalletSheet?

    private var visibleTab: Binding<ShieldedWalletTab> {
        Binding(
            get: {
                if let requestedTab, mode.tabs.contains(requestedTab) { return requestedTab }
                return selectedTab
            },
            set: { selectedTab = $0 }
        )
    }

    init(
        wallet: ShieldedWallet,
        mode: EvmRailMode,
        termsAcceptedAt: Date? = nil,
        requestedTab: Binding<ShieldedWalletTab?> = .constant(nil),
        onSwitchRail: @escaping (PrivateFundsRail) -> Void
    ) {
        self.wallet = wallet
        self.mode = mode
        self.termsAcceptedAt = termsAcceptedAt
        _requestedTab = requestedTab
        self.onSwitchRail = onSwitchRail
        _selectedTab = State(initialValue: mode.defaultTab)
    }

    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    init(
        previewWallet: ShieldedWallet,
        mode: EvmRailMode,
        initialTab: ShieldedWalletTab,
        termsAcceptedAt: Date? = Date.now,
        onSwitchRail: @escaping (PrivateFundsRail) -> Void = { _ in }
    ) {
        self.wallet = previewWallet
        self.previewWallet = previewWallet
        self.mode = mode
        self.termsAcceptedAt = termsAcceptedAt
        _requestedTab = .constant(nil)
        self.onSwitchRail = onSwitchRail
        _selectedTab = State(initialValue: initialTab)
    }
    #endif

    private func alignNetworkIfNeeded() {
        let w = activeWallet
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if w.isBreakUIFixture { return }
        #endif
        if w.pendingPrivateFund != nil || w.pendingShieldDeposit != nil { return }
        switch mode {
        case .privacyPools:
            if !w.network.hasPrivacyPoolsV2 { w.network = .base }
        case .railgun:
            if !w.network.hasRailgunPool { w.network = .ethereum }
        }
    }

    var body: some View {
        let wallet = activeWallet
        Group {
            switch wallet.phase {
            case .closed, .opening:
                VStack(spacing: 12) { ProgressView(); if wallet.torPosture == .bootstrapping { Text("Starting isolated Tor circuit…").font(.callout).foregroundStyle(.secondary) } }.frame(maxWidth: .infinity, maxHeight: .infinity)
            case .noWallet where creating:
                CreateWallet(wallet: wallet) { creating = false }
            case .noWallet:
                Form {
                    ShieldedNetworkSection(wallet: wallet, networks: mode.networks)
                    Section {
                        VStack(spacing: 16) {
                            Image(systemName: mode.emptyStateSymbol).font(.system(size: 34)).foregroundStyle(.tint)
                            Text(mode.emptyStateHeadline).multilineTextAlignment(.center)
                            let createBtn = Button("Create wallet") { creating = true }.buttonStyle(.cloakProminent).fixedSize()
                            let addBtn = Button("Add existing") { noWalletSheet = .add }.buttonStyle(.cloakPush).fixedSize()
                            let hwBtn = Button("USB Hardware…") { noWalletSheet = .hardware }.buttonStyle(.cloakPush).fixedSize()
                            ViewThatFits(in: .horizontal) {
                                HStack(spacing: 10) {
                                    createBtn
                                    addBtn
                                    hwBtn
                                }
                                VStack(spacing: 8) {
                                    HStack(spacing: 8) {
                                        createBtn
                                        addBtn
                                    }
                                    hwBtn
                                }
                            }
                            .controlSize(.large)
                        }.frame(maxWidth: .infinity).padding(.vertical, 28)
                    }
                }.formStyle(.grouped).scrollContentBackground(.hidden).contentMargins(.top, 8, for: .scrollContent)
                .sheet(item: $noWalletSheet) { switch $0 { case .add: AddWallet(wallet: wallet); case .hardware: ShieldedWalletHardwareSheet(wallet: wallet) } }
            case .needsTestChain:
                Form {
                    ShieldedNetworkSection(wallet: wallet, networks: mode.networks)
                    Section {
                        HStack {
                            Text("Run a chain on this Mac with test funds."); Spacer()
                            if wallet.startingTestChain { ProgressView().controlSize(.small); Text("Starting…").foregroundStyle(.secondary) } else { Button("Start") { wallet.startTestChain() }.buttonStyle(.cloakProminent).disabled(!wallet.online) }
                        }
                        ProblemText(wallet: wallet, place: .testChain)
                    } footer: { ShieldedWalletOfflineNote(wallet: wallet) }
                }.formStyle(.grouped).scrollContentBackground(.hidden).contentMargins(.top, 8, for: .scrollContent)
            case .locked(let reason):
                Form {
                    Section {
                        VStack(spacing: 14) {
                            Image(systemName: "lock.fill").font(.system(size: 32)).foregroundStyle(.tint)
                            Text("Private Funds Wallet Locked").font(.headline)
                            Text(reason).font(.callout).foregroundStyle(.secondary).multilineTextAlignment(.center)
                            Text("Your keys stay sealed in Keychain — no seed phrase or viewing key needed.").font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center)
                            if let err = wallet.lockError { Text(err).font(.caption).foregroundStyle(.red) }
                            Button(wallet.unlocking ? "Unlocking…" : "Unlock with Touch ID / Password") { wallet.unlock() }
                                .buttonStyle(.cloakProminent).controlSize(.large).disabled(wallet.unlocking)
                        }.frame(maxWidth: .infinity).padding(.vertical, 28)
                    }
                }.formStyle(.grouped).scrollContentBackground(.hidden).contentMargins(.top, 8, for: .scrollContent)
            case .ready(let opened):
                WalletForm(
                    wallet: wallet,
                    mode: mode,
                    opened: opened,
                    termsAcceptedAt: termsAcceptedAt,
                    selectedTab: visibleTab,
                    onSwitchRail: onSwitchRail
                )
                .onChange(of: requestedTab, initial: true) {
                    if let tab = requestedTab {
                        if mode.tabs.contains(tab) { selectedTab = tab }
                        requestedTab = nil
                    }
                }
            case .failed(let message):
                Form {
                    ShieldedNetworkSection(wallet: wallet, networks: mode.networks)
                    Section {
                        ShieldedWalletProblemText(message: message)
                        HStack { Button("Try again") { wallet.reopen() }.buttonStyle(.cloakProminent).tip("Re-attempt opening your local encrypted vault and Tor circuit."); Spacer(); ForgetButton(wallet: wallet) }
                        ProblemText(wallet: wallet, place: .forget)
                    }
                }.formStyle(.grouped).scrollContentBackground(.hidden).contentMargins(.top, 8, for: .scrollContent)
            }
        }
        .onAppear { alignNetworkIfNeeded() }
        .onChange(of: mode) { _, next in
            if !next.tabs.contains(selectedTab) { selectedTab = next.defaultTab }
            alignNetworkIfNeeded()
        }
    }
}
struct ShieldedNetworkSection: View {
    @Bindable var wallet: ShieldedWallet
    var networks: [ShieldedWalletNetwork] = ShieldedWalletNetwork.userVisibleCases
    private var pickerOptions: [ShieldedWalletNetwork] {
        networks.contains(wallet.network) ? networks : [wallet.network] + networks
    }
    var body: some View {
        Section {
            LabeledContent("Network") {
                HStack(spacing: 8) {
                    if wallet.network == .testChain { ShieldedWalletPill.testFunds }
                    if case .noWallet = wallet.phase { if !wallet.online { TorPosturePill(posture: .offline) } else if wallet.allowDirectWithoutTor { TorPosturePill(posture: .directClearnet) } } else { TorPosturePill(posture: wallet.torPosture) }
                    Picker("Network", selection: $wallet.network) { ForEach(pickerOptions) { Text($0.title).tag($0) } }.pickerStyle(.menu).labelsHidden().fixedSize()
                }
            }
        }
    }
}
private struct TorPosturePill: View {
    let posture: ShieldedWallet.TorPosture
    var body: some View {
        switch posture { case .connected: EmptyView(); case .bootstrapping: ShieldedWalletPill(words: "Tor connecting…", color: .blue); case .directClearnet: ShieldedWalletPill(words: "Direct · no Tor", color: .orange); case .offline: ShieldedWalletPill(words: "Offline", color: .gray); case .failed: ShieldedWalletPill(words: "Tor failed", color: .red) }
    }
}
private struct WalletForm: View {
    private enum ActiveSheet: Identifiable {
        case action(id: UUID = UUID(), kind: ShieldedWalletAction.Kind, tokenSymbol: String?, amount: String?)
        case nodes, audit, allowances, ephemeralVaults, terms, recoveryPhrase(String), viewingKey(String)
        var id: String {
            switch self {
            case .action(let id, _, _, _): "action-\(id.uuidString)"
            case .nodes: "nodes"
            case .audit: "audit"
            case .allowances: "allowances"
            case .ephemeralVaults: "ephemeralVaults"
            case .terms: "terms"
            case .recoveryPhrase: "recoveryPhrase"
            case .viewingKey: "viewingKey"
            }
        }
    }
    @Bindable var wallet: ShieldedWallet
    let mode: EvmRailMode
    let opened: ShieldedWalletOpened
    var termsAcceptedAt: Date? = nil
    @Binding var selectedTab: ShieldedWalletTab
    let onSwitchRail: (PrivateFundsRail) -> Void
    @State private var activeSheet: ActiveSheet?
    @State private var advisoryExpanded = false
    @State private var loadingPhrase = false
    @State private var loadingViewingKey = false
    @State private var ephemeralVaultsError: String?
    @State private var visiblePublicTokens = 25
    var body: some View {
        VStack(spacing: 0) {
            SettingsSubTabBar(tabs: mode.tabs, selection: $selectedTab, title: \.rawValue, showsTrafficSigil: false)
            switch selectedTab {
            case .overview: vaultForm(isRailgun: true)
            case .privacyPools:
                ShieldedPrivacyPoolsTabView(wallet: wallet, opened: opened, networks: mode.networks)
            case .walletAndNodes:
                vaultForm(isRailgun: false)
            case .poolAndNotes:
                Form {
                    ShieldedNetworkSection(wallet: wallet, networks: mode.networks)
                    Section { ShieldedWalletPhase2Panel(dataSource: wallet.liveDataSource, chainId: wallet.network.chainId, onSelectBucketAmount: opened.canSend ? (wallet.network.hasRailgunPool ? { activeSheet = .action(kind: .deposit, tokenSymbol: $0, amount: $1) } : { _, _ in onSwitchRail(.privacyPools) }) : nil) }
                }.formStyle(.grouped).scrollContentBackground(.hidden).contentMargins(.top, 8, for: .scrollContent)
            case .swap:
                if !wallet.network.hasRailgunPool { baseRailgunUnavailableForm(feature: "Private swaps") }
                else if opened.canSend {
                    VStack(spacing: 0) {
                        if wallet.network != .testChain && wallet.network != .sepolia {
                            Label("Mainnet RAILGUN swap execution is gated (quote preview only) until the atomic RelayAdapt broadcaster rail ships. Use Privacy Pools v2 Relayed Withdraw for live private exits today.", systemImage: "info.circle")
                                .font(.caption).foregroundStyle(.secondary).padding(.horizontal, 16).padding(.vertical, 8).frame(maxWidth: .infinity, alignment: .leading).background(.bar)
                            Divider()
                        }
                        // `ShieldedWallet.executePrivateSwap` enforces Touch ID directly.
                        ShieldedPrivateSwapView(dataSource: wallet.liveDataSource, securityProfile: wallet.securityProfile, ledger: wallet.phase3Ledger, poolSnapshot: wallet.poolSnapshot, recentActivity: wallet.activitySnapshot?.entries ?? [], spendableNotes: wallet.notesSnapshot?.spendableNotes ?? [], transport: wallet.phase2TransportPosture, initialSourceChainId: wallet.network.shieldedChainId, networkHeader: AnyView(ShieldedNetworkSection(wallet: wallet, networks: mode.networks)), onAuthenticateOwner: nil).id(wallet.network)
                    }
                } else { viewOnlyUnavailableForm(feature: "Private swaps") }
            case .fundAI:
                if mode == .railgun && !wallet.network.hasRailgunPool { baseRailgunUnavailableForm(feature: "Private AI funding") }
                else if opened.canSend {
                    VStack(spacing: 0) {
                        if mode == .privacyPools {
                            ShieldedPPv2CloudWorkFunderView(wallet: wallet, opened: opened, networks: mode.networks).id(wallet.network)
                        } else {
                            if wallet.network != .testChain && wallet.network != .sepolia {
                                Label("Mainnet RAILGUN AI execution is gated (quote preview only) until gasless broadcasters ship. Use the Privacy Pools v2 rail on Base or Ethereum for live private funding.", systemImage: "info.circle")
                                    .font(.caption).foregroundStyle(.secondary).padding(.horizontal, 16).padding(.vertical, 8).frame(maxWidth: .infinity, alignment: .leading).background(.bar)
                                Divider()
                            }
                            // `ShieldedWallet.executePrivateAIFunding` enforces Touch ID directly.
                            ShieldedFundPrivateAIView(dataSource: wallet.liveDataSource, securityProfile: wallet.securityProfile, ledger: wallet.phase3Ledger, knownPublicEOAs: Set([opened.publicAddress].compactMap { $0 }), sourceChainId: wallet.network.shieldedChainId, networkHeader: AnyView(ShieldedNetworkSection(wallet: wallet, networks: mode.networks)), suggestedDestination: { await wallet.suggestedAIDestinationAddress(for: $0) }, onAuthenticateOwner: nil).id(wallet.network)
                        }
                        Divider()
                        HStack(spacing: 10) {
                            let n = wallet.ephemeralVaults.count
                            if let err = ephemeralVaultsError { Label(err, systemImage: "exclamationmark.triangle.fill").font(.caption).foregroundStyle(.orange).lineLimit(1).truncationMode(.tail).help(err) }
                            else { Text(n == 0 ? "Ephemeral vaults" : "\(n.formatted()) ephemeral \(n == 1 ? "vault" : "vaults")").font(.caption).monospacedDigit().foregroundStyle(.secondary) }
                            Spacer(); Button("Manage…") { activeSheet = .ephemeralVaults }.controlSize(.small).fixedSize()
                        }.padding(.leading, 20).padding(.trailing, 56).padding(.vertical, 10).background(.bar)
                    }.task(id: wallet.network) {
                        do {
                            _ = try await wallet.loadEphemeralVaults()
                            ephemeralVaultsError = nil
                        } catch is CancellationError {
                        } catch {
                            ephemeralVaultsError = "Couldn't read ephemeral vaults: \(error.localizedDescription)"
                        }
                    }
                } else { viewOnlyUnavailableForm(feature: "Private AI funding") }
            }
        }
        .onChange(of: wallet.pendingPrivateFund, initial: true) { _, req in
            guard let req else { return }
            if Date().timeIntervalSince(req.createdAt) > 120 { wallet.pendingPrivateFund = nil; return }
            wallet.pendingShieldDeposit = nil; wallet.network = req.network; selectedTab = .fundAI
        }
        .onChange(of: wallet.pendingShieldDeposit, initial: true) { _, req in
            guard let req else { return }
            wallet.pendingPrivateFund = nil
            if req.rail == .privacyPoolsV2 {
                if mode == .privacyPools {
                    wallet.network = req.network
                    selectedTab = .privacyPools
                } else {
                    onSwitchRail(.privacyPools)
                }
            } else if mode == .railgun {
                wallet.network = req.network
                wallet.pendingShieldDeposit = nil
                selectedTab = .overview
                activeSheet = .action(kind: .deposit, tokenSymbol: req.symbol, amount: req.amount)
            } else {
                onSwitchRail(.railgun)
            }
        }
        .onChange(of: PrivateFundsLifecycle.shared.sessionGeneration) { _, _ in activeSheet = nil }
        .sheet(item: $activeSheet) { sheet in
            switch sheet {
            case .action(_, let kind, let tokenSymbol, let amount): ShieldedWalletActionSheet(wallet: wallet, opened: opened, kind: kind, initialTokenSymbol: tokenSymbol, initialAmount: amount)
            case .nodes: PrivacyNodesSheet(wallet: wallet)
            case .audit: ShieldedPrivacyAuditSheet(wallet: wallet)
            case .allowances: WalletAllowanceView(wallet: wallet)
            case .terms:
                ShieldedAnonFundsTermsGateView(readOnly: true, acceptedAt: termsAcceptedAt, onClose: { activeSheet = nil })
                    .frame(minWidth: 320, idealWidth: 600, minHeight: 360, idealHeight: 520)
                    .dismissOnSheetRequest { activeSheet = nil }
            case .ephemeralVaults: EphemeralVaultsSheet(wallet: wallet) { activeSheet = nil }
            case .recoveryPhrase(let phrase):
                let words = phrase.split(whereSeparator: \.isWhitespace).map(String.init)
                ShieldedSecretRevealSheet(title: "Recovery phrase", width: 480, maxHeight: 440, secret: phrase, copyLabel: "Copy phrase", copyDisabled: words.isEmpty, onClose: { activeSheet = nil }) {
                    if words.isEmpty {
                        ShieldedWalletProblemText(message: "Recovery phrase could not be loaded. Unlock your wallet and try again.")
                    } else {
                        PhraseGrid(words: words)
                    }
                }
            case .viewingKey(let vk):
                ShieldedSecretRevealSheet(title: "RAILGUN Viewing Key (Read-Only)", width: 520, maxHeight: 380, secret: vk, copyLabel: "Copy viewing key", copyDisabled: vk.isEmpty, onClose: { activeSheet = nil }) {
                    Text("Anyone with this viewing key can inspect your shielded balances and transaction history, but cannot spend funds.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    Text(verbatim: vk).font(.caption.monospaced()).textSelection(.enabled).fixedSize(horizontal: false, vertical: true).privacySensitive().padding(10).frame(maxWidth: .infinity, alignment: .leading).background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                }
            }
        }
    }
    private func vaultForm(isRailgun: Bool) -> some View {
        Form {
            ShieldedNetworkSection(wallet: wallet, networks: mode.networks)
            Section {
                if isRailgun {
                    ShieldedVaultHeroCard(
                        wallet: wallet,
                        opened: opened,
                        onAction: { activeSheet = .action(kind: $0, tokenSymbol: nil, amount: nil) },
                        onOpenPrivacyPools: { onSwitchRail(.privacyPools) },
                        onVerifyPrivacy: { activeSheet = .audit },
                        onOpenAllowances: { activeSheet = .allowances }
                    )
                } else {
                    AdaptiveSplitRow(alignment: .firstTextBaseline, verticalSpacing: 6, minSpacer: 8) {
                        VStack(alignment: .leading, spacing: 2) {
                            HStack(spacing: 8) {
                                Label("Privacy Pools v2 Vault", systemImage: "shield.lefthalf.filled")
                                    .font(.subheadline.weight(.semibold))
                                    .foregroundStyle(.secondary)
                                if !opened.canSend { ShieldedWalletPill(words: "View only", color: .gray) }
                            }
                            Text("Shared local EVM staging vault & Tor transport for Base, Ethereum, and Sepolia.")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    } trailing: {
                        HStack(spacing: 6) {
                            Button("Allowances…") { activeSheet = .allowances }
                                .controlSize(.small)
                                .buttonStyle(.cloakPush)
                                .fixedSize()
                            Button("Privacy Audit…") { activeSheet = .audit }
                                .controlSize(.small)
                                .buttonStyle(.cloakPush)
                                .fixedSize()
                        }
                    }
                    if let hw = wallet.custodyMetadata {
                        ShieldedWalletPill(words: hw.badgeLabel, color: .blue, flexible: true)
                            .tip("\(hw.badgeLabel) — \(ShieldedHardwareDisclosure.summary)")
                    }
                }
                SyncRow(wallet: wallet); ProblemText(wallet: wallet, place: .sync)
                if isRailgun, wallet.network == .testChain, opened.canSend {
                    HStack { Button("Test funds") { wallet.addTestFunds() }.disabled(!wallet.online); if wallet.faucets > 0 { ProgressView().controlSize(.small) } }
                    ProblemText(wallet: wallet, place: .testFunds)
                }
            } footer: { ShieldedWalletOfflineNote(wallet: wallet) }
            Section { ShieldedBn254AdvisoryRow(advisory: wallet.bn254Advisory, isExpanded: $advisoryExpanded) }
            publicBalancesSection
            if isRailgun, opened.canSend { FundedWorkCloudWalletsSection() }
            PrivacyAndNodesSection(wallet: wallet, opened: opened, showRailgunArtifacts: isRailgun, onConfigureNodes: { activeSheet = .nodes })
            Section("Addresses") {
                if isRailgun {
                    responsiveAddressRow("Private address (0zk)", address: opened.privateAddress, copyLabel: "Copy private address")
                    #if CLOAK_SHIELDED_WALLET_DEV || CLOAK_DEV_PRIVATE_FUNDS
                    if let stealth = wallet.stealthAddressInfo { responsiveAddressRow("Stealth address", address: stealth.stealthMetaAddressUri, copyLabel: "Copy stealth address") }
                    #endif
                    if let addr = opened.publicAddress { responsiveAddressRow("Public address", address: addr, copyLabel: "Copy public address") }
                } else {
                    if let addr = opened.publicAddress { responsiveAddressRow("Staging public address", address: addr, copyLabel: "Copy public address") }
                    #if CLOAK_SHIELDED_WALLET_DEV || CLOAK_DEV_PRIVATE_FUNDS
                    if let stealth = wallet.stealthAddressInfo { responsiveAddressRow("Stealth address", address: stealth.stealthMetaAddressUri, copyLabel: "Copy stealth address") }
                    #endif
                }
            }
            vaultRecoverySection(includeViewingKey: isRailgun)
            Section { ForgetButton(wallet: wallet); ProblemText(wallet: wallet, place: .forget) }
        }.formStyle(.grouped).scrollContentBackground(.hidden).contentMargins(.top, 8, for: .scrollContent).task(id: opened.walletID) { await CloakFundedWalletsStore.shared.ensureLocalPersonaAddressesLoaded(); await wallet.loadHardeningMetadataQuietly() }
    }

    @ViewBuilder
    private var publicBalancesSection: some View {
        if opened.canSend, let snap = wallet.snapshot, !snap.publicTokens.isEmpty {
            let shown = Array(snap.publicTokens.prefix(visiblePublicTokens))
            Section("Public Balances") {
                ForEach(shown, id: \.token) { t in
                    let a = ShieldedAmount(units: t.amount, decimals: t.decimals, symbol: t.symbol)
                    LabeledContent(t.symbol) { Text(a.formatted).monospacedDigit().tip(a.isSubMicroDust ? "\(a.entry) \(a.symbol)" : "") }
                }
                if snap.publicTokens.count > visiblePublicTokens {
                    ShieldedShowMoreButton(remaining: snap.publicTokens.count - visiblePublicTokens) {
                        visiblePublicTokens += 25
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func vaultRecoverySection(includeViewingKey: Bool) -> some View {
        Section {
            if termsAcceptedAt != nil { Button("Cloak Private Funds Wallet Beta Terms…") { activeSheet = .terms } }
            TMFlowLayout(spacing: 8, lineSpacing: 8) {
                if opened.canSend {
                    Button(loadingPhrase ? "Waiting for Touch ID…" : "Recovery phrase") {
                        loadingPhrase = true
                        let gen = PrivateFundsLifecycle.shared.sessionGeneration
                        let expectedID = opened.walletID
                        Task {
                            defer { loadingPhrase = false }
                            let loaded = await wallet.recoveryPhrase()
                            guard PrivateFundsLifecycle.shared.sessionGeneration == gen,
                                  case .ready(let cur) = wallet.phase,
                                  cur.walletID == expectedID,
                                  let loaded else { return }
                            activeSheet = .recoveryPhrase(loaded)
                        }
                    }.disabled(loadingPhrase || loadingViewingKey).fixedSize()
                }
                if includeViewingKey {
                    Button(loadingViewingKey ? "Waiting for Touch ID…" : "Export viewing key") {
                        loadingViewingKey = true
                        let gen = PrivateFundsLifecycle.shared.sessionGeneration
                        let expectedID = opened.walletID
                        Task {
                            defer { loadingViewingKey = false }
                            let vk = await wallet.exportViewingKey()
                            guard PrivateFundsLifecycle.shared.sessionGeneration == gen,
                                  case .ready(let cur) = wallet.phase,
                                  cur.walletID == expectedID,
                                  let vk else { return }
                            activeSheet = .viewingKey(vk)
                        }
                    }.disabled(loadingViewingKey || loadingPhrase).fixedSize()
                }
                if loadingPhrase || loadingViewingKey { ProgressView().controlSize(.small) }
            }
            ProblemText(wallet: wallet, place: .recoveryPhrase)
        }
    }

    private func viewOnlyUnavailableForm(feature: String) -> some View {
        Form {
            ShieldedNetworkSection(wallet: wallet, networks: mode.networks)
            Section { VStack(alignment: .leading, spacing: 8) { Label("View-only wallet", systemImage: "eye").font(.headline); Text("\(feature) require spending keys. Add a wallet with a recovery phrase to sign transactions.").font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }.padding(.vertical, 6) }
        }.formStyle(.grouped).scrollContentBackground(.hidden).contentMargins(.top, 8, for: .scrollContent)
    }
    private func baseRailgunUnavailableForm(feature: String) -> some View {
        Form {
            ShieldedNetworkSection(wallet: wallet, networks: mode.networks)
            Section {
                VStack(alignment: .leading, spacing: 10) {
                    Label("\(feature) use RAILGUN", systemImage: "arrow.triangle.branch").font(.headline)
                    Text("RAILGUN has no native pool on Base. Open the Privacy Pools v2 rail for Base, or switch to Ethereum, Arbitrum, or Polygon.").font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    TMFlowLayout(spacing: 8, lineSpacing: 8) {
                        Button("Open Privacy Pools v2") { onSwitchRail(.privacyPools) }.buttonStyle(.cloakProminent).fixedSize()
                        Button("Switch to Ethereum") { wallet.network = .ethereum }.fixedSize()
                    }
                }.padding(.vertical, 6)
            }
        }.formStyle(.grouped).scrollContentBackground(.hidden).contentMargins(.top, 8, for: .scrollContent)
    }
    private func responsiveAddressRow(_ title: String, address: String, copyLabel: String) -> some View {
        AdaptiveSplitRow(verticalSpacing: 4, minSpacer: 8) {
            Text(title).foregroundStyle(.primary)
        } trailing: {
            ShieldedWalletAddress(address: address, copyLabel: copyLabel)
        }
    }
}
private struct ShieldedSecretRevealSheet<Content: View>: View {
    let title: String; let width: CGFloat; let maxHeight: CGFloat
    let secret: String; let copyLabel: String; let copyDisabled: Bool
    let onClose: () -> Void; @ViewBuilder let content: () -> Content
    private func close() { ShieldedWalletClipboard.shared.clearNowIfOwned(); onClose() }
    var body: some View {
        ActionSheetChrome(title: title, width: width, minWidth: 320, onDismissRequest: close) {
            ScrollView {
                VStack(alignment: .leading, spacing: 10) {
                    content()
                    Text("Copied secrets clear automatically after 30 seconds, or immediately when you close this window or sleep your Mac.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }.padding(20)
            }.frame(maxHeight: maxHeight)
        } footer: {
            ShieldedCopyButton(text: secret, sensitive: true, label: copyLabel).disabled(copyDisabled).fixedSize()
            Spacer()
            Button("Done", action: close).keyboardShortcut(.defaultAction).fixedSize()
        }.onDisappear { ShieldedWalletClipboard.shared.clearNowIfOwned() }
    }
}
private struct ShieldedBn254AdvisoryRow: View {
    let advisory: ShieldedBn254Advisory; @Binding var isExpanded: Bool
    var body: some View {
        DisclosureGroup(isExpanded: $isExpanded) {
            VStack(alignment: .leading, spacing: 6) {
                Text(advisory.summary).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                Text(advisory.guidance).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                Text("Migration: \(advisory.migrationStatus)").font(.caption2).foregroundStyle(.tertiary).fixedSize(horizontal: false, vertical: true)
            }.padding(.top, 4)
        } label: {
            HStack(spacing: 8) {
                Image(systemName: "exclamationmark.triangle").foregroundStyle(.orange).accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 1) { Text(advisory.title).font(.callout.weight(.medium)); Text("Dec 6, 2026 EF warning · keep shielded balances modest").font(.caption).foregroundStyle(.secondary) }
            }
        }
    }
}
private struct PrivacyAndNodesSection: View {
    @Bindable var wallet: ShieldedWallet; let opened: ShieldedWalletOpened; var showRailgunArtifacts: Bool = true; let onConfigureNodes: () -> Void; @State private var confirmDisableTor = false
    var body: some View {
        let status = wallet.artifactStatus ?? opened.artifacts
        let useTorBinding = Binding(get: { !wallet.allowDirectWithoutTor }, set: { enableTor in if enableTor { wallet.allowDirectWithoutTor = false } else { confirmDisableTor = true } })
        Section {
            let poiTitle = showRailgunArtifacts ? "Proof of Innocence" : "Association Set"
            let poiNote = showRailgunArtifacts
                ? "Kohaku syncs PPOI Merkle leaves by range (zero blinded-commitment queries). Spend proofs are submitted over an isolated Tor circuit."
                : "Privacy Pools v2 syncs the Association Set in bulk and verifies note membership locally over isolated Tor circuits."
            let poiText = opened.poiPosture == "local-merkle-poi"
                ? "Local Merkle POI"
                : (opened.poiPosture == "privacy-pools-asp-only"
                    ? "Privacy Pools v2 ASP"
                    : ((opened.poiPosture == "test-chain-no-poi" || opened.poiPosture == "disabled-testchain")
                        ? "Test chain (no POI)"
                        : opened.poiPosture))
            LabeledContent(poiTitle) {
                HStack(spacing: 6) {
                    Text(verbatim: poiText)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .help(poiText)
                    InfoButton(poiTitle, note: poiNote)
                }
            }
            if showRailgunArtifacts && wallet.network.hasRailgunPool {
                LabeledContent("Circuit artifacts") {
                    HStack(spacing: 8) {
                        if wallet.prewarming { ProgressView().controlSize(.small); Text(wallet.artifactProgress.map { "\($0.circuit) (\($0.done)/\($0.total))" } ?? "Pre-warming…").font(.caption).monospacedDigit().foregroundStyle(.secondary) }
                        else if status.ready { Text("Ready").foregroundStyle(.secondary) }
                        else { Text("\(status.cachedCircuits.count)/\(status.cachedCircuits.count + status.missingCircuits.count) cached").monospacedDigit().foregroundStyle(.secondary); Button("Pre-warm") { wallet.prewarmArtifacts() }.controlSize(.small).disabled(!wallet.online) }
                    }
                }
                if !status.ready || wallet.prewarming {
                    DownloadSourceLink(url: URL(string: "https://github.com/kassandraoftroy/kohaku-artifacts/tree/98e6a5255ae4a12bcc1fdaa8ba3bfcf2e805166d/artifacts")!)
                }
                ProblemText(wallet: wallet, place: .artifacts)
            }
            LabeledContent("RPC quorum") { HStack(spacing: 8) { Text(opened.rpcQuorumCount >= 2 ? "\(opened.rpcQuorumCount) RPCs" : "Single RPC").monospacedDigit().foregroundStyle(.secondary); Button("Configure…", action: onConfigureNodes).controlSize(.small) } }
            if let sc = wallet.syncCacheStatus {
                LabeledContent("Sync cache v2") {
                    Text(sc.installed ? "Verified · block \((sc.finalizedBlockNumber ?? 0).formatted())" : "Not installed")
                        .font(.caption).monospacedDigit().foregroundStyle(.secondary)
                }
            }
            if wallet.online && !wallet.isTorLocked {
                Toggle("Use Tor for Cloak Private Funds Wallet", isOn: useTorBinding)
                    .alert("Disable Tor for Cloak Private Funds Wallet?", isPresented: $confirmDisableTor) { Button("Disable Tor", role: .destructive) { wallet.allowDirectWithoutTor = true }; Button("Keep Tor On", role: .cancel) {} } message: { Text("Direct clearnet exposes your IP address to RPC and pool endpoints. Only disable Tor for troubleshooting.") }
            }
        } header: { Text("Privacy & Nodes") } footer: {
            Text(wallet.isTorLocked ? "Tor is locked on by your Anon only profile." : ((wallet.allowDirectWithoutTor && wallet.online) ? "Tor is off — direct clearnet exposes your IP address. Turn Tor back on to protect privacy." : "Traffic routes through Tor by default."))
        }
    }
}
private struct EphemeralVaultsSheet: View {
    let wallet: ShieldedWallet; let onClose: () -> Void
    @State private var isSweeping = false
    var body: some View {
        ActionSheetChrome(title: "Ephemeral vaults", width: 580, minWidth: 340, height: 480, onDismissRequest: { if !isSweeping { onClose() } }) {
            ScrollView { ShieldedEphemeralVaultsRecoveryView(wallet: wallet, isSweeping: $isSweeping).padding(20) }
        } footer: {
            if isSweeping {
                ProgressView().controlSize(.small)
                Text("Re-shielding…").font(.caption).foregroundStyle(.secondary).fixedSize()
            }
            Spacer()
            Button("Done") { onClose() }.keyboardShortcut(.defaultAction).disabled(isSweeping).fixedSize()
        }.modalEditingGuard(isSweeping)
    }
}
private struct PrivacyNodesSheet: View {
    private struct Snapshot: Equatable {
        let rpcs, broadcasterURL, broadcasterAddress, fallbacks, contract7702, builderRPC: String
        let requirePrewarmed: Bool
    }
    @Bindable var wallet: ShieldedWallet; @Environment(\.dismiss) private var dismiss
    @State private var rpcsText = ""; @State private var broadcasterURL = ""; @State private var broadcasterAddress = ""; @State private var fallbackBroadcastersText = ""; @State private var contract7702 = ""; @State private var builderRPC = ""; @State private var requirePrewarmed = false; @State private var show7702 = false
    @State private var initialSnapshot: Snapshot?; @State private var validationError: String?

    private var currentSnapshot: Snapshot {
        Snapshot(rpcs: rpcsText, broadcasterURL: broadcasterURL, broadcasterAddress: broadcasterAddress, fallbacks: fallbackBroadcastersText, contract7702: contract7702, builderRPC: builderRPC, requirePrewarmed: requirePrewarmed)
    }
    private var isDirty: Bool { initialSnapshot.map { $0 != currentSnapshot } ?? false }

    var body: some View {
        let isTestChain = wallet.network == .testChain
        FundActionSheet(title: "Privacy & Node Endpoints", primaryTitle: "Save", width: 540, minWidth: 340, minHeight: 440, height: 600, onCancel: { dismiss() }, onPrimary: save) {
            if let validationError { Section { ShieldedWalletProblemText(message: validationError) } }
            Section {
                TextEditor(text: $rpcsText).font(.system(.caption, design: .monospaced)).frame(minHeight: 64)
                Toggle(isOn: $requirePrewarmed) {
                    Text("Require pre-warmed circuits before proving").fixedSize(horizontal: false, vertical: true)
                }
            } header: { Text("\(wallet.network.title) HTTPS RPCs (one per line)") } footer: { Text("Configure 2 or more independent HTTPS RPCs to require quorum agreement on critical chain reads. Leave empty to use the default endpoint.") }
            Section {
                TextField("Broadcaster HTTPS URL", text: $broadcasterURL, prompt: Text("https://…")).monospaced().disabled(isTestChain)
                TextField("Broadcaster 0zk address", text: $broadcasterAddress, prompt: Text("0zk…")).monospaced().disabled(isTestChain)
                if isTestChain {
                    Text("Local Test Chain manages its own local broadcaster automatically.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                VStack(alignment: .leading, spacing: 4) {
                    Text(verbatim: "Fallback broadcasters (optional · https://url | 0zk… per line)").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    TextEditor(text: $fallbackBroadcastersText).font(.system(.caption, design: .monospaced)).frame(minHeight: 52)
                }
            } header: { Text("Pinned Public Broadcaster & Failover") } footer: { Text("Only the primary and fallback broadcaster URLs you pin are allowlisted in the Tor tunnel. On network failure, Cloak checks on-chain nullifiers before automatically failing over with shared-nullifier mutual exclusion.") }
            Section {
                DisclosureGroup("Sponsored EIP-7702 (Experimental)", isExpanded: $show7702) {
                    TextField("RelayAdapt7702 contract", text: $contract7702, prompt: Text("0x…")).monospaced()
                    TextField("Builder RPC HTTPS URL", text: $builderRPC, prompt: Text("https://…")).monospaced()
                }
            }
        }
        .modalEditingGuard(isDirty)
        .onChange(of: currentSnapshot) { validationError = nil }
        .onAppear {
            let snap = Snapshot(
                rpcs: wallet.customRPCsText,
                broadcasterURL: wallet.configuredBroadcasterURL,
                broadcasterAddress: wallet.configuredBroadcasterAddress,
                fallbacks: wallet.configuredFallbackBroadcastersText,
                contract7702: wallet.configured7702Contract,
                builderRPC: wallet.configured7702BuilderRPC,
                requirePrewarmed: wallet.requirePrewarmedArtifacts
            )
            rpcsText = snap.rpcs; broadcasterURL = snap.broadcasterURL; broadcasterAddress = snap.broadcasterAddress
            fallbackBroadcastersText = snap.fallbacks; contract7702 = snap.contract7702; builderRPC = snap.builderRPC
            requirePrewarmed = snap.requirePrewarmed; show7702 = !snap.contract7702.isEmpty || !snap.builderRPC.isEmpty
            initialSnapshot = snap
        }
    }

    private static func isValidHTTPSURL(_ raw: String, allowLocalTestHTTP: Bool = false) -> Bool {
        guard raw.count <= 512, let c = URLComponents(string: raw), let scheme = c.scheme?.lowercased(), let host = c.host, !host.isEmpty else { return false }
        return scheme == "https" || (allowLocalTestHTTP && scheme == "http" && host == "127.0.0.1")
    }

    private static func isValid0zkAddress(_ raw: String) -> Bool {
        raw.hasPrefix("0zk") && raw.count >= 12 && raw.count <= 512 && !raw.contains(where: \.isWhitespace)
    }

    private func save() {
        validationError = nil
        let isTestChain = wallet.network == .testChain
        guard rpcsText.count <= 8192 else { validationError = "Custom RPC list is too long (maximum 8,192 characters)."; return }
        for raw in rpcsText.components(separatedBy: CharacterSet.newlines.union(CharacterSet(charactersIn: ","))) {
            let entry = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !entry.isEmpty else { continue }
            guard Self.isValidHTTPSURL(entry) else {
                validationError = "Invalid RPC URL “\(entry.prefix(60))”. Enter full https:// endpoints, one per line."
                return
            }
        }
        let bURL = broadcasterURL.trimmingCharacters(in: .whitespacesAndNewlines)
        let bAddr = broadcasterAddress.trimmingCharacters(in: .whitespacesAndNewlines)
        if !isTestChain {
            if bURL.isEmpty != bAddr.isEmpty {
                validationError = "Enter both a Broadcaster HTTPS URL and its 0zk address, or leave both empty."; return
            }
            if !bURL.isEmpty {
                guard Self.isValidHTTPSURL(bURL) else { validationError = "Broadcaster URL must be a valid https:// URL (max 512 characters)."; return }
                guard Self.isValid0zkAddress(bAddr) else { validationError = "Broadcaster address must be a valid 0zk… address."; return }
            }
        }
        guard fallbackBroadcastersText.count <= 8192 else { validationError = "Fallback broadcasters list is too long (maximum 8,192 characters)."; return }
        for (idx, raw) in fallbackBroadcastersText.components(separatedBy: .newlines).enumerated() {
            let line = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !line.isEmpty else { continue }
            let parts = line.split(separator: "|", maxSplits: 1).map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            guard parts.count == 2, Self.isValidHTTPSURL(parts[0], allowLocalTestHTTP: isTestChain), Self.isValid0zkAddress(parts[1]) else {
                validationError = "Invalid fallback broadcaster on line \(idx + 1). Use: https://url | 0zk…"
                return
            }
        }
        let rawContract = contract7702.trimmingCharacters(in: .whitespacesAndNewlines)
        var normalizedContract = ""
        if !rawContract.isEmpty {
            switch ShieldedEIP55.validate(rawContract) {
            case .valid(let checksummed): normalizedContract = checksummed
            case .invalidChecksum: validationError = ShieldedWalletProblem.invalidChecksum.message; return
            case .invalidFormat: validationError = "RelayAdapt7702 contract must be a valid 0x Ethereum address."; return
            }
        }
        let bRPC = builderRPC.trimmingCharacters(in: .whitespacesAndNewlines)
        if !bRPC.isEmpty && !Self.isValidHTTPSURL(bRPC) {
            validationError = "Builder RPC must be a valid https:// URL (max 512 characters)."; return
        }
        wallet.updatePrivacyNodes(
            customRPCs: rpcsText,
            broadcasterURL: isTestChain ? nil : bURL,
            broadcasterAddress: isTestChain ? nil : bAddr,
            fallbackBroadcasters: fallbackBroadcastersText,
            contract7702: normalizedContract,
            builderRPC: bRPC,
            requirePrewarmed: requirePrewarmed
        )
        dismiss()
    }
}
private struct PrivateRow: View {
    let token: ShieldedWalletSnapshot.Private
    var body: some View {
        let availAmt = ShieldedAmount(units: token.available, decimals: token.decimals, symbol: "")
        let pendAmt = ShieldedAmount(units: token.pending, decimals: token.decimals, symbol: "")
        AdaptiveSplitRow(verticalSpacing: 3, minSpacer: 8) {
            HStack(spacing: 4) {
                Text(verbatim: availAmt.formatted.trimmingCharacters(in: .whitespaces))
                    .monospacedDigit()
                    .privacySensitive()
                    .fixedSize()
                Text(verbatim: token.symbol)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .help(token.symbol)
            }
        } trailing: {
            if !token.pending.isZero {
                HStack(spacing: 6) {
                    Text(verbatim: pendAmt.formatted.trimmingCharacters(in: .whitespaces))
                        .monospacedDigit()
                        .foregroundStyle(.secondary)
                        .privacySensitive()
                        .fixedSize()
                    ShieldedWalletPill(words: "Pending", color: .orange)
                    InfoButton("Pending", note: "New funds wait for an innocence check before they can be spent.")
                }
            }
        }
    }
}
private struct ShieldedVaultHeroCard: View {
    let wallet: ShieldedWallet
    let opened: ShieldedWalletOpened
    let onAction: (ShieldedWalletAction.Kind) -> Void
    let onOpenPrivacyPools: () -> Void
    let onVerifyPrivacy: () -> Void
    let onOpenAllowances: () -> Void
    @State private var visibleExtraTokens = 25
    var body: some View {
        let artifactReady = (wallet.artifactStatus ?? opened.artifacts).ready
        let hasSpendable = wallet.snapshot?.privateTokens.contains(where: { !$0.available.isZero }) ?? false
        VStack(alignment: .leading, spacing: 14) {
            AdaptiveSplitRow(alignment: .firstTextBaseline, verticalSpacing: 2, minSpacer: 8) {
                HStack(spacing: 8) {
                    Label(wallet.network.hasRailgunPool ? "Shielded Pool" : "Base Shielded Account", systemImage: "lock.shield.fill").font(.subheadline.weight(.semibold)).foregroundStyle(.secondary)
                    if !opened.canSend { ShieldedWalletPill(words: "View only", color: .gray) }
                }
            } trailing: {
                HStack(spacing: 6) {
                    Button("Allowances…", action: onOpenAllowances)
                        .controlSize(.small)
                        .buttonStyle(.cloakPush)
                        .fixedSize()
                    Button("Privacy Audit…", action: onVerifyPrivacy)
                        .controlSize(.small)
                        .buttonStyle(.cloakPush)
                        .fixedSize()
                }
            }
            if !wallet.network.hasRailgunPool {
                Text("RAILGUN has no native pool on Base. Use Privacy Pools v2 for shielded Base ETH and USDC (ppUSDC) over per-tx Tor circuits.").font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                Button { onOpenPrivacyPools() } label: { Label("Open Privacy Pools v2", systemImage: "shield.lefthalf.filled") }.buttonStyle(.cloakProminent).controlSize(.large)
            } else {
                if let snap = wallet.snapshot, let primary = snap.privateTokens.first {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(ShieldedAmount(units: primary.available, decimals: primary.decimals, symbol: primary.symbol).formatted).font(.system(size: 30, weight: .semibold, design: .rounded)).monospacedDigit().lineLimit(1).minimumScaleFactor(0.65).privacySensitive()
                        if !primary.pending.isZero {
                            TMFlowLayout(spacing: 6, lineSpacing: 4) {
                                Text(ShieldedAmount(units: primary.pending, decimals: primary.decimals, symbol: primary.symbol).formatted)
                                    .font(.callout)
                                    .monospacedDigit()
                                    .foregroundStyle(.secondary)
                                    .privacySensitive()
                                ShieldedWalletPill(words: "Pending POI", color: .orange)
                                InfoButton("Pending", note: "New funds wait for an innocence check before they can be spent.")
                            }
                        }
                        let rest = Array(snap.privateTokens.dropFirst())
                        if !rest.isEmpty {
                            let shownRest = Array(rest.prefix(visibleExtraTokens))
                            VStack(alignment: .leading, spacing: 4) {
                                ForEach(shownRest, id: \.token) { PrivateRow(token: $0).font(.callout.weight(.medium)) }
                                if rest.count > visibleExtraTokens {
                                    ShieldedShowMoreButton(remaining: rest.count - visibleExtraTokens) {
                                        visibleExtraTokens += 25
                                    }
                                }
                            }.padding(.top, 2)
                        }
                    }
                } else { Text("Sync to reveal private balances.").font(.title3.weight(.medium)).foregroundStyle(.secondary).padding(.vertical, 4) }
                if opened.canSend {
                    let depBtn = Button { onAction(.deposit) } label: { Label("Deposit", systemImage: "arrow.down.circle.fill") }.buttonStyle(wallet.snapshot != nil ? .cloakProminent : .cloakPush).fixedSize()
                    let sendBtn = Button { onAction(.send) } label: { Label("Send", systemImage: "paperplane.fill") }.buttonStyle(.cloakPush).fixedSize().disabled(!hasSpendable).tip(hasSpendable ? "" : "Sync and hold a spendable shielded balance first.")
                    let wdBtn = Button { onAction(.withdraw) } label: { Label("Withdraw", systemImage: "arrow.up.circle") }.buttonStyle(.cloakPush).fixedSize().disabled(!hasSpendable).tip(hasSpendable ? "" : "Sync and hold a spendable shielded balance first.")
                    TMFlowLayout(spacing: 10, lineSpacing: 8) {
                        depBtn; sendBtn; wdBtn
                    }
                    .controlSize(.large)
                    .disabled(!wallet.online)
                }
            }
            if (!artifactReady && wallet.network.hasRailgunPool) || wallet.custodyMetadata != nil {
                TMFlowLayout(spacing: 6, lineSpacing: 6) {
                    if !artifactReady && wallet.network.hasRailgunPool { ShieldedWalletPill(words: "Artifacts pending", color: .secondary, flexible: true) }
                    if let hw = wallet.custodyMetadata { ShieldedWalletPill(words: hw.badgeLabel, color: .blue, flexible: true).tip("\(hw.badgeLabel) — \(ShieldedHardwareDisclosure.summary)") }
                }.padding(.top, 2)
            }
        }.padding(.vertical, 6)
    }
}
private struct SyncRow: View {
    let wallet: ShieldedWallet
    private var hasPausedCheckpoint: Bool { guard wallet.syncedCheckpointBlock > 0 else { return false }; guard let snap = wallet.snapshot, !snap.privateTokens.isEmpty else { return true }; return wallet.syncedCheckpointBlock > snap.block }
    private var validSavedAt: Date? {
        guard let d = wallet.savedAt, d.timeIntervalSince1970 > 0 else { return nil }
        return d
    }
    var body: some View {
        AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, minSpacer: 8, trailingWrap: .trailing) {
            TimelineView(.everyMinute) { _ in
                Text(status)
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        } trailing: {
            HStack(spacing: 8) {
                if wallet.syncs > 0 { ProgressView().controlSize(.small); Button("Cancel") { wallet.endSession(); wallet.reopen() }.fixedSize() }
                if wallet.snapshot == nil && wallet.syncs == 0 { Button(hasPausedCheckpoint ? "Resume" : "Sync") { wallet.sync() }.buttonStyle(.cloakProminent).disabled(!wallet.online).fixedSize() }
                else { Button(hasPausedCheckpoint ? "Resume" : "Sync") { wallet.sync() }.disabled(!wallet.online || wallet.syncs > 0).fixedSize() }
            }
        }
    }
    private var status: String {
        if wallet.syncs > 0 { return wallet.syncProgress.map { "Block \($0.block.formatted()) of \($0.target.formatted())" } ?? "Syncing…" }
        if hasPausedCheckpoint { let b = "Paused at block \(wallet.syncedCheckpointBlock.formatted())"; return validSavedAt.map { "\(b) · \(CloakDateFormat.relative($0))" } ?? b }
        guard let snap = wallet.snapshot else { return "Not synced yet" }
        let block = "Block \(snap.block.formatted())"; return validSavedAt.map { "\(block) · \(CloakDateFormat.relative($0))" } ?? block
    }
}
private struct ForgetButton: View {
    let wallet: ShieldedWallet; @State private var asking = false
    var body: some View {
        Button(role: .destructive) { asking = true } label: { Text("Forget wallet").foregroundStyle(.red) }
            .alert("Forget this wallet?", isPresented: $asking) { Button("Forget wallet", role: .destructive) { wallet.forget() }; Button("Cancel", role: .cancel) {} } message: { Text("You’ll need its recovery phrase or viewing key to add it again.") }
    }
}
private struct CreateWallet: View {
    let wallet: ShieldedWallet; let finish: () -> Void
    @State private var phrase: String?; @State private var revealed = false; @State private var problem: String?; @State private var saved = false; @State private var attempt = 0
    var body: some View {
        Form {
            Section("Recovery phrase") {
                if let phrase {
                    if revealed {
                        PhraseGrid(words: phrase.split(whereSeparator: \.isWhitespace).map(String.init))
                        HStack(alignment: .top) { Text("Write these 12 words down. Anyone who has them can spend from this wallet, and nothing can recover them.").fixedSize(horizontal: false, vertical: true); Spacer(); ShieldedCopyButton(text: phrase, sensitive: true, label: "Copy") }
                        Toggle("I saved them", isOn: $saved).toggleStyle(.checkbox)
                    } else {
                        VStack(alignment: .leading, spacing: 10) { Text("Your 12-word recovery phrase is hidden until you reveal it. Make sure nobody can see your screen.").foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true); Button("Reveal recovery phrase") { revealed = true }.buttonStyle(.cloakProminent) }.padding(.vertical, 6)
                    }
                } else if problem == nil { ProgressView().frame(maxWidth: .infinity) }
                if let problem { ShieldedWalletProblemText(message: problem); if phrase == nil { Button("Try again") { attempt += 1 } } }
            }
            Section {
                HStack {
                    Spacer(); Button("Cancel") { ShieldedWalletClipboard.shared.clearNowIfOwned(); finish() }.keyboardShortcut(.cancelAction)
                    Button("Continue") { guard let phrase else { return }; do { try wallet.create(phrase: phrase); ShieldedWalletClipboard.shared.clearNowIfOwned(); finish() } catch { problem = ShieldedWallet.message(for: error) } }.buttonStyle(.cloakProminent).keyboardShortcut(.defaultAction).disabled(phrase == nil || !revealed || !saved)
                }
            }
        }.formStyle(.grouped).scrollContentBackground(.hidden).contentMargins(.top, 8, for: .scrollContent)
        .modalEditingGuard(phrase != nil)
        .onDisappear { ShieldedWalletClipboard.shared.clearNowIfOwned() }
        .task(id: attempt) { problem = nil; do { phrase = try await wallet.newPhrase() } catch { problem = ShieldedWallet.message(for: error) } }
    }
}
private struct AddWallet: View {
    let wallet: ShieldedWallet; @Environment(\.dismiss) private var dismiss
    @State private var kind = Kind.phrase; @State private var secret = ""; @State private var problem: String?; @State private var adding = false
    private enum Kind { case phrase, viewingKey }
    var body: some View {
        ActionSheetChrome(title: "Add wallet", width: 440, minWidth: 320, onDismissRequest: { if !adding { dismiss() } }) {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    Picker("Kind", selection: $kind) { Text("Phrase").tag(Kind.phrase); Text("Viewing key").tag(Kind.viewingKey) }.pickerStyle(.segmented).labelsHidden().disabled(adding)
                    VStack(alignment: .leading, spacing: 4) {
                        Text(kind == .phrase ? "12-word recovery phrase" : "Viewing key (read-only)").font(.caption).foregroundStyle(.secondary)
                        SecureField("", text: $secret, prompt: Text(kind == .phrase ? "word1 word2 …" : "0zk…"))
                            .labelsHidden().textFieldStyle(.roundedBorder)
                            .font(kind == .viewingKey ? .system(.body, design: .monospaced) : .body)
                            .privacySensitive().disabled(adding)
                            .accessibilityLabel(kind == .phrase ? "12-word recovery phrase" : "Viewing key")
                    }
                    if let problem { ShieldedWalletProblemText(message: problem) }
                }.padding(20)
            }.frame(maxHeight: 380)
        } footer: {
            if adding { ProgressView().controlSize(.small) }; Spacer()
            Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction).disabled(adding).fixedSize()
            Button("Add", action: add).buttonStyle(.cloakProminent).keyboardShortcut(.defaultAction)
                .disabled(secret.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || adding).fixedSize()
        }
        .modalEditingGuard(adding || !secret.isEmpty)
        .onDisappear { secret = "" }
        .onChange(of: kind) {
            secret = ""
            problem = nil
        }
    }
    private func add() {
        let entry: ShieldedWalletSecret = kind == .phrase ? .phrase(secret.lowercased().split(whereSeparator: \.isWhitespace).joined(separator: " ")) : .viewingKey(secret.trimmingCharacters(in: .whitespacesAndNewlines))
        problem = nil; adding = true; Task { defer { adding = false }; do { try await wallet.add(entry); dismiss() } catch { problem = ShieldedWallet.message(for: error) } }
    }
}
private struct ProblemText: View { let wallet: ShieldedWallet; let place: ShieldedWallet.Place; var body: some View { if let p = wallet.problem, p.place == place { ShieldedWalletProblemText(message: p.message) } } }
struct ShieldedWalletOfflineNote: View { let wallet: ShieldedWallet; var body: some View { if !wallet.online { Text("Local only blocks all network access. Choose Anon only (Tor) or All modes in Settings to sync.").fixedSize(horizontal: false, vertical: true) } } }
struct ShieldedWalletProblemText: View {
    let message: String; @State private var showDetails = false
    private var isLong: Bool { message.count > 140 || message.contains("\n") }
    private var summaryLine: String { let first = message.split(whereSeparator: \.isNewline).first.map(String.init) ?? message; return first.count <= 140 ? first : String(first.prefix(137)).trimmingCharacters(in: .whitespacesAndNewlines) + "…" }
    var body: some View {
        if isLong {
            VStack(alignment: .leading, spacing: 6) {
                Label { Text(verbatim: summaryLine) } icon: { Image(systemName: "exclamationmark.circle.fill") }.font(.callout).foregroundStyle(.red).lineLimit(2).fixedSize(horizontal: false, vertical: true)
                DisclosureHeader("Technical details", isExpanded: $showDetails, secondaryTitle: true)
                if showDetails {
                    VStack(alignment: .leading, spacing: 6) {
                        ScrollView { Text(verbatim: message).font(.caption.monospaced()).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading) }.frame(maxHeight: 110)
                        HStack { Spacer(); ShieldedCopyButton(text: message, sensitive: false, label: "Copy details") }
                    }.padding(8).background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                }
            }
        } else { Label { Text(verbatim: message) } icon: { Image(systemName: "exclamationmark.circle.fill") }.font(.callout).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true) }
    }
}
struct ShieldedWalletPill: View {
    let words: String; let color: Color; var flexible = false; @Environment(\.colorScheme) private var scheme
    static var testFunds: Self { Self(words: "Test funds", color: .purple) }
    private var ink: Color { (color == .secondary || color == .gray) ? .secondary : (scheme == .dark ? color.mix(with: .white, by: 0.25) : color.mix(with: .black, by: 0.38)) }
    var body: some View { Text(verbatim: words).font(.caption2.weight(.semibold)).lineLimit(1).truncationMode(.tail).foregroundStyle(ink).padding(.horizontal, 7).padding(.vertical, 2).background(color.opacity(scheme == .dark ? 0.22 : 0.14), in: Capsule()).fixedSize(horizontal: !flexible, vertical: true).help(words) }
}
struct ShieldedCopyButton: View {
    let text: String; var sensitive = false; var label: String? = nil; var accessibilityCopyLabel: String? = nil
    @State private var copied = false
    @State private var resetTask: Task<Void, Never>?
    var body: some View {
        Button {
            ShieldedWalletClipboard.shared.copy(text, sensitive: sensitive)
            copied = true
            resetTask?.cancel()
            resetTask = Task {
                try? await Task.sleep(for: .seconds(2))
                guard !Task.isCancelled else { return }
                copied = false
            }
        } label: {
            if let label { Label(copied ? (sensitive ? "Copied · 30s" : "Copied") : label, systemImage: copied ? "checkmark" : "doc.on.doc") } else { Image(systemName: copied ? "checkmark" : "doc.on.doc") }
        }
        .controlSize(.small)
        .accessibilityLabel(accessibilityCopyLabel ?? label ?? "Copy")
        .help(sensitive ? "Copy (this Mac only · clears automatically after 30s)" : "Copy (this Mac only)")
        .onDisappear { resetTask?.cancel(); resetTask = nil }
    }
}
struct ShieldedShowMoreButton: View {
    let remaining: Int
    var step: Int = 25
    let action: () -> Void

    var body: some View {
        Button("Show \(step) more (\(remaining.formatted()) remaining)", action: action)
            .controlSize(.small)
            .buttonStyle(.cloakPush)
    }
}

struct ShieldedWalletAddress: View {
    let address: String; var sensitive = true; var wrappedFull = false; var copyLabel: String? = nil
    var body: some View {
        if wrappedFull {
            HStack(alignment: .top, spacing: 6) { Text(verbatim: address).font(.caption.monospaced()).textSelection(.enabled).multilineTextAlignment(.trailing).fixedSize(horizontal: false, vertical: true).privacySensitive(sensitive); ShieldedCopyButton(text: address, sensitive: sensitive, accessibilityCopyLabel: copyLabel).buttonStyle(.borderless) }
        } else {
            HStack(spacing: 4) { Text(verbatim: Self.short(address)).monospaced().lineLimit(1).tip(address).privacySensitive(sensitive); ShieldedCopyButton(text: address, sensitive: sensitive, accessibilityCopyLabel: copyLabel).buttonStyle(.borderless) }
        }
    }
    static func short(_ v: String) -> String {
        let pre = v.hasPrefix("st:") ? (v.range(of: ":0x").map { String(v[..<$0.upperBound]) } ?? "") : (v.hasPrefix("0zk") ? "0zk" : (v.hasPrefix("0x") ? "0x" : ""))
        let rest = v.dropFirst(pre.count); return rest.count > 8 ? "\(pre)\(rest.prefix(4))..\(rest.suffix(4))" : v
    }
}

#if DEBUG || CLOAK_SHIELDED_WALLET_DEV
extension ShieldedWalletView {
    #if CLOAK_DEV_PRIVATE_FUNDS
    static func breakUIOverview(searchQuery: String = "") -> AnyView {
        AnyView(PrivateFundsOverviewView(onSelect: { _ in }, onExternalURL: { _ in }, initialSearchQuery: searchQuery))
    }
    static func breakUIDevShell(rail: PrivateFundsRail, wallet: ShieldedWallet? = nil) -> AnyView {
        AnyView(
            GeometryReader { geo in
                let showSidebar = geo.size.width >= 900
                HStack(spacing: 0) {
                    if showSidebar {
                        PrivateFundsSidebar(selection: .constant(rail))
                            .frame(width: 196)
                            .background(.bar)
                        Divider()
                    }
                    VStack(spacing: 0) {
                        if rail == .overview {
                            PrivateFundsOverviewView(onSelect: { _ in }, onExternalURL: { _ in })
                        } else if rail == .privacyPools, let wallet {
                            WalletScreens(previewWallet: wallet, mode: .privacyPools, initialTab: .privacyPools)
                        } else if rail == .railgun, let wallet {
                            WalletScreens(previewWallet: wallet, mode: .railgun, initialTab: .overview)
                        } else if rail == .pqaiEthereum {
                            PqaiEthereumView(onSelectRail: { _ in }, onExternalURL: nil)
                        }
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
        )
    }
    #endif
    static func breakUIPrivacyPools(wallet: ShieldedWallet, tab: Int) -> AnyView {
        let t: ShieldedWalletTab = tab == 1 ? .fundAI : (tab == 2 ? .walletAndNodes : .privacyPools)
        return AnyView(WalletScreens(previewWallet: wallet, mode: .privacyPools, initialTab: t))
    }
    static func breakUIRailgun(wallet: ShieldedWallet, tab: Int) -> AnyView {
        let t: ShieldedWalletTab = tab == 1 ? .poolAndNotes : (tab == 2 ? .swap : (tab == 3 ? .fundAI : .overview))
        return AnyView(WalletScreens(previewWallet: wallet, mode: .railgun, initialTab: t))
    }
}
#endif
