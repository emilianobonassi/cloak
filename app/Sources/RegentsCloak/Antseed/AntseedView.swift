import CloakAntseed
import CloakChat
import CloakControl
import CloakSupervisor
import SwiftUI

extension AppSettings {
    var antseedTorUnavailable: Bool {
        tokenTor && (Launch.supervisor.torSocket ?? "").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }
}

/// The Antseed tab in Work: setup, wallet, Colony · Network · Use · Serve · ANTS, and every press's result.
struct AntseedView: View {
    enum Tab: String, CaseIterable, Identifiable { case colony = "Colony", market = "Network", use = "Use", serve = "Serve", ants = "ANTS"; var id: Self { self } }
    private struct LoadKey: Equatable { var tab: Tab?; var wallet: AntseedMode.Wallet }
    private struct MarketKey: Equatable { var id: UUID; var force: Bool }

    struct Navigation {
        var tab = Tab.colony
        var network = AntseedMarketSection.Browser()
        var selection: AntseedMarket.Offering.Key?
    }

    let mode: AntseedMode
    let settings: AppSettings
    var isVisible = true
    @Binding var navigation: Navigation
    @State private var confirming: AntseedConfirm?
    @State private var showPrivateFundsBridge = false
    @State private var refreshRequest = MarketKey(id: UUID(), force: false)

    private var allowed: Bool { !settings.offlineSessionEnforced && settings.securityProfile.allowsCloudIntegrations }
    private var ready: Bool { if case .ready = mode.setup { true } else { false } }

    private var chatModelID: String? {
        guard let saved = settings.externalLocalSelection else { return nil }
        return AntseedLocalModel(server: saved.serverName, baseURL: saved.baseURL.absoluteString, model: saved.modelID).id
    }

    private func openModels() {
        AppDelegate.current?.openLocalModels(
            returnTo: .init(sphere: .localWork, localWorkTabRaw: LocalWorkTab.antseed.rawValue, label: "Antseed")
        )
    }

