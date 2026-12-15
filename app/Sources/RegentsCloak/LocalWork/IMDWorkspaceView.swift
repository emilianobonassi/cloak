import CloakChat
import CloakSupervisor
import SwiftUI

struct IMDWorkspaceView: View {
    @Bindable var store: IMDStore
    let settings: AppSettings
    let supervisor: Supervisor
    let connection: IMDConnection
    let chatAvailable: Bool
    let onExternalURL: (URL) -> Void
    let openDraft: (String) -> Void

    @State private var input = ""
    @State private var watchInput = ""
    @State private var requestKind = "report"
    @State private var requestBrief = ""
    @State private var requestSourceURL = ""
    @State private var requestGoalSteps: UInt32 = 4
    @State private var mainnetOptIn = false
    @State private var secondaryRPCURL = ""
    @State private var pendingProposalAutoCheck = false
    @State private var settingsWatchLimit = 25
    @State private var findingsLimit = 25
    @State private var expandedSections: Set<String> = []
    @ScaledMetric(relativeTo: .body) private var actionButtonCap: CGFloat = 200
    @Environment(\.layoutDirection) private var layoutDirection

    private var policyContext: IMDStore.PolicyContext {
        IMDStore.PolicyContext(
            dataDir: Launch.layout.support.path,
            securityProfile: settings.effectiveSecurityProfile.rawValue,
            offline: settings.offlineSessionEnforced,
            viaTor: settings.tokenTor,
            torProxy: supervisor.torSocket
        )
    }

    private var isReadSection: Bool { store.section == .workers || store.section == .activity }

    private var disclosureFingerprint: [String] {
        let p = settings.activeProjectProfile
        let folders = ProjectProfileResolver.effectiveApprovedFolders(
            active: p, globalFolders: settings.localApprovedFolders
        )
        return [
            requestKind, requestBrief, requestSourceURL, "\(requestGoalSteps)", settings.doorPrivateTerms,
            p?.id.uuidString ?? "", p?.name ?? "", p?.privateTerms ?? "", p?.localNotes ?? "",
            "\(settings.localUseMemory):\(settings.localSyncHermesMemory)",
        ] + folders
    }

    var body: some View {
        // +0.25s epsilon prevents TimelineView vsync from freezing stale/cooldown UI (SM-3).
        let dates = [
            Date.now,
            activeSnapshot?.asOf.addingTimeInterval(60.25),
            store.retryAfter?.addingTimeInterval(0.25),
            store.preparedQuote.map { Date(timeIntervalSince1970: TimeInterval($0.review.expiresAt)).addingTimeInterval(0.25) },
        ].compactMap { $0 }.sorted()
        TimelineView(.explicit(dates)) { context in
            screen(at: context.date)
        }
        .onChange(of: connection, initial: true) { _, _ in syncConnection() }
        .onChange(of: policyContext) { _, _ in syncConnection() }
        .onChange(of: store.route) { _, _ in input = "" }
        .onChange(of: store.draftCheck) { _, _ in findingsLimit = 25 }
        .onChange(of: disclosureFingerprint) { _, _ in
            store.clearDraftCheck()
            if pendingProposalAutoCheck {
                pendingProposalAutoCheck = false
                store.runDraftDisclosureCheck(
                    outputKind: requestKind, brief: requestBrief,
                    publicSourceURL: requestSourceURL, settings: settings
                )
            }
        }
        .onDisappear { store.connect(.hidden, policy: policyContext) }
    }

    private func syncConnection() {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if BreakUIStore.shared.isActive { return }
        #endif
        store.connect(connection, policy: policyContext)
    }

    private var activeSnapshot: IMDSnapshot? {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let fixture = BreakUIStore.shared.imdSnapshot { return fixture }
        #endif
        return store.snapshot
    }

    private func screen(at now: Date) -> some View {
        VStack(spacing: 0) {
            header(at: now)
            Divider()
            Form {
                banners(at: now)
                if store.section == .request || store.section == .activity {
                    IMDPinnedPaidBanner(store: store, onLoadProposal: loadProposalForReview)
                }
                switch store.section {
                case .workers: workersTab(at: now)
                case .request: requestTab(at: now)
                case .activity: activityTab(at: now)
                case .settings: settingsTab
                }
            }
            .formStyle(.grouped)
            .scrollContentBackground(.hidden)
            .contentMargins(.top, 8, for: .scrollContent)
            .textSelection(.enabled)
            .id("\(store.section.rawValue):\(String(describing: store.route))")
        }
    }

