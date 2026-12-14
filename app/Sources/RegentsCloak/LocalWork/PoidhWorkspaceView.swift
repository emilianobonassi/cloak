import AppKit
import CloakChat
import SwiftUI

struct PoidhWorkspaceView: View {
    let store: PoidhStore
    let connection: WorkReadConnection
    let policy: PoidhPolicyContext
    let chatAvailable: Bool
    let onExternalURL: (URL) -> Void
    let openChat: (PoidhID, String?) -> Void

    private var networkNotice: String? {
        if let msg = connection.blockMessage { return msg }
        return connection == .needsTor ? "Start Tor to read public POIDH data." : nil
    }

    var body: some View {
        let activeRead = connection.canRead ? store.pending : nil
        PoidhBrowser(
            store: store,
            connection: connection,
            policy: policy,
            networkNotice: networkNotice,
            chatAvailable: chatAvailable,
            onExternalURL: onExternalURL,
            openChat: openChat
        )
            .onChange(of: connection, initial: true) { _, next in store.connect(next) }
            .task(id: activeRead) {
                if let activeRead { await store.load(activeRead) }
            }
            .onDisappear { store.connect(.hidden) }
    }
}

struct PoidhBrowser: View {
    @Bindable var store: PoidhStore
    let connection: WorkReadConnection
    let policy: PoidhPolicyContext
    let networkNotice: String?
    let chatAvailable: Bool
    let onExternalURL: (URL) -> Void
    let openChat: (PoidhID, String?) -> Void
    @State private var withdrawalAddress = ""
    @State private var withdrawalNetwork: PoidhID.Network = .base
    private var busy: Bool { store.request != nil }

    private func scheduleDates(review: [PoidhBounty]) -> [Date] {
        let now = Date.now
        guard connection != .hidden else { return [now] }
        var dates = [now]
        if let staleAt = store.page?.received.addingTimeInterval(600), staleAt > now {
            dates.append(staleAt)
        }
        let deadlines = (review.isEmpty ? store.results : review)
            .compactMap { $0.stage == .voting && !$0.detailUnavailable ? $0.voteDeadline : nil }
            .filter { $0 > now }
        if let nextDeadline = deadlines.min() { dates.append(nextDeadline) }
        return dates.sorted()
    }

    var body: some View {
        let review = store.review
        TimelineView(.explicit(scheduleDates(review: review))) { tick in
            GeometryReader { area in
                let compact = area.size.width < 700
                VStack(spacing: 0) {
                    header(review, compact: compact, now: tick.date)
                    Divider()
                    if review.isEmpty {
                        discovery(compact: compact, now: tick.date)
                    } else if compact && review.count == 2 {
                        ScrollView(.horizontal) {
                            HStack(spacing: 0) {
                                ForEach(review) { bounty in
                                    inspector(bounty, now: tick.date).containerRelativeFrame(.horizontal)
                                }
                            }
                        }.scrollTargetBehavior(.paging)
                    } else {
                        HStack(alignment: .top, spacing: 0) {
                            ForEach(review) { bounty in
                                if bounty.id != review.first?.id { Divider() }
                                inspector(bounty, now: tick.date)
                            }
                        }
                    }
                }
            }
        }
        .buttonStyle(.cloakPush)
    }

