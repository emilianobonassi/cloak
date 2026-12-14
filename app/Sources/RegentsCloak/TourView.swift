import CloakChat
import CloakControl
import CloakDoor
import CloakSupervisor
import SwiftUI

struct TourView: View {
    private enum Track: Equatable {
        case getStarted, connectApps, exploreRoutes
        var eyebrow: String {
            switch self {
            case .getStarted: "GET STARTED"
            case .connectApps: "CONNECT APPS"
            case .exploreRoutes: "EXPLORE BY ROUTE"
            }
        }
        var finishTitle: String {
            switch self {
            case .getStarted: "Start Chatting"
            case .connectApps: "Open Connected Apps"
            case .exploreRoutes: "Done"
            }
        }
    }

    let chat: Chat
    let showConnectedApps: () -> Void
    var showPhonePairing: () -> Void = {}
    var openRoute: (TourRouteTarget) -> Void = { _ in }

    @Environment(\.dismiss) private var dismiss
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @ScaledMetric(relativeTo: .caption) private var closeSide: CGFloat = 24
    @State private var track: Track?
    @State private var step = 0
    @State private var detectedTools: [DetectedCodingTool] = []
    @State private var selectedSphere: TourRouteSphere?
    @State private var selectedExampleID: String = TourRouteExample.liveExamples.first?.id ?? ""

    private let totalSteps = 3

    private var filteredExamples: [TourRouteExample] {
        selectedSphere.map { TourRouteExample.examples(in: $0) } ?? TourRouteExample.liveExamples
    }

    private var selectedExample: TourRouteExample? {
        filteredExamples.first(where: { $0.id == selectedExampleID })
            ?? filteredExamples.first
            ?? TourRouteExample.liveExamples.first
    }

    private var idealWidth: CGFloat {
        switch track {
        case nil: 420
        case .exploreRoutes: 780
        case .getStarted, .connectApps: 500
        }
    }

    var body: some View {
        Group {
            switch track {
            case nil: landingView
            case .exploreRoutes: exploreRoutesView
            case .getStarted, .connectApps:
                if let activeTrack = track { guidedTour(activeTrack) }
            }
        }
        .textSelection(.enabled)
        .frame(
            minWidth: track == .exploreRoutes ? 660 : 320,
            idealWidth: idealWidth,
            maxWidth: track == .exploreRoutes ? 840 : idealWidth
        )
        .animation(reduceMotion ? nil : .easeOut(duration: 0.16), value: track)
        .animation(reduceMotion ? nil : .easeOut(duration: 0.14), value: step)
        .onExitCommand { dismiss() }
        .dismissOnSheetRequest()
        .task {
            detectedTools = await Task.detached(priority: .utility) {
                CodingAgentQuickstart.detectFeaturedTools()
            }.value
        }
    }