    var body: some View {
        let tab = navigation.tab
        let browsing = isVisible && allowed && (tab == .market || (tab == .use && navigation.selection != nil))
        Form {
            AntseedHeader()
            if Places.isDev {
                Section {
                    Label("Cloak Dev uses this Mac's real Antseed wallet and settings. Payments, staking and serving here are real.", systemImage: "exclamationmark.triangle.fill")
                        .font(.callout).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                }
            }
            if !allowed {
                Section {
                    let msg = settings.offlineSessionEnforced
                        ? "Offline Session is on. Antseed network features are paused."
                        : "\(settings.securityProfile.title) keeps Cloak off Antseed. Choose \(SecurityProfile.privateCloud.title) in Settings → General → Connections to use it."
                    let icon = settings.offlineSessionEnforced ? "wifi.slash" : settings.securityProfile.symbol
                    AntseedAdaptiveRow {
                        Label { Text(verbatim: msg) } icon: { Image(systemName: icon) }
                            .font(.callout).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                    } trailing: {
                        Button("Open Settings") { AppDelegate.current?.showSettings(on: .general) }
                            .controlSize(.small).fixedSize()
                    }
                }
            }
            if allowed {
                Section {
                    AdaptiveSegmentedPicker(title: "View", selection: $navigation.tab, fixedSegmented: false) {
                        ForEach(Tab.allCases) { Text($0.rawValue).tag($0) }
                    }
                    .accessibilityIdentifier("antseed.tabs")
                    if tab != .colony && tab != .market && ready {
                        AntseedWalletRows(mode: mode)
                    }
                }
            }
            if !allowed || !ready {
                let roles = AntseedMode.Role.allCases.filter { mode.owns($0) }
                if !roles.isEmpty {
                    Section("Started by Cloak") {
                        ForEach(roles, id: \.self) { role in
                            let state = mode.state(of: role)
                            LabeledContent(role.rawValue.capitalized) {
                                TMFlowLayout(spacing: 8) {
                                    CalmStatusLabel(state)
                                    Button("Stop", role: .destructive) { Task { await mode.stop(role) } }
                                        .disabled(state == .stopping).fixedSize()
                                }.controlSize(.small)
                            }
                        }
                    }
                }
            }
            if (allowed && tab == .colony) || (!allowed && mode.colony.active) {
                AntseedColonySection(
                    mode: mode,
                    chatModelID: chatModelID,
                    openModels: openModels,
                    openChat: { stoppedModelID in
                        if let stoppedModelID, chatModelID == stoppedModelID { AppDelegate.current?.openNewChat(mode: .llama) }
                    },
                    openPrivateFunds: { showPrivateFundsBridge = true }
                ).id(settings.activeProjectProfileID)
            } else if allowed && tab == .market {
                AntseedMarketSection(mode: mode, settings: settings, choose: { offer in
                    navigation.selection = offer
                    refreshRequest = MarketKey(id: UUID(), force: true)
                    navigation.tab = .use
                }, browser: $navigation.network, refresh: { refreshRequest = MarketKey(id: UUID(), force: true) })
            } else if allowed && tab == .use {
                AntseedUseSection(
                    mode: mode,
                    settings: settings,
                    selection: $navigation.selection,
                    back: { navigation.tab = .market },
                    browseFree: {
                        navigation.network.showFreeOffers()
                        navigation.tab = .market
                    },
                    openColony: { navigation.tab = .colony },
                    openPrivateFunds: { showPrivateFundsBridge = true },
                    refreshMarket: { refreshRequest = MarketKey(id: UUID(), force: true) }
                ) { confirming = $0 }.id(settings.activeProjectProfileID)
            } else if allowed && !ready {
                AntseedSetupSection(mode: mode, openColony: { navigation.tab = .colony })
            } else if allowed && tab == .serve {
                AntseedServeSection(
                    mode: mode,
                    openModels: openModels,
                    openColony: { navigation.tab = .colony },
                    openUse: { navigation.tab = .use },
                    openAnts: { navigation.tab = .ants }
                ) { confirming = $0 }
            } else if allowed && tab == .ants {
                AntseedAntsSection(
                    mode: mode,
                    openUse: { navigation.tab = .use },
                    openPrivateFunds: { showPrivateFundsBridge = true }
                ) { confirming = $0 }
            }
            if !mode.activity.isEmpty { AntseedActivitySection(entries: mode.activity) }
        }
        .formStyle(.grouped).scrollContentBackground(.hidden).contentMargins(.top, 8, for: .scrollContent)
        .textSelection(.enabled)
        .onChange(of: isVisible, initial: true) { _, visible in
            if visible {
                mode.open()
            } else {
                confirming = nil
                mode.close()
            }
        }
        .onDisappear {
            confirming = nil
            mode.close()
        }
        .onChange(of: tab) { confirming = nil }
        .onChange(of: mode.wallet) { confirming = nil }
        .onChange(of: mode.positions) { if tab == .ants { confirming = nil } }
        .onChange(of: mode.pools) { if tab == .ants { confirming = nil } }
        .onChange(of: mode.ants?.wallet) { if tab == .ants { confirming = nil } }
        .onChange(of: mode.setup) { confirming = nil }
        .onChange(of: settings.securityProfile) { confirming = nil }
        .onChange(of: settings.offlineSessionEnforced) { confirming = nil }
        .onChange(of: settings.activeProjectProfileID) {
            confirming = nil
            refreshRequest = MarketKey(id: UUID(), force: false)
        }
        .task(id: isVisible && allowed && tab == .colony) {
            if isVisible && allowed && tab == .colony { await mode.colony.checkInstallation() }
        }
        .task(id: browsing ? refreshRequest : nil) {
            guard browsing else { return }
            let stale = mode.marketFetchedAt.map { Date().timeIntervalSince($0) >= 60 } ?? true
            if refreshRequest.force || mode.market == nil || mode.marketFailure != nil || navigation.selection != nil || stale {
                await mode.refreshMarket()
            }
        }
        .task(id: LoadKey(tab: isVisible && ready && allowed ? tab : nil, wallet: mode.wallet)) {
            switch isVisible && ready && allowed ? tab : nil {
            case .use: await mode.refreshBalance()
            case .ants: await mode.refreshAnts()
            case .market, .colony, .serve, nil: break
            }
        }
        .sheet(isPresented: $showPrivateFundsBridge) {
            SendToPrivateWalletSheet(initialSourceKind: .antseed).applyBreakUILayoutDirection()
        }
        .confirmationDialog(confirming?.title ?? "", isPresented: Binding(get: { confirming != nil }, set: { if !$0 { confirming = nil } }), presenting: confirming) { item in
            Button(item.button, role: item.destructive ? .destructive : nil) { Task { await mode.press(item.action, title: item.done, reason: item.reason) } }
        } message: { Text(verbatim: $0.message) }
    }
}