    @ViewBuilder
    private func banners(at now: Date) -> some View {
        if case .blocked(let offline, let disallowed, _) = connection,
           let reason = connection.blockMessage {
            Section {
                WorkBlockedBanner(offline: offline, disallowed: disallowed, message: reason)
            }
        } else if connection == .needsTor {
            Section {
                InlineStartTorBanner(
                    message: "Start Tor to read public IMD data.",
                    supervisor: supervisor,
                    settings: settings
                )
            }
        }
        if isReadSection, let date = store.retryAfter, date > now {
            Section {
                let until = date.formatted(date: .omitted, time: .standard)
                iconBanner("IMD paused reads until \(until).", systemImage: "clock", color: .primary).monospacedDigit()
            }
        } else if isReadSection, let failure = store.failure, !store.loading {
            Section { iconBanner(failure, systemImage: "exclamationmark.triangle") }
        }
    }

    private func header(at now: Date) -> some View {
        let stalePill: CalmStatusLabel? = isReadSection ? activeSnapshot.flatMap { snap in
            isStale(snap, at: now)
                ? CalmStatusLabel(snap.fromCache ? "Cached" : "Last known", .attention)
                : nil
        } : nil
        let pills = AdaptiveSplitRow(spacing: 6, minSpacer: nil) {
            HStack(spacing: 6) {
                Text("IMD").font(.headline)
                CalmStatusLabel("Public", .off, symbol: "globe")
            }
        } trailing: {
            HStack(spacing: 6) {
                connection.statusPill
                if let stalePill { stalePill }
            }
        }
        let controls = TMFlowLayout(spacing: 8) {
            if let snap = activeSnapshot {
                if snap.asOf.timeIntervalSince1970 >= 1_577_836_800 {
                    Text(snap.asOf, format: .dateTime.year().month().day().hour().minute().second())
                        .font(.caption).monospacedDigit().foregroundStyle(.secondary)
                } else {
                    Text("Time unknown").font(.caption).foregroundStyle(.secondary)
                }
            }
            if store.loading {
                ProgressView().controlSize(.small)
                Button("Cancel", action: store.cancel).buttonStyle(.cloakPush).fixedSize()
            } else {
                Button(store.failure == nil ? "Refresh" : "Retry", action: store.refresh)
                    .buttonStyle(.cloakPush).fixedSize()
                    .disabled(!store.canRead(at: now))
                    .accessibilityIdentifier("cloak.imd.refresh")
            }
        }
        let sections = AdaptiveSegmentedPicker(title: "IMD section", selection: $store.section) {
            ForEach(IMDSection.allCases) { Text($0.title).tag($0) }
        }.accessibilityIdentifier("cloak.imd.section")

        return VStack(alignment: .leading, spacing: 10) {
            if isReadSection {
                AdaptiveSplitRow { pills } trailing: { controls }
            } else {
                pills
            }
            if isReadSection,
               let parent = store.path.dropLast().last {
                AdaptiveSplitRow { sections } trailing: {
                    HStack(spacing: 6) {
                        Button(action: store.back) {
                            Label {
                                Text(verbatim: parent.title).lineLimit(1).truncationMode(.middle)
                            } icon: { Image(systemName: "chevron.backward") }
                        }
                        .buttonStyle(.cloakPush).frame(maxWidth: actionButtonCap)
                        .help(Text(verbatim: parent.title))
                        .keyboardShortcut("[", modifiers: .command)
                        .accessibilityLabel(Text(verbatim: "Back to \(parent.title)"))
                        Text(verbatim: store.route.title)
                            .font(.headline).lineLimit(1).truncationMode(.middle)
                            .help(Text(verbatim: store.route.title))
                    }
                }
            } else {
                sections
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
    }

    private func isStale(_ snapshot: IMDSnapshot, at date: Date) -> Bool {
        !store.available || store.failure != nil || snapshot.stale(at: date)
    }

    @ViewBuilder
    private func watchedListRows(at now: Date, route: IMDRoute, section: String, subtitleSuffix: String) -> some View {
        let limit = store.limit(for: route, section: section)
        ForEach(store.watchlist.prefix(limit)) { item in
            let title = item.label ?? (item.kind == "seat" ? "Seat #\(item.value)" : item.value)
            let kindLabel = item.kind == "wallet" ? "Watched wallet" : "Watched seat"
            row(
                title, "\(kindLabel) · \(subtitleSuffix)", "Watching", .off, item.route,
                at: now, middleTruncateTitle: item.kind == "wallet"
            )
        }
        PagedListFooter(total: store.watchlist.count, visible: limitBinding(for: route, section: section), step: 25, noun: "targets")
    }

    @ViewBuilder
    private func workersTab(at now: Date) -> some View {
        if store.path.count == 1 {
            Section {
                AdaptiveSplitRow(minSpacer: nil) {
                    Button("Watch a wallet or seat") { store.section = .settings }
                        .buttonStyle(.cloakPush).fixedSize()
                } trailing: {
                    Button("Hire the swarm") { store.section = .request }
                        .buttonStyle(.cloakProminent).fixedSize()
                }
                captionNote("No wallet key needed to watch and no worker NFT needed to hire. Remote workers reserve 0 local RAM.")
            }
            if !store.watchlist.isEmpty {
                Section {
                    watchedListRows(at: now, route: .workers, section: "__watched__", subtitleSuffix: "0 local RAM")
                } header: {
                    Text(verbatim: "Watched (\(store.watchlist.count.formatted()))").monospacedDigit()
                }
            }
            lookup(at: now).disabled(!store.canInspect(at: now))
        }
        snapshotBody(at: now)
    }

    @ViewBuilder
    private func activityTab(at now: Date) -> some View {
        if store.path.count == 1 {
            Section {
                AdaptiveSegmentedPicker(title: "Activity filter", selection: $store.activityFilter) {
                    ForEach(IMDActivityFilter.allCases) { Text($0.rawValue).tag($0) }
                }
            }
            lookup(at: now).disabled(!store.canInspect(at: now))
        }
        snapshotBody(at: now)
    }

    @ViewBuilder
    private func requestTab(at now: Date) -> some View {
        let handoffURL = store.draftCheck.flatMap { $0.disclosureScan.passed ? URL(string: $0.browserHandoffUrl) : nil }
        let overLimit = requestBrief.count > 8_000
        let urlBind = Binding(get: { requestSourceURL }, set: { requestSourceURL = String($0.prefix(1_024)) })
        let briefBind = Binding(get: { requestBrief }, set: { requestBrief = String($0.prefix(8_192)) })
        Section("Prepare an IMD request") {
            Picker("Output type", selection: $requestKind) {
                Text("Sourced report").tag("report")
                Text("Website").tag("website")
                Text("Bounded research goal (research-only)").tag("research_goal")
            }
            TextField("Public source URL (optional https://)", text: urlBind)
                .textFieldStyle(.roundedBorder).environment(\.layoutDirection, .leftToRight)
            VStack(alignment: .trailing, spacing: 3) {
                TextEditor(text: briefBind)
                    .font(.body).frame(minHeight: 110, maxHeight: 280)
                    .cloakTextWell(cornerRadius: 6).accessibilityLabel("Request brief")
                Text(verbatim: "\(requestBrief.count.formatted()) / 8,000")
                    .font(.caption2.monospacedDigit()).foregroundStyle(overLimit ? .red : .secondary)
            }
            AdaptiveSplitRow(minSpacer: nil) {
                Button("Run Disclosure Check") {
                    store.runDraftDisclosureCheck(
                        outputKind: requestKind, brief: requestBrief,
                        publicSourceURL: requestSourceURL, settings: settings
                    )
                }
                .buttonStyle(.cloakProminent).fixedSize()
                .disabled(requestBrief.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || overLimit)
            } trailing: {
                if let handoffURL {
                    Button { onExternalURL(handoffURL) } label: {
                        HStack(spacing: 4) {
                            Text("Open on explorer.imd.fun")
                            Image(systemName: "arrow.up.right")
                                .font(.caption2.weight(.semibold))
                                .flipsForRightToLeftLayoutDirection(true)
                                .accessibilityHidden(true)
                        }
                    }
                    .buttonStyle(.cloakPush).fixedSize()
                }
            }
            if let err = store.draftError {
                iconBanner(err, systemImage: "exclamationmark.triangle", color: .red)
            }
            if let check = store.draftCheck {
                let count = check.disclosureScan.findings.count.formatted()
                CalmStatusLabel(
                    check.disclosureScan.passed ? "Disclosure check passed" : "Disclosure findings (\(count))",
                    check.disclosureScan.passed ? .ready : .blocked
                )
                captionNote(check.boundaryNotice)
                ForEach(Array(check.disclosureScan.findings.prefix(findingsLimit).enumerated()), id: \.offset) { _, finding in
                    Text(verbatim: "• \(finding)").font(.caption).foregroundStyle(.red)
                        .fixedSize(horizontal: false, vertical: true)
                }
                PagedListFooter(total: check.disclosureScan.findings.count, visible: $findingsLimit, step: 25, noun: "findings")
            }
            captionNote("Cloak checks your brief locally before opening explorer.imd.fun or running paid preflight.")
        }
        IMDPaidCheckoutSection(
            store: store,
            settings: settings,
            outputKind: requestKind,
            brief: requestBrief,
            publicSourceURL: requestSourceURL,
            goalSteps: $requestGoalSteps,
            mainnetOptIn: $mainnetOptIn,
            rpcURL: secondaryRPCURL,
            now: now
        )
    }

    private func loadProposalForReview(_ prop: IMDRequestProposal) {
        let sameInputs = requestKind == prop.outputKind
            && requestBrief == prop.brief
            && requestSourceURL == (prop.publicSourceUrl ?? "")
            && requestGoalSteps == (prop.goalBounds?.maxSteps ?? 4)
        store.activeProposalID = prop.proposalId
        store.section = .request
        if sameInputs {
            store.runDraftDisclosureCheck(
                outputKind: requestKind, brief: requestBrief,
                publicSourceURL: requestSourceURL, settings: settings
            )
        } else {
            pendingProposalAutoCheck = true
            requestKind = prop.outputKind
            requestBrief = prop.brief
            requestSourceURL = prop.publicSourceUrl ?? ""
            requestGoalSteps = prop.goalBounds?.maxSteps ?? 4
        }
    }

    @ViewBuilder
    private var settingsTab: some View {
        let watchBind = Binding(get: { watchInput }, set: { watchInput = String($0.prefix(256)) })
        let watchValid = IMDRoute.lookup(watchInput)?.isWatchTarget == true
        let submitWatch = {
            guard watchValid else { return }
            let trimmed = watchInput.trimmingCharacters(in: .whitespacesAndNewlines)
            watchInput = ""
            store.addWatchTarget(trimmed)
        }
        Section("Watched wallets & seats (no key required)") {
            AdaptiveSplitRow(minSpacer: nil) {
                TextField("0x address or #seat", text: watchBind).textFieldStyle(.roundedBorder)
                    .environment(\.layoutDirection, .leftToRight)
                    .onSubmit(submitWatch)
            } trailing: {
                Button("Watch", action: submitWatch)
                    .buttonStyle(.cloakProminent).fixedSize()
                    .disabled(!watchValid)
            }
            if let err = store.watchError {
                iconBanner(err, systemImage: "exclamationmark.triangle", color: .red).font(.caption)
            }
            if store.watchlist.isEmpty {
                Text("No saved wallets or seats yet.").foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            } else {
                ForEach(store.watchlist.prefix(settingsWatchLimit)) { entry in
                    let rawVal = entry.kind == "seat" ? "Seat #\(entry.value)" : entry.value
                    AdaptiveSplitRow(leadingMinWidth: 160) {
                        VStack(alignment: .leading, spacing: 2) {
                            if let lbl = entry.label?.trimmingCharacters(in: .whitespacesAndNewlines), !lbl.isEmpty {
                                Text(verbatim: lbl).font(.callout.weight(.medium)).lineLimit(1).help(lbl)
                            }
                            Text(verbatim: rawVal).font(.callout.monospaced()).lineLimit(1).truncationMode(.middle)
                                .textSelection(.enabled).help(entry.value).environment(\.layoutDirection, .leftToRight)
                            captionNote("Public watch · 0 keys · 0 local RAM").monospacedDigit()
                        }
                    } trailing: {
                        Button("Remove") { store.removeWatchTarget(entry) }
                            .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
                    }
                }
                PagedListFooter(total: store.watchlist.count, visible: $settingsWatchLimit, step: 25, noun: "targets")
            }
        }
        IMDWalletSettingsSection(
            store: store,
            rpcURL: $secondaryRPCURL,
            mainnetOptIn: $mainnetOptIn
        )
        Section("Four IMD identities") {
            kvRow("1. Watched targets", "\(store.watchlist.count.formatted()) saved · public only", monospacedDigits: true)
            kvRow("2. Owner control", "Unavailable until IMD enables third-party app links")
            kvRow(
                "3. Paid requester wallet",
                store.walletStatus?.address ?? "Not created yet — create in Paid requester wallet above",
                ltr: store.walletStatus?.address != nil
            )
            kvRow("4. Local worker", "Unavailable pending IMD package licensing")
        }
        Section("Protocol & capability diagnostics") {
            kvRow("API host", "api.imd.fun (fixed, redirects disabled)", ltr: true)
            if let proto = store.versionProtocol {
                let commit = store.versionCommit.map { String($0.prefix(12)) } ?? "Build unknown"
                kvRow("Protocol", "\(proto) · \(commit)", monospacedDigits: true, ltr: true)
            }
            kvRow("Advertised actions", store.capabilities?.summary ?? "Unavailable")
            if let unknown = store.capabilities?.unknownServerActions, !unknown.isEmpty {
                let extra = unknown.count > 8 ? " +\((unknown.count - 8).formatted()) more" : ""
                kvRow("Ignored unknown actions", unknown.prefix(8).joined(separator: ", ") + extra)
            }
            captionNote("IMD reports public activity. Cloak does not verify ownership, admission, runtime access, payment or transaction finality.")
        }
    }

    @ViewBuilder
    private func snapshotBody(at now: Date) -> some View {
        if let snapshot = activeSnapshot {
            if store.path.count > 1 { review(snapshot, at: now) }
            renderPage(snapshot.page, at: now)
        } else if store.loading {
            Section {
                Text(verbatim: "Reading \(store.route.title) from IMD…").foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        } else if store.failure == nil {
            Section { Text("No snapshot yet.").foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
        }
    }

    private func lookup(at now: Date) -> some View {
        let workers = store.section == .workers
        let next = IMDRoute.lookup(input)
        let hint = workers ? "Seat #, 0x address, or job/goal link" : "Job ID, Explorer link, or #seat"
        let clamped = Binding(get: { input }, set: { input = String($0.prefix(256)) })
        return Section {
            AdaptiveSplitRow(minSpacer: nil) {
                TextField(hint, text: clamped, prompt: Text(hint))
                    .labelsHidden().textFieldStyle(.roundedBorder)
                    .environment(\.layoutDirection, .leftToRight)
                    .accessibilityIdentifier("cloak.imd.lookup")
                    .onSubmit {
                        if store.canInspect(at: now), let next { input = ""; store.show(next) }
                    }
            } trailing: {
                HStack(spacing: 8) {
                    if !input.isEmpty { Button("Clear") { input = "" }.controlSize(.small).fixedSize() }
                    Button(workers ? "Inspect" : "View") { if let next { input = ""; store.show(next) } }
                        .buttonStyle(.cloakProminent).fixedSize().disabled(next == nil)
                }
            }
            captionNote(
                (!input.isEmpty && next == nil)
                    ? "Enter a seat #, 42-char 0x address, job UUID, or canonical explorer.imd.fun link."
                    : "Public lookups go to api.imd.fun and auto-route without a wallet connection."
            )
        }
    }

    private func review(_ snapshot: IMDSnapshot, at now: Date) -> some View {
        let summaryText = localizeTimestamps(snapshot.summary)
        return Section {
            ResponsiveActionRow(alignment: .top, minWidth: 180) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(verbatim: summaryText).font(.callout.weight(.medium)).monospacedDigit()
                        .fixedSize(horizontal: false, vertical: true)
                        .help(summaryText == snapshot.summary ? "" : snapshot.summary)
                    if let previous = snapshot.previous {
                        let prevText = localizeTimestamps(previous)
                        Text(verbatim: "Previously · \(prevText)").font(.caption).monospacedDigit()
                            .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            .help(prevText == previous ? "" : previous)
                    }
                }
            } actions: {
                Button("Draft in Chat") { openDraft(snapshot.draft(stale: isStale(snapshot, at: now))) }
                    .buttonStyle(.cloakPush).fixedSize()
                    .help("Opens an isolated unsent status review in local Chat without public text or identifiers.")
                    .accessibilityIdentifier("cloak.imd.draft")
            }
            if !chatAvailable {
                AdaptiveSplitRow(spacing: 6, minSpacer: nil) {
                    captionNote("Chat will open automatically when drafting.")
                } trailing: {
                    Button("Open Chat") { AppDelegate.current?.showChat() }.buttonStyle(.link).font(.caption).fixedSize()
                }
            }
        }
    }

    @ViewBuilder
    private func renderPage(_ page: IMDPageView, at now: Date) -> some View {
        if store.route == .activity && store.activityFilter == .mine {
            IMDMineOrdersSection(store: store, canInspect: store.canInspect(at: now))
        } else if store.route == .activity && store.activityFilter == .watching {
            if store.watchlist.isEmpty {
                Section("Watched activity") {
                    Text("Add a watched wallet or seat in Wallet & Settings to inspect watched targets.")
                        .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    Button("Open Wallet & Settings") { store.section = .settings }.buttonStyle(.cloakPush).fixedSize()
                }
            } else {
                Section {
                    watchedListRows(at: now, route: store.route, section: "__watching__", subtitleSuffix: "inspect recent work")
                    captionNote("Public listings omit wallet and seat IDs. Open a watched target above to review its work.")
                } header: {
                    Text(verbatim: "Watched targets (\(store.watchlist.count.formatted()))").monospacedDigit()
                }
            }
        } else {
            ForEach(Array(page.sections.enumerated()), id: \.offset) { idx, sec in
                let key = "\(idx):\(sec.title)"
                if sec.collapsible {
                    let secID = "\(store.route):\(key)"
                    let open = Binding(
                        get: { expandedSections.contains(secID) },
                        set: { if $0 { expandedSections.insert(secID) } else { expandedSections.remove(secID) } }
                    )
                    Section {
                        DisclosureHeader(sec.title, isExpanded: open)
                        if open.wrappedValue { sectionBody(sec, at: now, sectionKey: key) }
                    }
                } else {
                    Section {
                        sectionBody(sec, at: now, sectionKey: key)
                    } header: { Text(verbatim: sec.title).monospacedDigit() }
                }
            }
        }
    }

    @ViewBuilder
    private func sectionBody(_ sec: IMDPageSection, at now: Date, sectionKey: String) -> some View {
        let limit = store.limit(for: store.route, section: sectionKey)
        if let headline = sec.headline {
            let loc = localizeTimestamps(headline)
            Text(verbatim: loc).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                .help(loc == headline ? "" : headline)
        }
        if let progress = sec.progress { progressBar(progress) }
        ForEach(Array(sec.facts.enumerated()), id: \.offset) { _, fact in
            if let tone = fact.tone {
                AdaptiveSplitRow {
                    Text(verbatim: fact.label).fixedSize(horizontal: false, vertical: true)
                } trailing: {
                    CalmStatusLabel(fact.value, tone.tone)
                }
            } else if fact.copyable {
                copyableRow(fact.label, fact.value, copyable: true)
            } else {
                let loc = localizeTimestamps(fact.value)
                kvRow(fact.label, loc, monospacedDigits: true, tooltip: loc == fact.value ? nil : fact.value)
            }
        }
        if sec.rows.isEmpty, let empty = sec.emptyText {
            Text(verbatim: empty).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        } else {
            ForEach(Array(sec.rows.prefix(limit).enumerated()), id: \.offset) { _, item in
                VStack(alignment: .leading, spacing: 3) {
                    row(
                        item.title, item.detail, item.status, item.tone.tone, item.target,
                        at: now, fullTitle: item.fullTitle, middleTruncateTitle: item.middleTruncate
                    )
                    if let label = item.copyLabel {
                        copyableRow(label, item.copyValue ?? "Unavailable", copyable: item.copyValue != nil)
                    }
                }
            }
            PagedListFooter(total: sec.rows.count, visible: limitBinding(for: store.route, section: sectionKey), step: 25)
        }
        if let footer = sec.footer { captionNote(footer) }
    }

    @ViewBuilder
    private func progressBar(_ p: IMDProgress) -> some View {
        if p.total > 0 {
            let clamped = min(p.accepted, p.total), over = p.accepted > p.total
            ProgressView(value: Double(clamped), total: Double(p.total)) {
                Text(verbatim: "\(p.unit.capitalized) accepted")
            } currentValueLabel: {
                Text(verbatim: "\(p.accepted.formatted()) of \(p.total.formatted())\(over ? " (over target)" : "")")
                    .monospacedDigit().foregroundStyle(over ? .orange : .secondary)
            }
            .tint(over ? .orange : .accentColor)
        }
    }

    private func limitBinding(for route: IMDRoute, section: String) -> Binding<Int> {
        Binding(get: { store.limit(for: route, section: section) }, set: { store.setLimit($0, for: route, section: section) })
    }

    private func localizeTimestamps(_ text: String) -> String {
        guard text.contains(" UTC") else { return text }
        return text.replacing(/\b(\d{4}-\d{2}-\d{2}) (\d{2}:\d{2}:\d{2}) UTC\b/) { m in
            imdDate("\(m.1)T\(m.2)Z")?.formatted(date: .abbreviated, time: .shortened) ?? String(m.0)
        }
    }

    private func captionNote(_ text: String) -> some View {
        Text(verbatim: text).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
    }

    private func iconBanner(_ text: String, systemImage: String, color: Color = .secondary) -> some View {
        Label {
            Text(verbatim: text).fixedSize(horizontal: false, vertical: true)
        } icon: { Image(systemName: systemImage) }
        .foregroundStyle(color)
    }

    private func kvRow(_ label: String, _ value: String, monospacedDigits: Bool = false, ltr: Bool = false, tooltip: String? = nil) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(verbatim: label).font(.caption).foregroundStyle(.secondary)
            Group { if monospacedDigits { Text(verbatim: value).monospacedDigit() } else { Text(verbatim: value) } }
                .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                .help(tooltip ?? "").environment(\.layoutDirection, ltr ? .leftToRight : layoutDirection)
        }.padding(.vertical, 1)
    }