    private func header(_ review: [PoidhBounty], compact: Bool, now: Date) -> some View {
        let count = review.count
        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 10) {
                if count > 0 {
                    Button { store.focus = nil; store.failure = nil } label: { Label("Back", systemImage: "chevron.left") }
                        .keyboardShortcut(.escape, modifiers: [])
                        .disabled(busy)
                }
                Text(count == 2 ? "Compare requirements" : count == 0 ? "Proof bounties" : "Proof requirements")
                    .font(.headline).accessibilityAddTraits(.isHeader)
                if !compact { provenance(now: now, review: review) }
                Spacer()
                if busy {
                    ProgressView().controlSize(.small)
                    Button("Cancel") { store.cancel() }
                } else if count == 0 && networkNotice == nil && !store.isLink {
                    Button(store.page == nil ? "Load bounties" : "Refresh list") { store.start(.recent) }
                        .accessibilityIdentifier("cloak.poidh.load")
                }
            }
            if compact { provenance(now: now, review: review) }
            if connection == .needsTor {
                InlineStartTorBanner(message: "Start Tor to read public POIDH data.")
            } else if case .blocked(let offline, let disallowed, _) = connection, let reason = connection.blockMessage {
                WorkBlockedBanner(offline: offline, disallowed: disallowed, message: reason, compact: compact)
            } else if let read = store.request {
                Text(verbatim: "Reading \(read.url.absoluteString)…").textSelection(.enabled)
            } else if let failure = store.failure {
                rowLayout(compact) {
                    Label("\(failure.read.label) · \(failure.reason.rawValue)", systemImage: "exclamationmark.triangle")
                    HStack {
                        if failure.reason != .oversized {
                            Button("Retry") { store.start(failure.read) }
                        }
                        Button("Dismiss") { store.failure = nil }
                    }.controlSize(.small)
                }
            } else {
                Text(count == 0
                     ? "Load up to 100 listings from poidh.xyz. Search and comparison stay on this Mac."
                     : "Loading details shares the ID with poidh.xyz. Briefs open in a fresh isolated local Chat draft. Nothing is sent automatically.")
                    .foregroundStyle(.secondary)
            }
            if compact && count == 2 { Text("Scroll sideways to compare.").font(.caption) }
        }
        .font(.callout).padding(.horizontal, 16).padding(.vertical, 12)
        .frame(maxWidth: .infinity, alignment: .leading).background(.bar)
    }

    private func provenance(now: Date, review: [PoidhBounty]) -> some View {
        let statuses = review.compactMap { store.verifications[$0.id]?.status }
        let allVerified = !review.isEmpty && statuses.count == review.count && statuses.allSatisfy { $0 == "verified" }
        let anyMismatch = statuses.contains("mismatch")
        return TMFlowLayout(spacing: 6) {
            StatusPill("Indexed", .working, symbol: "list.bullet").fixedSize()
            connection.statusPill.fixedSize()
            if let page = store.page, networkNotice != nil || store.failure != nil || now.timeIntervalSince(page.received) >= 600 {
                StatusPill("Last known · \(page.received.formatted(date: .omitted, time: .shortened))", .attention).fixedSize()
            }
            if allVerified {
                StatusPill("Chain-verified", .ready, symbol: "checkmark.shield").fixedSize()
            } else if anyMismatch {
                StatusPill("Chain mismatch", .blocked, symbol: "exclamationmark.triangle").fixedSize()
            } else {
                Text("No chain confirmation").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func rowLayout<Content: View>(_ compact: Bool, @ViewBuilder content: () -> Content) -> some View {
        let layout = compact ? AnyLayout(VStackLayout(alignment: .leading)) : AnyLayout(HStackLayout())
        return layout { content() }
    }

    @ViewBuilder private func pinSummary(compact: Bool) -> some View {
        if let pin = store.pinned {
            Text(verbatim: pin.title)
                .font(compact ? .callout : .body)
                .lineLimit(compact ? 2 : 1)
                .help(pin.title)
        } else {
            Text("Reload the list to compare.")
                .font(compact ? .callout : .body)
                .foregroundStyle(.secondary)
        }
    }

    private func discovery(compact: Bool, now: Date) -> some View {
        VStack(spacing: 0) {
            rowLayout(compact) {
                TextField(compact ? "Search or paste a POIDH link" : "Search loaded titles and requirements or paste a POIDH link", text: $store.query)
                    .textFieldStyle(.roundedBorder).accessibilityIdentifier("cloak.poidh.search")
                if !store.search.isEmpty {
                    Button("Clear") { store.query = ""; store.failure = nil }
                }
                if store.isLink {
                    if case .success(let id) = store.lookup, networkNotice == nil {
                        Button("Look up \(id.label)") { store.start(.detail(id)) }.buttonStyle(.cloakProminent)
                    }
                } else {
                    Picker("Network", selection: $store.network) {
                        Text("All networks").tag(PoidhID.Network?.none)
                        ForEach(PoidhID.Network.allCases) { network in Text(network.name).tag(Optional(network)) }
                    }.labelsHidden().fixedSize()
                }
            }
            .padding(.horizontal, 16).padding(.vertical, 10)
            .disabled(busy || (networkNotice != nil && store.page == nil))
            if let id = store.pin {
                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 8) {
                        Label(id.label, systemImage: "pin.fill").fontWeight(.medium).fixedSize()
                        if !compact { pinSummary(compact: false) }
                        Spacer(minLength: 8)
                        Button("Unpin") { store.pin = nil }.disabled(busy).fixedSize()
                    }
                    if compact { pinSummary(compact: true) }
                    if store.pinHiddenByFilter {
                        Text("\(id.label) is outside the current filters and stays pinned for comparison.")
                            .font(.caption).foregroundStyle(.secondary)
                    }
                }
                .padding(.horizontal, 16).padding(.bottom, 8)
            } else if let id = store.removedPin {
                rowLayout(compact) {
                    Text(verbatim: "\(id.label) was unpinned because it’s missing from these open results. To check its status, look up \(id.url.absoluteString)")
                        .font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
                    if networkNotice == nil {
                        Button("Look up \(id.label)") { store.start(.detail(id)) }.controlSize(.small).disabled(busy).fixedSize()
                    }
                }
                .padding(.horizontal, 16).padding(.bottom, 8)
            }
            Divider()
            if store.isLink {
                linkNotice.frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if let page = store.page {
                let results = store.results
                Form {
                    if !page.exclusions.isEmpty {
                        Label("Skipped \(page.exclusions)", systemImage: "info.circle").foregroundStyle(.secondary)
                    }
                    if results.isEmpty {
                        if page.rows.isEmpty {
                            Text("No v3 bounties to show. Refresh later or paste a POIDH link.")
                        } else {
                            Text("No matches in these listings. Try another term or network.")
                            Button("Clear filters") { store.query = ""; store.network = nil }.disabled(busy)
                        }
                    } else {
                        let countTitle = results.count == page.rows.count
                            ? (page.rows.count == 1 ? "1 listing" : "\(page.rows.count.formatted()) listings")
                            : "\(results.count.formatted()) of \(page.rows.count.formatted()) listings"
                        Section(countTitle) {
                            ForEach(results) { bounty in listing(bounty, compact: compact, now: now) }
                        }
                    }
                    Section { withdrawalDisclosure(compact: compact) }
                }
                .formStyle(.grouped).scrollContentBackground(.hidden)
            } else {
                VStack(spacing: 0) {
                    ContentUnavailableView("POIDH", systemImage: "photo.on.rectangle.angled",
                        description: Text(verbatim: store.search.isEmpty
                            ? "Browse proof bounties on Ethereum, Base and Arbitrum. Pin one to compare two side by side."
                            : "Load bounties first to search loaded titles and requirements, or paste a canonical https://poidh.xyz/… link."))
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                    Divider()
                    withdrawalDisclosure(compact: compact)
                        .padding(.horizontal, 16).padding(.vertical, 10)
                }
            }
        }
    }

    private var linkNotice: some View {
        let message = switch store.lookup {
        case .success(let id): networkNotice == nil
            ? "Look up \(id.label) directly at poidh.xyz, including voting and past bounties."
            : "Reading \(id.label) requires a connection to poidh.xyz."
        case .failure(let reason): reason.rawValue
        }
        return ContentUnavailableView("Bounty link", systemImage: "link", description: Text(verbatim: message))
    }

    private func listing(_ bounty: PoidhBounty, compact: Bool, now: Date) -> some View {
        let pinned = store.pin == bounty.id
        let layout = compact ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8)) : AnyLayout(HStackLayout(alignment: .top, spacing: 12))
        return layout {
            VStack(alignment: .leading, spacing: 5) {
                TMFlowLayout(spacing: 8, lineSpacing: 4) {
                    stage(bounty, now: now)
                    Text(bounty.id.label)
                    Text(bounty.reward).monospacedDigit().fontWeight(.semibold)
                    Text(bounty.kind)
                    Text(bounty.submissions)
                }.font(.caption)
                Text(verbatim: bounty.title).font(.headline).lineLimit(2)
                Text(verbatim: bounty.requirements.isEmpty ? "No proof description listed." : bounty.requirements)
                    .lineLimit(2).foregroundStyle(.secondary)
                if bounty.detailUnavailable {
                    Text("Details unavailable. Reload before drafting.").font(.caption)
                } else if bounty.claimCount != nil {
                    Text("Details from \(bounty.received.formatted()) · Refresh separately")
                        .font(.caption).foregroundStyle(.secondary)
                }
            }.frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 12) {
                Button(pinned ? "Unpin" : "Pin") { store.pin = pinned ? nil : bounty.id }
                    .help("Pin a bounty to compare requirements side by side.")
                    .accessibilityIdentifier("cloak.poidh.pin.\(bounty.id.network.slug).\(bounty.id.number)")
                    .accessibilityLabel("\(pinned ? "Unpin" : "Pin") \(bounty.id.label)")
                Button(store.pin == nil || pinned ? "Inspect" : "Compare") {
                    store.failure = nil
                    store.focus = bounty.id
                }
                    .accessibilityLabel("\(store.pin == nil || pinned ? "Inspect" : "Compare") \(bounty.id.label)")
                    .accessibilityIdentifier("cloak.poidh.inspect.\(bounty.id.network.slug).\(bounty.id.number)")
            }.fixedSize()
        }
        .padding(.vertical, 4).disabled(busy)
    }

    @ViewBuilder private func stage(_ bounty: PoidhBounty, now: Date) -> some View {
        if bounty.detailUnavailable {
            StatusPill("Check details", .attention).fixedSize()
        } else if bounty.stage == .voting, let deadline = bounty.voteDeadline {
            VoteStatus(deadline: deadline, tickNow: now)
        } else {
            let tone: Tone = bounty.stage == .open ? .working : bounty.stage == .voting ? .attention : .off
            StatusPill(bounty.stage.rawValue, tone).fixedSize()
        }
    }

    private func inspector(_ bounty: PoidhBounty, now: Date) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            TMFlowLayout(spacing: 8) {
                stage(bounty, now: now)
                Text(bounty.id.label).fontWeight(.semibold).fixedSize()
                if networkNotice == nil {
                    Button(bounty.claimCount == nil && !bounty.detailUnavailable ? "Load details" : "Refresh details") {
                        store.start(.detail(bounty.id))
                    }.controlSize(.small).disabled(busy).fixedSize().accessibilityLabel("Read details for \(bounty.id.label) from POIDH")
                    Button(store.verifyingIDs.contains(bounty.id) ? "Verifying…" : "Verify on chain") {
                        Task { await store.verifyOnChain(bounty, policy: policy) }
                    }
                    .controlSize(.small)
                    .disabled(busy || store.verifyingIDs.contains(bounty.id))
                    .fixedSize()
                    .accessibilityLabel("Verify \(bounty.id.label) on POIDH v3 contract")
                }
            }
            if let verification = store.verifications[bounty.id] {
                chainVerificationBanner(verification)
            } else if let err = store.verificationErrors[bounty.id] {
                Text(verbatim: "Chain check failed: \(err)").font(.caption).foregroundStyle(.secondary)
            }
            TMFlowLayout(spacing: 8, lineSpacing: 4) {
                Text(bounty.reward).fontWeight(.semibold).monospacedDigit().textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                Text(bounty.kind).foregroundStyle(.secondary)
            }
            Text("\(bounty.submissions) · Chain \(String(bounty.id.network.rawValue)) · v3 #\(String(bounty.id.contractID))")
                .font(.caption).foregroundStyle(.secondary)
            Text(bounty.claimCount == nil
                 ? "Feed only · \(bounty.received.formatted()). Check for issuer updates."
                 : "Details · \(bounty.received.formatted()). The website may list corrections.")
                .font(.caption).foregroundStyle(.secondary)
            Divider()
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    Text(verbatim: bounty.title).font(.title3.weight(.semibold))
                    if !bounty.detailUnavailable {
                        Text(bounty.decision).font(.callout).foregroundStyle(.secondary)
                    }
                    if !bounty.requirements.isEmpty {
                        Text(verbatim: bounty.requirements).fixedSize(horizontal: false, vertical: true)
                    }
                    if !bounty.issuerNotes.isEmpty {
                        Text("Issuer comments").font(.headline)
                        ForEach(bounty.issuerNotes.indices, id: \.self) { i in Text(verbatim: bounty.issuerNotes[i]) }
                    }
                    Divider()
                    Text(PoidhBounty.mediaNote).font(.callout)
                    Group {
                        if networkNotice == nil {
                            Button { onExternalURL(bounty.id.url) } label: {
                                Text(verbatim: bounty.id.url.absoluteString)
                            }
                            .buttonStyle(.link)
                            .help("Opens on poidh.xyz in your default browser after confirmation.")
                            .accessibilityLabel("Open \(bounty.id.label) on poidh.xyz in browser")
                        } else {
                            Text(verbatim: bounty.id.url.absoluteString)
                        }
                    }
                    .contextMenu { Button("Copy Link") { Clipboard.copy(bounty.id.url.absoluteString) } }
                    .environment(\.layoutDirection, .leftToRight)
                }
                .frame(maxWidth: 760, alignment: .leading)
                .padding(.bottom, 8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .textSelection(.enabled)
            }
            .scrollIndicators(.visible)
            Divider()
            if bounty.detailUnavailable {
                Text("Details unavailable. Refresh details before drafting.").foregroundStyle(.secondary)
            } else if let brief = bounty.brief {
                TMFlowLayout(spacing: 8) {
                    Button("Open unsent brief in Chat") { openChat(bounty.id, brief) }
                        .help("Opens these requirements in a fresh isolated local Chat draft. Review before sending.")
                        .buttonStyle(.cloakProminent).disabled(busy)
                        .accessibilityIdentifier("cloak.poidh.brief.\(bounty.id.network.slug).\(bounty.id.number)")
                        .accessibilityLabel("Open unsent \(bounty.id.label) proof brief in local Chat")
                    Button(store.checkingProof ? "Checking…" : "Check Proof File…") { pickProofFile(for: bounty.id) }
                        .disabled(store.checkingProof)
                        .help("Runs local EXIF/metadata scrubbing and secret/PII disclosure checks. Nothing is uploaded.")
                }
                if !chatAvailable {
                    TMFlowLayout(spacing: 8) {
                        Button("Open Chat") { openChat(bounty.id, nil) }.buttonStyle(.link).disabled(busy).fixedSize()
                            .accessibilityLabel("Open Chat without drafting for \(bounty.id.label)")
                        Text("Chat will open automatically when drafting.").foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }.font(.callout)
                }
            } else {
                Text(bounty.stage == .open ? "No proof description listed." : "Closed to new submissions.")
                    .foregroundStyle(.secondary)
            }
            if store.proofBountyID == bounty.id {
                if let report = store.proofPreflight {
                    proofPreflightBanner(report, bountyID: bounty.id)
                } else if let err = store.proofError {
                    Text(verbatim: err).font(.caption).foregroundStyle(.secondary)
                }
            }
        }
        .padding(.horizontal, 16).padding(.top, 16).padding(.bottom, 52).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    @ViewBuilder
    private func chainVerificationBanner(_ v: PoidhChainVerificationDTO) -> some View {
        let tone: Tone = v.status == "verified" ? .ready : v.status == "mismatch" ? .blocked : .attention
        let label = v.status == "verified" ? "Chain-verified" : v.status == "mismatch" ? "Chain mismatch" : "Not on chain"
        VStack(alignment: .leading, spacing: 4) {
            TMFlowLayout(spacing: 6) {
                StatusPill(label, tone, symbol: v.status == "verified" ? "checkmark.shield" : "exclamationmark.triangle").fixedSize()
                Text(verbatim: "\(v.verifiedViaTor ? "Tor" : "Direct HTTPS") · v3 \(v.contractAddress.prefix(10))…")
                    .font(.caption).foregroundStyle(.secondary)
            }
            if let stage = v.onChainStage, let eth = v.onChainAmountEth {
                Text(verbatim: "On-chain: \(stage) · \(eth)").font(.caption).monospacedDigit().foregroundStyle(.secondary)
            }
            ForEach(Array(v.mismatches.enumerated()), id: \.offset) { _, msg in
                Text(verbatim: msg).font(.caption).foregroundStyle(.red)
            }
        }
    }

    private func withdrawalDisclosure(compact: Bool) -> some View {
        DisclosureGroup("Check withdrawable ETH (v3 pull-payment)") {
            VStack(alignment: .leading, spacing: 8) {
                rowLayout(compact) {
                    TextField("0x EVM address", text: $withdrawalAddress).textFieldStyle(.roundedBorder).multilineTextAlignment(.leading)
                    Picker("Chain", selection: $withdrawalNetwork) {
                        ForEach(PoidhID.Network.allCases) { net in Text(net.name).tag(net) }
                    }.labelsHidden().fixedSize()
                    Button(store.checkingWithdrawal ? "Checking…" : "Check") {
                        Task { await store.checkPendingWithdrawals(network: withdrawalNetwork, address: withdrawalAddress, policy: policy) }
                    }
                    .disabled(store.checkingWithdrawal || networkNotice != nil || withdrawalAddress.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    .fixedSize()
                }
                if let check = store.withdrawalCheck {
                    Text(verbatim: "\(check.network.capitalized) pendingWithdrawals: \(check.amountEth) (\(check.verifiedViaTor ? "Tor" : "Direct HTTPS"))")
                        .font(.caption).monospacedDigit()
                } else if let err = store.withdrawalError {
                    Text(verbatim: err).font(.caption).foregroundStyle(.secondary)
                }
            }
        }
    }

    @ViewBuilder
    private func proofPreflightBanner(_ report: PoidhProofFileReportDTO, bountyID: PoidhID) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            TMFlowLayout(spacing: 6) {
                StatusPill(report.ready ? "Proof clean" : "Disclosure blocked", report.ready ? .ready : .blocked).fixedSize()
                Text(verbatim: "\(report.fileName) (\(report.format)) · SHA-256 \(report.scrubbedSha256.prefix(12))…")
                    .font(.caption).foregroundStyle(.secondary)
                if report.ready, let src = store.proofSourcePath {
                    Button("Save Scrubbed Copy…") { saveScrubbedProofCopy(for: bountyID, sourcePath: src, suggestedName: report.fileName) }
                        .controlSize(.small).fixedSize()
                }
            }
            if !report.metadataReport.removedFields.isEmpty {
                Text(verbatim: "Stripped metadata: \(report.metadataReport.removedFields.joined(separator: ", "))")
                    .font(.caption).foregroundStyle(.secondary)
            }
            if let exported = report.exportedPath {
                Text(verbatim: "Saved scrubbed copy: \(exported)").font(.caption).foregroundStyle(.secondary)
            }
            ForEach(Array(report.blockers.enumerated()), id: \.offset) { _, blocker in
                Text(verbatim: blocker).font(.caption).foregroundStyle(.red)
            }
        }
    }

    private func pickProofFile(for bountyID: PoidhID) {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        if panel.runModal() == .OK, let url = panel.url {
            Task { await store.preflightProofFile(for: bountyID, sourcePath: url.path, policy: policy) }
        }
    }

    private func saveScrubbedProofCopy(for bountyID: PoidhID, sourcePath: String, suggestedName: String) {
        let panel = NSSavePanel()
        panel.nameFieldStringValue = "scrubbed-\(suggestedName)"
        if panel.runModal() == .OK, let dest = panel.url {
            Task { await store.preflightProofFile(for: bountyID, sourcePath: sourcePath, exportPath: dest.path, policy: policy) }
        }
    }
}

private struct VoteStatus: View {
    let deadline: Date
    let tickNow: Date
    @State private var now = Date.now

    var body: some View {
        let current = max(now, tickNow)
        StatusPill(current >= deadline ? "Vote deadline passed" : PoidhBounty.Stage.voting.rawValue, .attention)
            .fixedSize()
            .task(id: deadline) {
                now = .now
                let interval = deadline.timeIntervalSince(now)
                if interval > 0, interval.isFinite {
                    do {
                        try await Task.sleep(for: .seconds(min(interval, 86_400 * 365)))
                        now = .now
                    } catch { /* The record changed or left the screen. */ }
                }
            }
    }
}