    private var landingView: some View {
        ScrollView {
            VStack(spacing: 22) {
                HStack(alignment: .top) {
                    Spacer(minLength: 24)
                    VStack(spacing: 6) {
                        Text("Welcome").font(.title.weight(.semibold)).fixedSize(horizontal: false, vertical: true)
                        Text("Private AI that runs on this Mac.")
                            .foregroundStyle(.secondary)
                            .multilineTextAlignment(.center)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    Spacer(minLength: 0)
                    closeButton
                }
                VStack(spacing: 10) {
                    Button {
                        track = .getStarted
                        step = 0
                    } label: {
                        Text("Get started").frame(maxWidth: .infinity)
                    }
                    .buttonStyle(.cloakProminent)
                    .keyboardShortcut(.defaultAction)
                    .accessibilityIdentifier("cloak.tour.getStarted")
                    Button {
                        track = .exploreRoutes
                    } label: {
                        Label("Explore by route", systemImage: "map").frame(maxWidth: .infinity)
                    }
                    .accessibilityIdentifier("cloak.tour.exploreRoutes")
                    Button {
                        track = .connectApps
                        step = 0
                    } label: {
                        Text("Connect apps").frame(maxWidth: .infinity)
                    }
                    .accessibilityIdentifier("cloak.tour.connectApps")
                    Button {
                        dismiss()
                        showPhonePairing()
                    } label: {
                        Label("Pair phone", systemImage: "iphone").frame(maxWidth: .infinity)
                    }
                    .accessibilityIdentifier("cloak.tour.pairPhone")
                }
                .controlSize(.extraLarge)
                if let caption {
                    Text(caption)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .padding(28)
        }
        .frame(maxHeight: 540)
    }

    private func tourHeader(eyebrow: String, title: String, subtitle: String, identifier: String) -> some View {
        HStack(alignment: .top, spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                Text(eyebrow)
                    .font(.caption2.weight(.semibold))
                    .monospacedDigit()
                    .foregroundStyle(Color.accentColor)
                    .accessibilityIdentifier(identifier)
                Text(title).font(.title3.weight(.semibold)).fixedSize(horizontal: false, vertical: true)
                Text(subtitle).font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 8)
            closeButton
        }
    }

    private var exploreRoutesView: some View {
        let active = selectedExample
        return VStack(alignment: .leading, spacing: 0) {
            tourHeader(
                eyebrow: "EXPLORE BY ROUTE · \(TourRouteExample.liveExamples.count) LIVE ROUTES",
                title: "See what Cloak can do",
                subtitle: "Pick any route for a real human + agent example, then jump straight there in one click.",
                identifier: "cloak.tour.routesHeader"
            )
            .padding(.horizontal, 22)
            .padding(.top, 20)
            .padding(.bottom, 12)

            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 6) {
                    SphereFilterPill(title: "All", active: selectedSphere == nil) { selectSphere(nil) }
                        .accessibilityIdentifier("cloak.tour.sphere.all")
                    ForEach(TourRouteSphere.allCases) { sphere in
                        SphereFilterPill(title: sphere.title, active: selectedSphere == sphere) { selectSphere(sphere) }
                            .accessibilityIdentifier("cloak.tour.sphere.\(sphere.rawValue)")
                    }
                }
            }
            .padding(.horizontal, 22)
            .padding(.bottom, 12)

            Divider()

            HStack(alignment: .top, spacing: 0) {
                routeSidebar.frame(width: 220)
                Divider()
                if let active { routeDetailPane(active) }
            }
            .frame(height: 396)

            Divider()

            HStack(spacing: 10) {
                Button("Back") { track = nil }
                    .fixedSize()
                    .accessibilityIdentifier("cloak.tour.routes.back")
                Spacer(minLength: 8)
                if let active {
                    Button(active.ctaLabel) {
                        dismiss()
                        openRoute(active.target)
                    }
                    .buttonStyle(.cloakProminent)
                    .keyboardShortcut(.defaultAction)
                    .fixedSize()
                    .accessibilityIdentifier("cloak.tour.routes.open.\(active.id)")
                }
            }
            .padding(.horizontal, 22)
            .padding(.vertical, 14)
        }
    }

    private func selectSphere(_ sphere: TourRouteSphere?) {
        selectedSphere = sphere
        let nextList = sphere.map { TourRouteExample.examples(in: $0) } ?? TourRouteExample.liveExamples
        if !nextList.contains(where: { $0.id == selectedExampleID }), let first = nextList.first {
            selectedExampleID = first.id
        }
    }