    private func copyableRow(_ label: String, _ value: String, copyable: Bool = true) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack {
                Text(verbatim: label).font(.caption).foregroundStyle(.secondary)
                Spacer()
                if copyable { CopyButton("Copy \(label)", side: 22, text: value) }
            }
            Text(verbatim: value).font(.caption.monospaced()).textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true).environment(\.layoutDirection, .leftToRight)
        }.padding(.vertical, 1)
    }

    private func row(
        _ title: String, _ detail: String, _ status: String, _ tone: Tone, _ target: IMDRoute?,
        at now: Date, fullTitle: Bool = false, middleTruncateTitle: Bool = false
    ) -> some View {
        let displayTitle = title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? "Untitled" : title
        let detailText = localizeTimestamps(detail)
        return ResponsiveActionRow(alignment: .firstTextBaseline, minWidth: 180) {
            VStack(alignment: .leading, spacing: 3) {
                Text(verbatim: displayTitle)
                    .lineLimit(fullTitle ? nil : (middleTruncateTitle ? 1 : 2))
                    .truncationMode(middleTruncateTitle ? .middle : .tail)
                    .fixedSize(horizontal: false, vertical: fullTitle)
                    .environment(\.layoutDirection, middleTruncateTitle ? .leftToRight : layoutDirection)
                    .help(Text(verbatim: displayTitle))
                Text(verbatim: detailText).font(.caption).monospacedDigit().foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true).help(detailText == detail ? "" : detail)
            }
        } actions: {
            AdaptiveSplitRow(spacing: 6, minSpacer: nil) {
                CalmStatusLabel(status, tone)
            } trailing: {
                if let target {
                    let label = displayTitle == target.title ? "Inspect" : target.title
                    Button { store.show(target) } label: {
                        Text(verbatim: label).lineLimit(1).truncationMode(.middle)
                    }
                    .buttonStyle(.cloakPush).controlSize(.small)
                    .frame(minWidth: 0, maxWidth: actionButtonCap).fixedSize(horizontal: false, vertical: true)
                    .disabled(!store.canInspect(at: now))
                    .help(Text(verbatim: "Inspect \(target.title)"))
                    .accessibilityLabel(Text(verbatim: "Inspect \(target.title) · \(displayTitle)"))
                }
            }
        }
        .padding(.vertical, 2)
    }
}