/// One value-moving press, waiting for the person's yes. Touch ID or the Mac password follows inside `press`.
struct AntseedConfirm: Identifiable {
    let id = UUID(); let title, message, button: String; let action: AntseedAction; let reason: String; var destructive = false
    /// The Activity title: the dialog's question as a statement ("Claim rewards?" → "Claim rewards").
    var done: String { title.hasSuffix("?") ? String(title.dropLast()) : title }
}

enum AntseedFormat {
    private static let posixLocale = Locale(identifier: "en_US_POSIX")
    private static let usdStyle = FloatingPointFormatStyle<Double>.Currency(code: "USD").precision(.fractionLength(2...6))
    private static let groupedIntStyle = Decimal.FormatStyle.number.grouping(.automatic).precision(.fractionLength(0))

    static func usd(_ value: Double) -> String {
        guard value.isFinite else { return "—" }
        if value > 0, value < 0.000001 { return "<$0.000001" }
        return value.formatted(usdStyle)
    }

    static func price(_ input: Double, _ output: Double) -> String { "\(usd(input)) / \(usd(output)) per 1M tokens" }

    /// Locale-grouped display for base-unit token balances, with full 18-decimal precision for tooltips.
    static func tokenParts(_ base: String?, _ symbol: String, decimals: Int = 18, maxPlaces: Int? = nil) -> (display: String, full: String?) {
        guard let raw = base?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty,
              raw.utf8.allSatisfy({ (0x30...0x39).contains($0) }) else { return ("—", nil) }
        let places = maxPlaces ?? (symbol == "ETH" ? 6 : 4)
        let exact = Antseed.units(raw, decimals: decimals, places: decimals)
        let positive = raw.utf8.contains { (0x31...0x39).contains($0) }
        let shown = Antseed.units(raw, decimals: decimals, places: places)
        if positive && shown == "0" {
            let dust = places > 0 ? "0." + String(repeating: "0", count: places - 1) + "1" : "1"
            return ("<\(dust) \(symbol)", "\(exact) \(symbol)")
        }
        let grouped = groupDecimalString(shown)
        return ("\(grouped) \(symbol)", exact == shown ? nil : "\(exact) \(symbol)")
    }

    static func token(_ base: String?, _ symbol: String, decimals: Int = 18, maxPlaces: Int? = nil) -> String {
        tokenParts(base, symbol, decimals: decimals, maxPlaces: maxPlaces).display
    }

    static func usdcUnits(_ base: String?) -> String {
        token(base, "USDC", decimals: 6, maxPlaces: 6)
    }

    static func groupDecimalString(_ value: String) -> String {
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        let neg = trimmed.hasPrefix("-"), unsigned = neg ? String(trimmed.dropFirst()) : trimmed
        let parts = unsigned.split(separator: ".", maxSplits: 1, omittingEmptySubsequences: false)
        let intPart = String(parts[0])
        let groupedInt = Decimal(string: intPart, locale: posixLocale)?.formatted(groupedIntStyle) ?? intPart
        let sign = neg ? "-" : "", sep = Locale.current.decimalSeparator ?? "."
        return parts.count == 2 ? "\(sign)\(groupedInt)\(sep)\(parts[1])" : "\(sign)\(groupedInt)"
    }

    static func usdDecimal(_ text: String?) -> String {
        guard let raw = text?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty,
              let dec = Decimal(string: raw, locale: posixLocale), !dec.isNaN else { return "—" }
        if dec > 0, dec < Decimal(sign: .plus, exponent: -6, significand: 1) { return "<$0.000001" }
        return dec.formatted(.currency(code: "USD").precision(.fractionLength(2...6)))
    }

    static func timestamp(_ date: Date, seconds: Bool = false) -> String {
        guard date.timeIntervalSince1970 >= 946_684_800 else { return "—" }
        let today = Calendar.current.isDateInToday(date)
        if seconds { return date.formatted(today ? .dateTime.hour().minute().second() : .dateTime.month().day().hour().minute().second()) }
        return date.formatted(date: today ? .omitted : .abbreviated, time: .shortened)
    }
}