    private var routeSidebar: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 3) {
                if selectedSphere == nil {
                    ForEach(TourRouteSphere.allCases) { sphere in
                        let items = TourRouteExample.examples(in: sphere)
                        if !items.isEmpty {
                            Text(sphere.title)
                                .font(.caption2.weight(.semibold))
                                .foregroundStyle(.tertiary)
                                .padding(.leading, 10)
                                .padding(.top, sphere == .apps ? 2 : 10)
                                .padding(.bottom, 2)
                            ForEach(items) { routeRow($0) }
                        }
                    }
                } else {
                    ForEach(filteredExamples) { routeRow($0) }
                }
            }
            .padding(10)
        }
    }

    private func routeRow(_ example: TourRouteExample) -> some View {
        let active = selectedExample?.id == example.id
        return Button {
            selectedExampleID = example.id
        } label: {
            HStack(spacing: 8) {
                Image(systemName: example.symbol)
                    .frame(width: 16)
                    .accessibilityHidden(true)
                Text(example.shortLabel)
                    .lineLimit(1)
                Spacer(minLength: 4)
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
        .help(example.routeLabel)
        .accessibilityAddTraits(active ? .isSelected : [])
        .accessibilityLabel(example.routeLabel)
        .accessibilityIdentifier("cloak.tour.route.\(example.id)")
    }

    private func routeDetailPane(_ example: TourRouteExample) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                HStack(spacing: 6) {
                    Image(systemName: example.symbol)
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(Color.accentColor)
                        .accessibilityHidden(true)
                    Text(example.routeLabel).font(.caption.weight(.medium)).foregroundStyle(.secondary)
                }
                Text(example.title).font(.title3.weight(.semibold)).fixedSize(horizontal: false, vertical: true)
                Text(example.story)
                    .font(.callout)
                    .foregroundStyle(.primary.opacity(0.9))
                    .fixedSize(horizontal: false, vertical: true)
                VStack(alignment: .leading, spacing: 8) {
                    Text("Try it live").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                    ForEach(Array(example.demoSteps.enumerated()), id: \.offset) { index, text in
                        HStack(alignment: .firstTextBaseline, spacing: 8) {
                            Text("\(index + 1).")
                                .font(.caption.weight(.semibold))
                                .monospacedDigit()
                                .foregroundStyle(Color.accentColor)
                                .frame(width: 16, alignment: .trailing)
                            Text(text).font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
                .padding(12)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                HStack(alignment: .top, spacing: 7) {
                    Image(systemName: "info.circle").font(.caption).foregroundStyle(.secondary).padding(.top, 1).accessibilityHidden(true)
                    Text(example.honestyNote).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
            }
            .padding(20)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .id(example.id)
    }

    private func guidedTour(_ activeTrack: Track) -> some View {
        let backButton = Button("Back") { if step > 0 { step -= 1 } else { track = nil } }
            .fixedSize()
            .accessibilityIdentifier("cloak.tour.back")
        let dots = HStack(spacing: 6) {
            ForEach(0..<totalSteps, id: \.self) { idx in
                Button { step = idx } label: {
                    Circle()
                        .fill(idx == step ? Color.accentColor : Color.primary.opacity(0.22))
                        .frame(width: idx == step ? 8 : 6, height: idx == step ? 8 : 6)
                        .frame(width: 16, height: 16)
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Step \(idx + 1) of \(totalSteps)")
            }
        }
        let nextButton = Group {
            if step < totalSteps - 1 {
                Button("Next") { step += 1 }
                    .buttonStyle(.cloakProminent)
                    .keyboardShortcut(.defaultAction)
                    .fixedSize()
                    .accessibilityIdentifier("cloak.tour.next")
            } else {
                Button(activeTrack.finishTitle) { finish(activeTrack) }
                    .buttonStyle(.cloakProminent)
                    .keyboardShortcut(.defaultAction)
                    .fixedSize()
                    .accessibilityIdentifier("cloak.tour.finish")
            }
        }
        let header = stepHeader(activeTrack, step)
        return VStack(alignment: .leading, spacing: 0) {
            tourHeader(
                eyebrow: "\(activeTrack.eyebrow) · \(step + 1) OF \(totalSteps)",
                title: header.title,
                subtitle: header.subtitle,
                identifier: "cloak.tour.stepLabel"
            )
            .padding(.horizontal, 24)
            .padding(.top, 22)
            .padding(.bottom, 16)
            Divider()
            ScrollView {
                VStack(alignment: .leading, spacing: 10) {
                    switch (activeTrack, step) {
                    case (.getStarted, 0): getStartedStep1
                    case (.getStarted, 1): getStartedStep2
                    case (.getStarted, _): getStartedStep3
                    case (.connectApps, 0): connectAppsStep1
                    case (.connectApps, 1): connectAppsStep2
                    default: connectAppsStep3
                    }
                }
                .padding(.horizontal, 24)
                .padding(.vertical, 18)
                .frame(minHeight: 248, alignment: .topLeading)
            }
            .frame(maxHeight: 460)
            Divider()
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) { backButton; Spacer(minLength: 8); dots; Spacer(minLength: 8); nextButton }
                VStack(spacing: 10) {
                    dots.frame(maxWidth: .infinity)
                    HStack(spacing: 8) { backButton; Spacer(minLength: 8); nextButton }
                }
                VStack(spacing: 8) {
                    dots.frame(maxWidth: .infinity)
                    HStack { Spacer(minLength: 0); nextButton }
                    HStack { backButton; Spacer(minLength: 0) }
                }
            }
            .padding(.horizontal, 24)
            .padding(.vertical, 14)
        }
    }

    private var closeButton: some View {
        Button { dismiss() } label: {
            Image(systemName: "xmark")
                .font(.caption.weight(.semibold))
                .foregroundStyle(.secondary)
                .frame(width: closeSide, height: closeSide)
                .background(Color.primary.opacity(0.08), in: Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Close")
        .accessibilityIdentifier("cloak.tour.close")
        .keyboardShortcut(.cancelAction)
    }

    private func stepHeader(_ activeTrack: Track, _ index: Int) -> (title: String, subtitle: String) {
        switch (activeTrack, index) {
        case (.getStarted, 0): ("Offline Local AI", "Open-weight models run right on this Mac at $0 — no account or internet required.")
        case (.getStarted, 1): ("Cloud AI & Security Posture", "Choose when Cloak is allowed to reach Private Cloud or API-key providers.")
        case (.getStarted, _): ("Quick Access, Funds & Work", "Everything else in Cloak stays one click or shortcut away.")
        case (.connectApps, 0): ("Local Firewall Proxy", "Point your coding agents at Cloak on localhost — zero cloud middleman.")
        case (.connectApps, 1): ("Secrets, PII & Spend Caps", "Three local guardrails inspect every agent request before anything leaves this Mac.")
        default: ("Connect & Inspect Live Traffic", "Wire up your tools in Connected Apps and verify the firewall in seconds.")
        }
    }

    @ViewBuilder private var getStartedStep1: some View {
        let hasInstalledModel = chat.downloads.contains { !$0.rewords && $0.state == .installed }
        let modelStatus: (String, Tone)? = !chat.recommendedLocalDownload.fits ? ("Cloud fallback", .attention) : (hasInstalledModel ? ("Ready offline", .ready) : nil)
        let modelDetail: String = !chat.recommendedLocalDownload.fits
            ? (chat.isModeAllowed(.near) ? "This Mac can't fit a local model, so finishing starts Chat with \(Chat.Kind.near.name)." : "This Mac can't fit a local model.")
            : "Start by choosing recent AI models to download. These are used privately and never need an internet connection."
        TourItemRow(symbol: "laptopcomputer", tint: .green, title: "Best Local Models", badge: modelStatus, detail: modelDetail)
        TourItemRow(symbol: "doc.text.magnifyingglass", tint: .accentColor, title: "Local Library & Voice", detail: "Search local folders and PDFs or record offline voice notes inside Local.")
        TourItemRow(symbol: "lock.shield", tint: .secondary, title: "Zero Unintended Traffic", detail: "Your files and prompts stay on this Mac unless you choose a cloud model.")
    }

    @ViewBuilder private var getStartedStep2: some View {
        let profileBinding = Binding<SecurityProfile>(get: { chat.settings.securityProfile }, set: { chat.settings.securityProfile = $0 })
        VStack(alignment: .leading, spacing: 8) {
            Text("Allowed connections").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
            AdaptiveSegmentedPicker(title: "Allowed connections", selection: profileBinding, fixedSegmented: false) {
                ForEach(SecurityProfile.allCases) { Text($0.title).tag($0) }
            }
            Text(chat.settings.securityProfile.summary).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        }
        .padding(12)
        .background(Color.primary.opacity(0.045), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        TourItemRow(symbol: "cloud", tint: .accentColor, title: "Private Cloud & zkAPI", detail: "Use hardware-attested TEE (NEAR AI), unlinkable ZK proofs over Tor (Anon Inference), or zero-retention providers.")
        TourItemRow(symbol: "shield.lefthalf.filled", tint: .orange, title: "Pre-Send Privacy Shield", detail: "Cloak blocks leaked secrets and masks sensitive PII locally before any cloud prompt is sent.")
    }

    @ViewBuilder private var getStartedStep3: some View {
        TourItemRow(symbol: "circle.grid.cross", tint: .accentColor, title: "Menu Bar & Command Wheel", detail: "Ask Cloak from the top bar anytime, or press ⌥⇧Space anywhere for the radial menu.")
        TourItemRow(symbol: "briefcase", tint: .green, title: "Private Funds Wallet & Work", detail: "Hold shielded EVM or Zcash balances in Private Funds Wallet, and earn while idle in Work (Darkbloom & Taskmarket).")
        TourItemRow(symbol: "cable.connector", tint: .secondary, title: "Shield Coding Agents Later", detail: "Open Apps anytime to route Claude Code, Codex, OpenCode, or Cursor through Cloak's firewall.")
    }

    @ViewBuilder private var connectAppsStep1: some View {
        let port = chat.settings.doorPort
        let toolNames = detectedTools.map { $0.name.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
        let toolList = toolNames.prefix(4).joined(separator: " · ")
        TourItemRow(symbol: "network.badge.shield.half.filled", tint: .accentColor, title: "Loopback Endpoint", badge: ("127.0.0.1:\(port)", .ready), detail: "Your coding agents talk only to Cloak on this Mac (http://127.0.0.1:\(port)/v1). Cloak enforces policy before forwarding.")
        TourItemRow(symbol: "terminal", tint: .green, title: toolNames.isEmpty ? "Works With Your Coding Tools" : "Detected on This Mac", detail: toolNames.isEmpty ? "Supports Claude Code, Codex, OpenCode, Cursor, Goose, Grok Build, and any OpenAI/Anthropic-compatible CLI." : "\(toolList) — plus any OpenAI or Anthropic-compatible agent.")
        TourItemRow(symbol: "laptopcomputer", tint: .secondary, title: "Local ($0) or Cloud Routing", detail: "Route connected apps to your local models for free, or forward to Private Cloud with Tor & firewall rules.")
    }

    @ViewBuilder private var connectAppsStep2: some View {
        TourItemRow(symbol: "exclamationmark.shield", tint: .orange, title: "Private Data Mask", detail: "Rewrites personal details into placeholders before cloud upload (and rehydrates them locally in replies), while catching API keys and .env secrets pre-send. Easy to toggle off anytime.")
        TourItemRow(symbol: "eye.slash", tint: .accentColor, title: "PII Redaction & Instant Pause", detail: "Masks sensitive details locally. Pause Cloak Incognito from the menu bar or Connected Apps anytime to freeze all agent traffic immediately.")
        TourItemRow(symbol: "dollarsign.circle", tint: .green, title: "Daily Spend Caps", detail: "Set a hard local USD spend limit per day so autonomous agents can never run up an unexpected bill.")
    }

    @ViewBuilder private var connectAppsStep3: some View {
        TourItemRow(symbol: "bolt.horizontal.circle", tint: .accentColor, title: "1. Wire Up Your Tool", detail: "Pick your agent inside Connected Apps for one-click setup or copy the single-line environment snippet.")
        TourItemRow(symbol: "checkmark.shield", tint: .green, title: "2. Run the Synthetic Secret Check", detail: "Trigger the built-in fake-key test to confirm Cloak blocks secrets locally before your first real run.")
        TourItemRow(symbol: "waveform.path.ecg", tint: .secondary, title: "3. Watch Live Traffic & Receipts", detail: "Inspect every request, blocked secret, redacted field, and spend receipt live in the Activity tab.")
    }

    private var caption: String? {
        guard !chat.recommendedLocalDownload.fits else { return nil }
        return chat.isModeAllowed(.near)
            ? "This Mac can't run a local model, so Cloak starts with \(Chat.Kind.near.name)."
            : "This Mac can't run a local model."
    }

    private func finish(_ activeTrack: Track) {
        switch activeTrack {
        case .getStarted:
            if chat.recommendedLocalDownload.fits {
                if let current = chat.answerDownload, current.state != .installed, !current.isUnderWay, current.done == 0 {
                    chat.settings.answerModel = nil
                }
                chat.selectMode(.llama)
            } else {
                chat.selectMode(.near)
            }
            dismiss()
        case .connectApps:
            dismiss()
            showConnectedApps()
        case .exploreRoutes:
            dismiss()
        }
    }
}

private struct TourItemRow: View {
    let symbol: String
    var tint: Color = .secondary
    let title: String
    var badge: (String, Tone)? = nil
    let detail: String
    @ScaledMetric(relativeTo: .body) private var iconSide: CGFloat = 28

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            Image(systemName: symbol)
                .font(.body.weight(.semibold))
                .foregroundStyle(tint)
                .frame(width: iconSide, height: iconSide)
                .background(tint.opacity(0.12), in: RoundedRectangle(cornerRadius: 7, style: .continuous))
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 3) {
                if let badge {
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: 6) {
                            Text(title).font(.callout.weight(.semibold)).fixedSize(horizontal: true, vertical: false)
                            StatusPill(badge.0, badge.1).fixedSize()
                        }
                        VStack(alignment: .leading, spacing: 4) {
                            Text(title).font(.callout.weight(.semibold)).fixedSize(horizontal: false, vertical: true)
                            StatusPill(badge.0, badge.1).fixedSize()
                        }
                    }
                } else {
                    Text(title).font(.callout.weight(.semibold)).fixedSize(horizontal: false, vertical: true)
                }
                Text(detail).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 0)
        }
        .padding(10)
        .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
    }
}
