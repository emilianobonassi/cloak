import AppKit
import CoreImage
import SwiftUI

/// Live icon renderer for Dynamic (macOS Tahoe native), Classic, Stealth (monochrome), and Obsidian app icons.
@MainActor
enum CloakAppIconRenderer {
    private static let ciContext = CIContext(options: [.useSoftwareRenderer: false])
    private static var cache: [CloakAppIconStyle: NSImage] = [:]

    private static var baseIcon: NSImage {
        if let named = Bundle.main.infoDictionary?["CFBundleIconFile"] as? String,
           let img = Bundle.main.image(forResource: named) { return img }
        if let img = NSImage(named: NSImage.applicationIconName) { return img }
        return NSApp?.applicationIconImage ?? NSImage(size: NSSize(width: 128, height: 128))
    }

    static func previewImage(for style: CloakAppIconStyle) -> NSImage {
        if let cached = cache[style] { return cached }
        let base = baseIcon
        let rendered: NSImage = switch style {
        case .dynamic, .classic: base
        case .stealth: filter(base, saturation: 0.0, brightness: 0.02, contrast: 1.12) ?? base
        case .obsidian: filter(base, saturation: 0.14, brightness: -0.22, contrast: 1.28) ?? base
        }
        cache[style] = rendered
        return rendered
    }

    static func apply(style: CloakAppIconStyle) {
        guard let app = NSApp else { return }
        switch style {
        case .dynamic: app.applicationIconImage = nil
        case .classic, .stealth, .obsidian: app.applicationIconImage = previewImage(for: style)
        }
    }

    private static func filter(_ image: NSImage, saturation: Double, brightness: Double, contrast: Double) -> NSImage? {
        guard let tiff = image.tiffRepresentation, let ci = CIImage(data: tiff),
              let f = CIFilter(name: "CIColorControls") else { return nil }
        f.setValue(ci, forKey: kCIInputImageKey)
        f.setValue(saturation, forKey: kCIInputSaturationKey)
        f.setValue(brightness, forKey: kCIInputBrightnessKey)
        f.setValue(contrast, forKey: kCIInputContrastKey)
        guard let out = f.outputImage, let cg = ciContext.createCGImage(out, from: ci.extent) else { return nil }
        return NSImage(cgImage: cg, size: image.size)
    }
}

extension CloakSurfaceTheme {
    func canvasColor(for scheme: ColorScheme) -> Color {
        let rgb = scheme == .dark ? darkDefaultCanvas : previewCanvas
        return Color(red: rgb.r, green: rgb.g, blue: rgb.b)
    }
    var accentColor: Color { Color(red: accentRGB.r, green: accentRGB.g, blue: accentRGB.b) }
    var dotPalette: [Color] {
        switch self {
        case .neutral: [.primary.opacity(0.6), .red, .orange, .yellow, .green, .blue, .purple, .gray]
        case .warmPaper: [.brown, .red, .orange, .yellow, .green, .teal, .indigo, .gray]
        case .coastalLinen: [.teal, .blue, .cyan, .mint, .indigo, .orange, .pink, .gray]
        case .highContrast: [.primary, .blue, .green, .orange, .red, .purple, .teal, .secondary]
        case .abyssalSlate: [.mint, .teal, .cyan, .blue, .indigo, .purple, .orange, .gray]
        case .warmCharcoal: [.orange, .yellow, .red, .brown, .mint, .teal, .purple, .gray]
        case .oledMidnight: [.blue, .cyan, .purple, .pink, .green, .orange, .yellow, .gray]
        }
    }
}

/// Applies the chosen Light/Dark surface theme, Classic vs Glass chrome, and optional accent tinting.
struct CloakThemeSurfaceModifier: ViewModifier {
    var settings: AppSettings = .standard
    @Environment(\.colorScheme) private var colorScheme