/// Semantic wrapping secondary/warning note used across Antseed tabs.
struct AntseedNote: View {
    let text: String
    var font: Font = .caption
    var warning = false
    init(_ text: String, font: Font = .caption, warning: Bool = false) {
        self.text = text
        self.font = font
        self.warning = warning
    }
    var body: some View {
        Text(verbatim: text).font(font)
            .foregroundStyle(warning ? Color.orange : Color.secondary)
            .fixedSize(horizontal: false, vertical: true)
    }
}

struct AntseedDot: View {
    var body: some View { Text("·").font(.caption).foregroundStyle(.tertiary).accessibilityHidden(true) }
}

struct AntseedShortAddress: View {
    let address: String
    var copyLabel = "Copy Address"
    var body: some View {
        HStack(spacing: 4) {
            Text(verbatim: ShieldedWalletAddress.short(address)).monospaced()
                .environment(\.layoutDirection, .leftToRight)
                .tip(address).accessibilityLabel(address)
            CopyButton(copyLabel, text: address)
        }
    }
}

/// Horizontal split row that stacks vertically at narrow widths or large Dynamic Type sizes.
struct AntseedAdaptiveRow<Leading: View, Trailing: View>: View {
    var alignment: VerticalAlignment = .center
    var spacing: CGFloat = 8
    @ViewBuilder var leading: () -> Leading
    @ViewBuilder var trailing: () -> Trailing

    var body: some View {
        AdaptiveSplitRow(alignment: alignment, spacing: spacing, verticalSpacing: 6, trailingWrap: .leading) {
            leading()
        } trailing: {
            trailing()
        }
    }
}

/// Native virtualized scroll container replacing all Antseed pagination footers (`ScrollView { LazyVStack }`).
struct AntseedBoundedList<Content: View>: View {
    let count: Int
    var threshold = 8
    var height: CGFloat = 340
    var spacing: CGFloat = 8
    @ViewBuilder let content: () -> Content

    var body: some View {
        if count > threshold {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: spacing, content: content)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .scrollIndicators(.visible)
            .frame(height: height)
        } else {
            VStack(alignment: .leading, spacing: spacing, content: content)
        }
    }
}

/// One-click weight-reuse strip for starting already-downloaded verified Cloak local MLX models (0 B extra download).
struct AntseedDownloadedModelsStrip: View {
    let mode: AntseedMode
    let onStarted: (AntseedLocalModel) -> Void

    var body: some View {
        if !mode.downloadedModels.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                Text("Downloaded in Cloak (0 B extra download)")
                    .font(.caption.weight(.medium))
                    .foregroundStyle(.secondary)
                ForEach(mode.downloadedModels) { item in
                    let busy = mode.startingDownloadedModelID == item.id
                    let size = ByteCountFormatter.string(fromByteCount: Int64(item.sizeBytes), countStyle: .file)
                    AntseedAdaptiveRow {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(verbatim: item.name).font(.callout.weight(.medium)).lineLimit(1).truncationMode(.middle)
                            Text(verbatim: "\(item.format) · \(size) verified on disk · Seatbelt mlx-serve")
                                .font(.caption).foregroundStyle(.secondary).monospacedDigit()
                        }
                    } trailing: {
                        if busy {
                            HStack(spacing: 6) {
                                ProgressView().controlSize(.small)
                                Text("Starting…").font(.caption).foregroundStyle(.secondary)
                            }
                        } else {
                            Button("Start & Select") {
                                Task { if let started = await mode.startDownloadedCloakModel(item.id) { onStarted(started) } }
                            }
                            .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                            .disabled(mode.startingDownloadedModelID != nil)
                        }
                    }
                }
                if let err = mode.startDownloadedModelError { AntseedNote(err, warning: true) }
            }
            .padding(.top, 2)
        }
    }
}

/// Wrapping monospaced copyable row with LTR isolation for URLs, routes, and hex addresses.
struct AntseedCopyable: View {
    let text: String
    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Text(verbatim: text).font(.callout.monospaced()).textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .environment(\.layoutDirection, .leftToRight)
                .frame(maxWidth: .infinity, alignment: .leading)
            CopyButton(text: text)
        }
    }
}

/// Stacks label above left-aligned value at narrow widths so long URLs/identifiers never form jagged right columns.
/// Set `allowTruncation: false` for monetary values, counts, and timestamps so digits are never elided.
struct AntseedKeyValueRow: View {
    let title: String
    let value: String
    var monospaced = false
    var ltr = false
    var allowTruncation = true
    @Environment(\.layoutDirection) private var layoutDirection
    var body: some View {
        let dir: LayoutDirection = ltr ? .leftToRight : layoutDirection
        let valText = Text(verbatim: value)
            .font(monospaced ? .callout.monospaced() : .body)
            .foregroundStyle(.secondary)
            .textSelection(.enabled)
            .help(value)
        ViewThatFits(in: .horizontal) {
            if allowTruncation {
                LabeledContent(title) {
                    valText.lineLimit(1).truncationMode(.middle).environment(\.layoutDirection, dir)
                }
            } else {
                LabeledContent(title) {
                    valText.lineLimit(1).fixedSize(horizontal: true, vertical: false).environment(\.layoutDirection, dir)
                }
            }
            VStack(alignment: .leading, spacing: 3) {
                Text(title)
                valText.fixedSize(horizontal: false, vertical: true)
                    .environment(\.layoutDirection, dir)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }
}

/// Action-graph next-steps section rendered when prerequisites (wallet, funds, gas, model, pool, CLI) block progress.
struct AntseedActionGuideSection: View {
    let title: String
    let steps: [AntseedReadinessStep]
    let onIntent: (AntseedActionIntent) -> Void

    init(title: String = "Next steps", steps: [AntseedReadinessStep], onIntent: @escaping (AntseedActionIntent) -> Void) {
        self.title = title
        self.steps = steps
        self.onIntent = onIntent
    }

    private var hasPendingSteps: Bool { steps.contains { $0.status != .done } }

    var body: some View {
        if hasPendingSteps {
            Section(title) {
                ForEach(steps) { step in
                    let icon: (String, Color) = switch step.status {
                    case .done: ("checkmark.circle.fill", .green)
                    case .actionNeeded: ("arrow.right.circle.fill", .accentColor)
                    case .blocked: ("exclamationmark.triangle.fill", .orange)
                    }
                    AntseedAdaptiveRow(alignment: .top) {
                        HStack(alignment: .firstTextBaseline, spacing: 8) {
                            Image(systemName: icon.0).foregroundStyle(icon.1).accessibilityHidden(true)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(verbatim: step.title).fontWeight(.medium)
                                    .foregroundStyle(step.status == .done ? .secondary : .primary)
                                    .fixedSize(horizontal: false, vertical: true)
                                AntseedNote(step.detail, warning: step.status == .blocked)
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    } trailing: {
                        if let label = step.buttonLabel, let intent = step.intent {
                            let btn = Button(label) { onIntent(intent) }.controlSize(.small).fixedSize()
                            if step.status == .actionNeeded { btn.buttonStyle(.cloakProminent) } else { btn }
                        }
                    }
                }
            }
        }
    }
}

private struct AntseedHeader: View {
    var body: some View {
        Section {
            VStack(alignment: .leading, spacing: 8) {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 8, minSpacer: 8) {
                    HStack(spacing: 8) {
                        BrandLogoView(asset: .antseed, size: 22)
                        Text("Antseed").font(.title2.weight(.semibold))
                    }
                } trailing: {
                    TMFlowLayout(spacing: 6) {
                        ExternalPillLink(title: "antseed.com", url: Antseed.site, tip: "Open antseed.com") { EmptyView() }
                        ExternalPillLink(title: "GitHub", url: Antseed.sourcePage, tip: "Open Antseed on GitHub") { EmptyView() }
                    }
                }
                Text("Serve local inference with an Antseed Colony pool, or route across the peer marketplace.")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }.padding(.vertical, 2)
        }
    }
}

struct AntseedSetupSection: View {
    let mode: AntseedMode
    var openColony: (() -> Void)? = nil
    var body: some View {
        Section("Setup") {
            switch mode.setup {
            case .missing:
                status(CalmStatusLabel("Not installed", .off))
                Text("Antseed’s peer marketplace CLI is a separate install (Node.js 20 or newer). Run this in Terminal, then check again.")
                    .font(.callout).fixedSize(horizontal: false, vertical: true)
                install(Antseed.installCommand)
            case .outdated(let version):
                status(CalmStatusLabel("Update needed", .attention))
                Text(verbatim: "Version \(version) is installed. Cloak needs \(Antseed.oldest.map(String.init).joined(separator: ".")) or newer. Run this in Terminal, then check again.")
                    .font(.callout).fixedSize(horizontal: false, vertical: true)
                install(Antseed.updateCommand)
            case .unreadable(let failure):
                status(CalmStatusLabel("Can't start", .blocked))
                if let detail = failure.detail { Text(verbatim: detail).font(.caption.monospaced()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
                Text("Reinstall Antseed in Terminal, then check again.")
                    .font(.callout).fixedSize(horizontal: false, vertical: true)
                install(Antseed.installCommand)
            case .checking, .ready:
                LabeledContent("Antseed") { ProgressView().controlSize(.small).accessibilityLabel("Checking") }
            }
            if let openColony {
                AntseedAdaptiveRow {
                    Text("Want to share a local model on a Mac Colony pool without installing Node.js or any CLI?")
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                } trailing: {
                    Button("Open Built-in Colony", action: openColony).controlSize(.small).fixedSize()
                }
            }
        }
    }

    private func status(_ label: CalmStatusLabel) -> some View {
        LabeledContent("Antseed") {
            TMFlowLayout(spacing: 8) {
                label
                Button("Check Again") { Task { await mode.recheck() } }.controlSize(.small).fixedSize()
            }
        }
    }

    @ViewBuilder private func install(_ command: String) -> some View {
        AntseedCopyable(text: command)
        VStack(alignment: .leading, spacing: 4) { DownloadSourceLink(url: Antseed.packagePage); DownloadSourceLink(url: Antseed.sourcePage) }.environment(\.layoutDirection, .leftToRight)
    }
}

private struct AntseedWalletRows: View {
    let mode: AntseedMode
    var body: some View {
        LabeledContent("Wallet") {
            switch mode.wallet {
            case .ready(let address): AntseedShortAddress(address: address)
            case .missing: CalmStatusLabel("No wallet yet", .off)
            case .locked: CalmStatusLabel("Locked", .attention)
            case .unknown:
                if mode.readingWallet { ProgressView().controlSize(.small).accessibilityLabel("Reading wallet") }
                else { Button("Try Again") { Task { await mode.recheck() } }.controlSize(.small).fixedSize() }
            }
        }
        switch mode.wallet {
        case .missing: AntseedNote("Antseed makes a wallet when you first press Start.")
        case .locked: AntseedNote(
            "This wallet has a passphrase or belongs to Antseed Desktop. Cloak can't sign with it. "
                + "Use Antseed Desktop or Terminal to pay with it."
        )
        case .unknown where !mode.readingWallet: AntseedNote("Couldn’t read the Antseed wallet.", warning: true)
        default: EmptyView()
        }
    }
}

private struct AntseedActivitySection: View {
    let entries: [AntseedMode.Entry]
    @ScaledMetric(relativeTo: .caption) private var logMaxHeight: CGFloat = 180

    var body: some View {
        Section("Activity (\(entries.count.formatted()))") {
            AntseedBoundedList(count: entries.count, threshold: 6, height: 280, spacing: 10) {
                ForEach(entries) { entry in
                    VStack(alignment: .leading, spacing: 4) {
                        if case .ready(let owner) = entry.owner {
                            Text(verbatim: ShieldedWalletAddress.short(owner)).font(.caption.monospaced())
                                .foregroundStyle(.secondary).environment(\.layoutDirection, .leftToRight).tip(owner)
                        }
                        if entry.lines.isEmpty {
                            label(entry)
                        } else {
                            DisclosureGroup {
                                AntseedLogBox(lines: entry.lines, maxHeight: min(logMaxHeight, 360), selectable: true)
                            } label: {
                                label(entry)
                            }
                        }
                        ForEach(entry.transactions, id: \.self) {
                            DownloadSourceLink(url: $0).environment(\.layoutDirection, .leftToRight)
                        }
                    }
                }
            }
        }
    }

    private func label(_ entry: AntseedMode.Entry) -> some View {
        AntseedAdaptiveRow(alignment: .firstTextBaseline) {
            Text(verbatim: entry.title).fontWeight(.medium).lineLimit(2).truncationMode(.middle).help(entry.title)
        } trailing: {
            HStack(spacing: 6) {
                Text(verbatim: AntseedFormat.timestamp(entry.startedAt)).font(.caption).monospacedDigit().foregroundStyle(.secondary).fixedSize()
                AntseedDot()
                CalmStatusLabel(entry.state)
            }
        }
    }
}

extension CalmStatusLabel {
    init(_ state: AntseedMode.Entry.State) {
        switch state { case .running: self.init("Working", .working); case .succeeded: self.init("Done", .ready); case .failed: self.init("Failed", .blocked) }
    }

    init(_ run: AntseedMode.Run) {
        switch run {
        case .off: self.init("Off", .off); case .starting: self.init("Starting", .working); case .on: self.init("On", .ready)
        case .stopping: self.init("Stopping", .working); case .outside: self.init("Running elsewhere", .ready); case .failed: self.init("Failed", .blocked)
        }
    }
}

/// The newest matching press, shown beside the button that started it.
struct AntseedPressPill: View {
    let mode: AntseedMode; let matches: (AntseedAction) -> Bool
    var body: some View { if let entry = mode.activity.first(where: { $0.owner == mode.wallet && matches($0.action) }) { CalmStatusLabel(entry.state) } }
}

struct AntseedProcessRow: View {
    let mode: AntseedMode
    let role: AntseedMode.Role
    var canStart = true
    let start: () -> Void

    var body: some View {
        let state = mode.state(of: role)
        let verb = role == .dashboard ? "Open" : "Start"
        LabeledContent(role == .dashboard ? "Dashboard" : "Antseed") {
            TMFlowLayout(spacing: 8) {
                if role == .seller && state == .on && mode.sellerStatus?.health?.running != true {
                    CalmStatusLabel("Process only", .attention)
                } else { CalmStatusLabel(state) }
                if role == .seller && mode.servingActive && mode.sellerPaymentsOff {
                    Text("· Payments off").font(.caption).foregroundStyle(.secondary)
                }
                switch state {
                case .off: Button(verb, action: start).buttonStyle(.cloakProminent).disabled(!canStart).fixedSize()
                case .starting, .on: Button("Stop") { Task { await mode.stop(role) } }.fixedSize()
                case .stopping, .outside, .failed: EmptyView()
                }
            }.controlSize(.small)
        }
        if case .failed(let failure) = state {
            if mode.owns(role) {
                AntseedFailureRow(failure: failure, action: "Retry Stop") { Task { await mode.stop(role) } }
            } else { AntseedFailureRow(failure: failure, action: verb + " Again", actionDisabled: !canStart, retry: start) }
        }
    }
}

struct AntseedFailureRow: View {
    let failure: AntseedFailure; var action = "Try Again"; var actionDisabled = false; let retry: () -> Void
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            let button = Button(action, action: retry).controlSize(.small).fixedSize().disabled(actionDisabled)
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) { CalmStatusLabel(failure.words, .blocked); Spacer(minLength: 8); button }
                VStack(alignment: .leading, spacing: 6) {
                    Text(verbatim: failure.words).fontWeight(.medium).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
                    button
                }
            }
            if let detail = failure.detail {
                Text(verbatim: detail).font(.caption.monospaced()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}

struct AntseedLogBox: View {
    let lines: [String]
    let maxHeight: CGFloat
    var selectable = false

    var body: some View {
        ScrollView {
            let text = Text(verbatim: lines.joined(separator: "\n"))
                .font(.caption.monospaced())
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
            if selectable { text.textSelection(.enabled) } else { text }
        }
        .scrollIndicators(.visible)
        .environment(\.layoutDirection, .leftToRight)
        .frame(maxHeight: maxHeight)
        .padding(8)
        .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
    }
}

struct AntseedLog: View {
    let lines: [String]
    @State private var open = false
    @ScaledMetric(relativeTo: .caption) private var logMaxHeight: CGFloat = 180
    var body: some View {
        if !lines.isEmpty {
            DisclosureHeader(title: "Log", isExpanded: $open, secondaryTitle: true) { CopyButton("Copy Log", text: lines.joined(separator: "\n")) }
            if open { AntseedLogBox(lines: lines, maxHeight: min(logMaxHeight, 360), selectable: true) }
        }
    }
}

struct AntseedBullets: View {
    let lines: [String]
    init(_ lines: [String]) { self.lines = lines }
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text("•")
                    Text(verbatim: line).fixedSize(horizontal: false, vertical: true)
                }
            }
        }.font(.caption).foregroundStyle(.secondary)
    }
}