    func body(content: Content) -> some View {
        let active = colorScheme == .dark ? settings.darkTheme : settings.lightTheme
        let tintedAccent: Color? = (settings.tintWithTheme && active != .neutral) ? active.accentColor : nil
        let showOpaqueCanvas = settings.interfaceStyle == .classic || active != .neutral
        content
            .background {
                if showOpaqueCanvas {
                    active.canvasColor(for: colorScheme)
                        .opacity(settings.interfaceStyle == .classic ? 1.0 : (colorScheme == .dark ? 0.55 : 0.45))
                        .ignoresSafeArea()
                }
            }
            .tint(tintedAccent)
    }
}

extension View {
    func cloakThemeSurface(_ settings: AppSettings = .standard) -> some View { modifier(CloakThemeSurfaceModifier(settings: settings)) }

    @ViewBuilder func scrollEdgeEffectStyleSoftIfAvailable() -> some View {
        if #available(macOS 26.0, *) { self.scrollEdgeEffectStyle(.soft, for: .all) } else { self }
    }
}

/// System Settings / Rex-style colored rounded-square sidebar icon.
struct RexSquircleIcon: View {
    let symbol: String; let topColor: Color; let bottomColor: Color; var size: CGFloat = 22
    init(_ symbol: String, _ top: Color, _ bottom: Color? = nil, size: CGFloat = 22) {
        self.symbol = symbol; self.topColor = top; self.bottomColor = bottom ?? top.opacity(0.78); self.size = size
    }
    var body: some View {
        RoundedRectangle(cornerRadius: size * 0.27, style: .continuous)
            .fill(LinearGradient(colors: [topColor, bottomColor], startPoint: .top, endPoint: .bottom))
            .overlay(RoundedRectangle(cornerRadius: size * 0.27, style: .continuous).strokeBorder(Color.white.opacity(0.18), lineWidth: 0.5))
            .overlay(Image(systemName: symbol).font(.system(size: size * 0.54, weight: .semibold)).foregroundStyle(.white))
            .frame(width: size, height: size).accessibilityHidden(true)
    }
}

/// Rex-style centered empty-state card with optional trailing capsule CTA directly below.
struct RexEmptyStateCard: View {
    let symbol: String; let title: String; let message: String
    var actionTitle: String? = nil; var actionDisabled = false; var action: (() -> Void)? = nil

    var body: some View {
        VStack(alignment: .trailing, spacing: 10) {
            VStack(spacing: 8) {
                Image(systemName: symbol).font(.system(size: 32, weight: .light)).foregroundStyle(.secondary.opacity(0.75)).accessibilityHidden(true)
                Text(title).font(.headline)
                Text(message).font(.callout).foregroundStyle(.secondary).multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true).frame(maxWidth: 340)
            }
            .frame(maxWidth: .infinity).padding(.vertical, 26).padding(.horizontal, 16)
            .background(Color.primary.opacity(0.045), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75))
            if let actionTitle, let action {
                Button(actionTitle, action: action).controlSize(.regular).buttonStyle(.bordered).clipShape(Capsule()).disabled(actionDisabled)
            }
        }
    }
}

/// Search index across Settings panes and Cloud, Work, and Private Funds integrations.
struct SettingsSearchEntry: Identifiable, Hashable {
    enum Destination: Hashable {
        case general(SettingsView.GeneralSubTab)
        case localSwarm
        case cloud(SettingsView.CloudProviderTab)
        case work(LocalWorkTab)
        case privateFunds(PrivateFundsRail?, ShieldedWalletTab? = nil)

        var sectionTitle: String {
            switch self {
            case .general(let tab): tab.title
            case .localSwarm: "Local · Swarm"
            case .cloud: "Cloud AI"
            case .work: "Work"
            case .privateFunds(let rail, _): rail.map { "Private · \($0.rawValue)" } ?? "Private Funds"
            }
        }
        var symbol: String {
            switch self {
            case .general(let tab): tab.symbol
            case .localSwarm: "network"
            case .cloud(let provider): provider.symbol
            case .work(let tab): tab.button.symbol
            case .privateFunds: "lock.shield.fill"
            }
        }
        var iconColors: (Color, Color) {
            switch self {
            case .general(let tab): tab.iconColors
            case .localSwarm: (.teal, .blue)
            case .cloud: (.blue, .indigo)
            case .work: (.orange, .pink)
            case .privateFunds: (.purple, .indigo)
            }
        }
    }

    let id: String
    let title: String
    let subtitle: String
    let destination: Destination
    let keywords: [String]

    init(id: String, title: String, subtitle: String, tab: SettingsView.GeneralSubTab, keywords: [String]) {
        self.id = id
        self.title = title
        self.subtitle = subtitle
        self.destination = .general(tab)
        self.keywords = keywords
    }

    init(id: String, title: String, subtitle: String, destination: Destination, keywords: [String]) {
        self.id = id
        self.title = title
        self.subtitle = subtitle
        self.destination = destination
        self.keywords = keywords
    }

    func matches(_ query: String) -> Bool {
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !q.isEmpty else { return true }
        return title.lowercased().contains(q)
            || subtitle.lowercased().contains(q)
            || destination.sectionTitle.lowercased().contains(q)
            || keywords.contains { $0.contains(q) }
    }
}

enum SettingsSearchIndex {
    private static let settingsEntries: [SettingsSearchEntry] = [
        .init(id: "upd", title: "Software Updates & Channel", subtitle: "Check for signed updates, auto-check, and Stable/Beta channel", tab: .preferences, keywords: ["sparkle", "beta", "stable", "version", "update"]),
        .init(id: "conn", title: "Connections (Security Profile) & Tor", subtitle: "Switch between Local only, Anon only, and All modes or start/stop Tor", tab: .preferences, keywords: ["tor", "onion", "start tor", "stop tor", "local", "anon", "cloud", "profile", "security"]),
        .init(id: "fw", title: "Firewall Preset", subtitle: "Standard, Strict, or Custom disclosure rules for connected apps", tab: .preferences, keywords: ["secrets", "pii", "mask", "rules", "tripwire"]),
        .init(id: "label", title: "Device Label", subtitle: "Name this Mac for Companion pairing, Darkbloom, and Taskmarket", tab: .preferences, keywords: ["client", "hostname", "device", "name", "companion"]),
        .init(id: "remctl", title: "Remote Control", subtitle: "Allow paired phones and external links to run actions in Cloak", tab: .preferences, keywords: ["phone", "handoff", "kill switch", "external", "remote"]),
        .init(id: "icon", title: "App Icon & Dock Visibility", subtitle: "Pick Dynamic/Alternate icons and Dock or Menu Bar visibility", tab: .preferences, keywords: ["dock", "menu bar", "stealth", "obsidian", "icon"]),
        .init(id: "login", title: "Launch at Login & Chat History", subtitle: "Start Cloak on login and choose whether chats save on disk", tab: .preferences, keywords: ["startup", "ephemeral", "history", "save"]),
        .init(id: "voice", title: "Offline Voice & Read Aloud", subtitle: "Speak replies aloud and manage offline Kokoro voice downloads", tab: .preferences, keywords: ["tts", "speech", "audio", "kokoro"]),
        .init(id: "regents", title: "Regents Account", subtitle: "Sign in to sync Regents account features", tab: .preferences, keywords: ["account", "login", "sync"]),
        .init(id: "rhost", title: "Remote Hosts", subtitle: "Check HTTP or HTTPS hosts or copy an SSH tunnel command", tab: .remoteHosts, keywords: ["ollama", "lan", "tailscale", "ssh", "server", "studio"]),
        .init(id: "otherdev", title: "Use Cloak on Other Devices", subtitle: "Install iOS/Android Companion or Mac, Linux, and Windows builds", tab: .remoteHosts, keywords: ["ios", "android", "iphone", "linux", "windows", "companion", "qr"]),
        .init(id: "appear", title: "Appearance (Auto / Light / Dark)", subtitle: "Override system light or dark appearance for Cloak", tab: .interface, keywords: ["dark mode", "light mode", "color scheme"]),
        .init(id: "glass", title: "Interface Style (Classic / Glass)", subtitle: "Choose crisp opaque Classic surfaces or Tahoe Liquid Glass", tab: .interface, keywords: ["liquid glass", "translucency", "material", "classic"]),
        .init(id: "rail", title: "Sidebar Behavior & Customize Tabs", subtitle: "Auto-collapse on narrow windows and hide unused spheres", tab: .interface, keywords: ["tabs", "rail", "hide", "private", "work", "narrow"]),
        .init(id: "density", title: "Pane Style (Comfortable / Compact)", subtitle: "Tighten chat and list spacing for split-screen coding", tab: .interface, keywords: ["compact", "comfortable", "spacing", "density"]),
        .init(id: "themes", title: "Light & Dark Surface Themes", subtitle: "Curated reading palettes with independent Light/Dark picks", tab: .themes, keywords: ["palette", "warm paper", "oled", "slate", "tint", "theme"]),
        .init(id: "quickbar", title: "Quick Bar & Command Wheel Shortcuts", subtitle: "Global hotkeys, navigation ⌘⌥1–7, and macOS Services", tab: .shortcuts, keywords: ["hotkey", "keyboard", "radial", "services", "command wheel"]),
        .init(id: "notif", title: "Notification Categories & Sound", subtitle: "Per-category alerts for security, downloads, replies, and Work", tab: .notifications, keywords: ["alerts", "sound", "tripwire", "downloads", "taskmarket", "bell"]),
        .init(id: "status", title: "Status & Proofs", subtitle: "Live Tor circuits, model status, receipts, and cryptographic proofs", tab: .status, keywords: ["tor", "proof", "health", "attestation", "receipts"]),
        .init(id: "cover", title: "Cover Traffic", subtitle: "Background Tor cover fetches to blur prompt timing", tab: .advanced, keywords: ["tor", "decoy", "timing", "privacy"]),
        .init(id: "mem", title: "Free Memory & Encrypted KV Cache", subtitle: "Auto-unload idle models and control encrypted prefix cache", tab: .advanced, keywords: ["ram", "unload", "kv", "cache", "shred", "near", "venice"]),
        .init(id: "restore", title: "Restore Defaults", subtitle: "Reset preferences without touching wallets, keys, or models", tab: .advanced, keywords: ["reset", "factory", "defaults"]),
        .init(id: "port", title: "Incognito Port", subtitle: "Configure localhost port for connected coding agents", tab: .developer, keywords: ["8742", "localhost", "proxy", "api", "incognito"]),
        .init(id: "logs", title: "Launch Commands & Session Log", subtitle: "Inspect spawned subprocess commands and redacted OSLog output", tab: .developer, keywords: ["oslog", "debug", "diagnostics", "commands", "log"]),
        .init(id: "fb", title: "Send Feedback & Bug Report", subtitle: "Share diagnostics or report an issue", tab: .feedback, keywords: ["bug", "report", "support"]),
    ]

    private static let integrationEntries: [SettingsSearchEntry] = {
        let cloud = SettingsView.CloudProviderTab.allProviders.map { provider in
            SettingsSearchEntry(
                id: "cloud.\(provider.rawValue)",
                title: provider.title,
                subtitle: "Configure \(provider.title) credentials, models, and privacy settings in Cloud AI",
                destination: .cloud(provider),
                keywords: ["cloud", "provider", "api", "key", provider.taxonomyID, provider.title.lowercased()]
            )
        }
        let work = LocalWorkTab.integrations.map { tab in
            SettingsSearchEntry(
                id: "work.\(tab.rawValue)",
                title: tab.rawValue,
                subtitle: tab.subtitle,
                destination: .work(tab),
                keywords: tab.searchKeywords + ["work", tab.category.rawValue.lowercased()]
            )
        }
        let cloudExtras: [SettingsSearchEntry] = [
            .init(id: "cloud.dstack", title: "Dstack Hardware Enclaves", subtitle: "Verify NEAR AI and Phala Intel TDX gateway attestation and signed receipts", destination: .cloud(.phala), keywords: ["dstack", "tdx", "tee", "enclave", "attestation", "phala", "near", "hardware"]),
            .init(id: "cloud.trace_commons", title: "Trace Commons (Local Export)", subtitle: "Opt-in local Letta Trajectory v1 JSON export for NEAR AI Gateway", destination: .cloud(.near), keywords: ["trace", "commons", "letta", "trajectory", "export", "near", "gateway"]),
            .init(id: "cloud.circle_arc", title: "Circle · Arc, Gateway & CCTP V2", subtitle: "Arc USDC wallet, Circle Gateway fast bridge, and CCTP V2 burn-and-mint to Base", destination: .cloud(.wallets), keywords: ["circle", "arc", "gateway", "cctp", "usdc", "bridge", "base"]),
            .init(id: "cloud.relay_bridge", title: "Relay Cross-Rail Bridge", subtitle: "Bridge between Arc USDC, Venice Base USDC, Boundless Tempo USDC.e, and Ethereum ETH", destination: .cloud(.wallets), keywords: ["relay", "bridge", "arc", "base", "tempo", "mpp", "x402", "permit2", "usdc"]),
        ]
        let privateFundsBase: [SettingsSearchEntry] = [
            .init(id: "priv.ppv2", title: "Privacy Pools v2", subtitle: "Association-set ZK shielding and withdrawals over Tor in Private Funds", destination: .privateFunds(.privacyPools, .privacyPools), keywords: ["privacy pools", "ppv2", "0xbow", "eth", "base", "shield", "asp", "tor"]),
            .init(id: "priv.railgun", title: "RAILGUN Shielded Wallet (Kohaku)", subtitle: "Private ERC-20 and ETH balances with local Kohaku ZK proving in Private Funds", destination: .privateFunds(.railgun, .overview), keywords: ["railgun", "kohaku", "0zk", "erc20", "private", "shield"]),
            .init(id: "priv.zcash", title: "Zcash Shielded (Orchard)", subtitle: "Orchard shielded ZEC wallet over Tor in Private Funds", destination: .privateFunds(.zcash), keywords: ["zcash", "zec", "orchard", "shielded"]),
            .init(id: "priv.hardware", title: "Ledger & Trezor Hardware Custody", subtitle: "USB-only hardware-derived shielded wallet custody and firmware gates", destination: .privateFunds(nil), keywords: ["ledger", "trezor", "hardware", "usb", "hid", "custody"]),
            .init(id: "priv.chainlink", title: "Chainlink Price Oracles", subtitle: "On-chain quorum ETH/USD and USDC/USD sanity checks for private swaps and broadcaster fees", destination: .privateFunds(.railgun), keywords: ["chainlink", "oracle", "feed", "price", "quorum"]),
            .init(id: "priv.ens", title: "ENS (.eth over Tor)", subtitle: "Mainnet ENS and CCIP-Read name resolution strictly over isolated Tor in Private Funds", destination: .privateFunds(nil), keywords: ["ens", ".eth", "ccip", "naming", "tor", "base"]),
            .init(id: "priv.cow", title: "CoW Protocol (Private Swaps)", subtitle: "Same-chain RAILGUN swap quotes over Tor with Chainlink oracle checks (mainnet preview-only)", destination: .privateFunds(.railgun, .swap), keywords: ["cow", "cowswap", "swap", "eip712", "mev", "private", "chainlink"]),
            .init(id: "priv.across", title: "Across Protocol (Cross-Chain Swaps)", subtitle: "Cross-chain Across v3 bridge quotes in RAILGUN wallet over Tor (mainnet preview-only)", destination: .privateFunds(.railgun, .swap), keywords: ["across", "bridge", "spokepool", "cross-chain", "private", "swap"]),
        ]
        var privateFunds = privateFundsBase
        #if CLOAK_SHIELDED_WALLET_DEV || CLOAK_DEV_PRIVATE_FUNDS
        privateFunds.append(
            .init(id: "priv.stealth", title: "ERC-5564 Stealth Addresses", subtitle: "Generate one-time stealth addresses for unlinkable EVM transfers", destination: .privateFunds(nil), keywords: ["stealth", "erc5564", "fluidkey", "address"])
        )
        #endif
        #if CLOAK_DEV_PRIVATE_FUNDS || DEBUG || CLOAK_SHIELDED_WALLET_DEV
        privateFunds.append(
            .init(
                id: "priv.pqai",
                title: "PQAI Ethereum",
                subtitle: "Daisugi devnet-0 (EIP-8141/8250 Frames & LeanSPHINCS), leanPCS WHIR lab, and BN254 posture",
                destination: .privateFunds(.pqaiEthereum),
                keywords: ["pqai", "ethereum", "daisugi", "eip8141", "eip8250", "frames", "leansphincs", "leanpcs", "whir", "bn254", "quantum", "post-quantum"]
            )
        )
        #endif
        #if CLOAK_DEV_PRIVATE_FUNDS
        privateFunds.append(
            .init(
                id: "priv.tacit",
                title: "Tacit",
                subtitle: "Dev Preview: Starfish V2 dual-leg verifier, Swarm prover, and ERC-8810 PQ in Private Funds",
                destination: .privateFunds(.tacit),
                keywords: ["tacit", "starfish", "ziren", "sp1", "pq", "erc8810", "swarm", "prove"]
            )
        )
        privateFunds.append(
            .init(
                id: "priv.seal",
                title: "SEAL Private Rail (Sepolia)",
                subtitle: "Dev Preview (Sepolia Only): Post-quantum hash-based SNARK balances, Aave V3 earn, reclaimable/final sends, and RFQ over Tor",
                destination: .privateFunds(.seal),
                keywords: ["seal", "sealpool", "sepolia", "aave", "rfq", "pq", "xwing"]
            )
        )
        privateFunds.append(
            .init(
                id: "priv.zama",
                title: "Zama Confidential Tokens (Sepolia)",
                subtitle: "Dev Preview (Sepolia Only): Confidential ERC-7984 tokens with Who can see or spend? access controls and agent proposals in Private Funds",
                destination: .privateFunds(.zama),
                keywords: ["zama", "fhe", "fhevm", "confidential", "erc7984", "shield", "unshield", "sepolia"]
            )
        )
        #endif
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        privateFunds.append(
            .init(
                id: "priv.aztec",
                title: "Aztec Private (Dev Alpha)",
                subtitle: "Sandboxed Aztec v6 private notes and single-use receive requests over Tor in Private Funds",
                destination: .privateFunds(.aztec),
                keywords: ["aztec", "private", "bn254", "ultrahonk", "shielded"]
            )
        )
        #endif
        let local: [SettingsSearchEntry] = [
            .init(
                id: "local.swarm",
                title: "Model Swarm (OpenFace + Pirate Face)",
                subtitle: "Browse decentralized Hugging Face, Tor .onion snapshots, Spotlight campaigns, selective quants, and confined P2P seeding",
                destination: .localSwarm,
                keywords: ["swarm", "openface", "pirateface", "torrent", "p2p", "seed", "seeding", "huggingface", "onion", "quant", "spotlight"]
            ),
        ]
        return local + cloud + cloudExtras + work + privateFunds
    }()

    static let all: [SettingsSearchEntry] = settingsEntries + integrationEntries
    static func search(_ query: String) -> [SettingsSearchEntry] { all.filter { $0.matches(query) } }
}
