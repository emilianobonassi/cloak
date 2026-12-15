import AppKit
import CloakChat
import SwiftUI

struct PoidhWorkspaceView: View {
    let store: PoidhStore
    let projectID: UUID?
    let connection: WorkReadConnection
    let policy: PoidhPolicyContext
    let readLiveContext: @MainActor () -> PoidhLiveAuthContext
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
            projectID: projectID,
            connection: connection,
            policy: policy,
            readLiveContext: readLiveContext,
            networkNotice: networkNotice,
            chatAvailable: chatAvailable,
            onExternalURL: onExternalURL,
            openChat: openChat
        )
            .onChange(of: projectID, initial: true) { _, id in store.proofProjectID = id }
            .onChange(of: connection, initial: true) { _, next in
                store.liveContextProvider = readLiveContext
                store.connect(next)
            }
            .task(id: activeRead) {
                if let activeRead { await store.load(activeRead) }
            }
            .task(id: policy.dataDir) {
                await store.refreshWalletStatus(policy: policy)
            }
            .onDisappear { store.connect(.hidden) }
    }
}

struct PoidhBrowser: View {
    @Bindable var store: PoidhStore
    let projectID: UUID?
    let connection: WorkReadConnection
    let policy: PoidhPolicyContext
    let readLiveContext: @MainActor () -> PoidhLiveAuthContext
    let networkNotice: String?
    let chatAvailable: Bool
    let onExternalURL: (URL) -> Void
    let openChat: (PoidhID, String?) -> Void
    @State private var withdrawalAddress = ""
    @State private var withdrawalNetwork: PoidhID.Network = .base
    @State private var walletNetwork: PoidhID.Network = .base
    @State private var activeActionSheet: PoidhActionSheetMode?
    @State private var opsVisibleLimit = 10
    @State private var visibleLimit = 50
    @State private var compactCompareIndex = 0
    @State private var noteLimits: [PoidhID: Int] = [:]
    @State private var expandedBodies: Set<String> = []
    private var busy: Bool { store.request != nil }
    private var validWithdrawalAddress: Bool { withdrawalAddress.trimmingCharacters(in: .whitespacesAndNewlines).wholeMatch(of: /0x[0-9A-Fa-f]{40}/) != nil }
    private func validDate(_ d: Date) -> Date? { d.timeIntervalSince1970 >= 1_577_836_800 ? d : nil }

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
                        Picker("Compare bounty", selection: $compactCompareIndex) {
                            Text("Pinned").tag(0); Text("Focused").tag(1)
                        }.pickerStyle(.segmented).labelsHidden().padding(.horizontal, 16).padding(.vertical, 8)
                        inspector(review[min(compactCompareIndex, 1)], now: tick.date)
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
        .onChange(of: store.query) { _, _ in visibleLimit = 50 }
        .onChange(of: store.network) { _, _ in visibleLimit = 50 }
        .onChange(of: store.focus) { _, _ in
            compactCompareIndex = 0
            store.clearProof()
        }
        .onChange(of: policy) { _, _ in store.clearProof() }
        .sheet(item: $activeActionSheet) { sheetMode in
            PoidhTransactionReviewSheet(
                store: store,
                mode: sheetMode,
                policy: policy,
                connection: connection,
                readLiveContext: readLiveContext
            )
        }
    }

    private func header(_ review: [PoidhBounty], compact: Bool, now: Date) -> some View {
        let count = review.count
        return VStack(alignment: .leading, spacing: 8) {
            AdaptiveSplitRow(spacing: 10) {
                HStack(spacing: 10) {
                    if count > 0 {
                        Button { store.focus = nil; store.failure = nil } label: { Label("Back", systemImage: "chevron.backward") }
                            .keyboardShortcut(.escape, modifiers: []).disabled(busy).fixedSize()
                    }
                    Text(count == 2 ? "Compare requirements" : count == 0 ? "Proof bounties" : "Proof requirements")
                        .font(.headline).accessibilityAddTraits(.isHeader)
                    if !compact { provenance(now: now, review: review) }
                }
            } trailing: {
                HStack(spacing: 8) {
                    if busy {
                        ProgressView().controlSize(.small)
                        Button("Cancel read") { store.cancel() }.fixedSize()
                            .accessibilityHint("Stops the public read. Any file save continues.")
                    } else if count == 0 && networkNotice == nil && !store.isLink {
                        Button("New Bounty…") { activeActionSheet = .createBounty(draft: nil) }
                            .fixedSize()
                        Button(store.page == nil ? "Load bounties" : "Refresh list") { store.start(.recent) }
                            .fixedSize().accessibilityIdentifier("cloak.poidh.load")
                    }
                }
            }
            if compact { provenance(now: now, review: review) }
            if let save = store.saves.notice(for: projectID) {
                let status = switch save.state {
                case .preparing: "Preparing copy…"
                case .saving: "Saving copy…"
                case .finished(let message): message
                }
                AdaptiveSplitRow(alignment: .top) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(verbatim: "\(save.bounty.label) · \(status)")
                            .fixedSize(horizontal: false, vertical: true)
                        Text(verbatim: save.destination).lineLimit(1).truncationMode(.middle)
                            .environment(\.layoutDirection, .leftToRight).help(save.destination)
                    }.font(.caption).accessibilityElement(children: .combine)
                } trailing: {
                    if store.savingProof {
                        ProgressView().controlSize(.small).accessibilityLabel("\(status) \(save.bounty.label)")
                    } else {
                        Button("Dismiss save result") { store.saves.dismiss(for: projectID) }
                            .controlSize(.small).accessibilityLabel("Dismiss save result for \(save.bounty.label)")
                    }
                }
            } else if store.savingProof {
                Text("A proof copy is being saved in another project.").font(.caption)
            }
            if store.proofProjectID == projectID, store.checkingProof, !store.savingProof, let id = store.proofBountyID {
                Text("Checking proof for \(id.label)…").font(.caption)
            }
            if connection == .needsTor {
                InlineStartTorBanner(message: "Start Tor to read public POIDH data.")
            } else if case .blocked(let offline, let disallowed, _) = connection, let reason = connection.blockMessage {
                WorkBlockedBanner(offline: offline, disallowed: disallowed, message: reason, compact: compact)
            } else if let read = store.request {
                Text(verbatim: "Reading \(read.url.absoluteString)…").textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true).environment(\.layoutDirection, .leftToRight)
            } else if let failure = store.failure {
                AdaptiveSplitRow(alignment: .top) {
                    Label("\(failure.read.label) · \(failure.reason.rawValue)", systemImage: "exclamationmark.triangle")
                        .fixedSize(horizontal: false, vertical: true)
                } trailing: {
                    TMFlowLayout(spacing: 6) {
                        if failure.reason != .oversized {
                            Button("Retry read") { store.start(failure.read) }.fixedSize()
                                .accessibilityLabel("Retry read for \(failure.read.label)")
                        }
                        Button("Dismiss read error") { store.failure = nil }.fixedSize()
                            .accessibilityLabel("Dismiss read error for \(failure.read.label)")
                    }.controlSize(.small)
                }
            } else {
                Text(count == 0
                     ? "Load up to 100 listings from poidh.xyz. Search and comparison stay on this Mac."
                     : "Loading details shares the ID with poidh.xyz. Briefs open in a fresh isolated local Chat draft. On-chain actions always require review and Touch ID.")
                    .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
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
                let stamp = validDate(page.received).map { "Last known · \($0.formatted(date: .omitted, time: .shortened))" } ?? "Last known"
                StatusPill(stamp, .attention).fixedSize()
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

    @ViewBuilder private func pinSummary(compact: Bool) -> some View {
        if let pin = store.pinned {
            Text(verbatim: pin.displayTitle).font(compact ? .callout : .body)
                .lineLimit(compact ? 2 : 1).help(pin.displayTitle)
        } else {
            Text("Reload the list to compare.").font(compact ? .callout : .body).foregroundStyle(.secondary)
        }
    }

    private func discovery(compact: Bool, now: Date) -> some View {
        VStack(spacing: 0) {
            AdaptiveSplitRow(minSpacer: nil) {
                TextField(compact ? "Search or paste a POIDH link" : "Search loaded titles and requirements or paste a POIDH link", text: $store.query)
                    .textFieldStyle(.roundedBorder).accessibilityIdentifier("cloak.poidh.search")
            } trailing: {
                HStack(spacing: 8) {
                    if !store.search.isEmpty { Button("Clear") { store.query = ""; store.failure = nil }.fixedSize() }
                    if store.isLink {
                        if case .success(let id) = store.lookup, networkNotice == nil {
                            Button("Look up \(id.label)") { store.start(.detail(id)) }.buttonStyle(.cloakProminent).fixedSize()
                        }
                    } else {
                        Picker("Network", selection: $store.network) {
                            Text("All networks").tag(PoidhID.Network?.none)
                            ForEach(PoidhID.Network.allCases) { network in Text(network.name).tag(Optional(network)) }
                        }.labelsHidden().fixedSize()
                    }
                }
            }
            .padding(.horizontal, 16).padding(.vertical, 10)
            .disabled(busy || (networkNotice != nil && store.page == nil))
            if let id = store.pin {
                VStack(alignment: .leading, spacing: 4) {
                    AdaptiveSplitRow(spacing: 8) {
                        HStack(spacing: 8) {
                            Label(id.label, systemImage: "pin.fill").fontWeight(.medium).monospacedDigit().lineLimit(1)
                            if !compact { pinSummary(compact: false) }
                        }
                    } trailing: { Button("Unpin") { store.pin = nil }.disabled(busy).fixedSize() }
                    if compact { pinSummary(compact: true) }
                    if store.pinHiddenByFilter {
                        Text("\(id.label) is outside the current filters and stays pinned for comparison.")
                            .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                }
                .padding(.horizontal, 16).padding(.bottom, 8)
            } else if let id = store.removedPin {
                AdaptiveSplitRow(alignment: .top) {
                    Text(verbatim: "\(id.label) was unpinned because it’s missing from these open results. To check its status, look up \(id.url.absoluteString)")
                        .font(.callout).foregroundStyle(.secondary).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                } trailing: {
                    if networkNotice == nil { Button("Look up \(id.label)") { store.start(.detail(id)) }.controlSize(.small).disabled(busy).fixedSize() }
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
                        Label("Skipped \(page.exclusions)", systemImage: "info.circle")
                            .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                    if results.isEmpty {
                        if page.rows.isEmpty {
                            Text("No v3 bounties to show. Refresh later or paste a POIDH link.").fixedSize(horizontal: false, vertical: true)
                        } else {
                            Text("No matches in these listings. Try another term or network.").fixedSize(horizontal: false, vertical: true)
                            Button("Clear filters") { store.query = ""; store.network = nil }.disabled(busy)
                        }
                    } else {
                        let countTitle = results.count == page.rows.count
                            ? (page.rows.count == 1 ? "1 listing" : "\(page.rows.count.formatted()) listings")
                            : "\(results.count.formatted()) of \(page.rows.count.formatted()) listings"
                        Section(countTitle) {
                            ForEach(results.prefix(visibleLimit)) { bounty in listing(bounty, compact: compact, now: now) }
                            PagedListFooter(total: results.count, visible: $visibleLimit, step: 50, noun: "listings")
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
                    ScrollView {
                        withdrawalDisclosure(compact: compact)
                            .padding(.horizontal, 16)
                            .padding(.vertical, 10)
                    }
                    .frame(maxHeight: 260)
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
                    Text(bounty.id.label).monospacedDigit()
                    Text(bounty.compactReward).monospacedDigit().fontWeight(.semibold).help(bounty.reward)
                    Text(bounty.kind)
                    Text(bounty.submissions).monospacedDigit()
                }.font(.caption)
                Text(verbatim: bounty.displayTitle).font(.headline).lineLimit(2).help(bounty.displayTitle)
                let preview = bounty.requirementsPreview
                Text(verbatim: preview.isEmpty ? "No proof description listed." : preview)
                    .lineLimit(2).foregroundStyle(.secondary).help(bounty.requirements)
                if bounty.detailUnavailable {
                    Text("Details unavailable. Reload before drafting.").font(.caption).fixedSize(horizontal: false, vertical: true)
                } else if bounty.claimCount != nil {
                    Text(validDate(bounty.received).map { "Details from \($0.formatted()) · Refresh separately" } ?? "Details loaded · Refresh separately")
                        .font(.caption).monospacedDigit().foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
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
        let receivedText = validDate(bounty.received)?.formatted() ?? "Time unknown", noteLimit = noteLimits[bounty.id] ?? 20
        let noteLimitBinding = Binding(get: { noteLimits[bounty.id] ?? 20 }, set: { noteLimits[bounty.id] = $0 })
        return VStack(alignment: .leading, spacing: 10) {
            TMFlowLayout(spacing: 8) {
                stage(bounty, now: now)
                Text(bounty.id.label).fontWeight(.semibold).monospacedDigit().fixedSize()
                if networkNotice == nil {
                    Button(bounty.claimCount == nil && !bounty.detailUnavailable ? "Load details" : "Refresh details") { store.start(.detail(bounty.id)) }
                        .controlSize(.small).disabled(busy).fixedSize().accessibilityLabel("Read details for \(bounty.id.label) from POIDH")
                    Button(store.verifyingIDs.contains(bounty.id) ? "Verifying…" : "Verify on chain") { Task { await store.verifyOnChain(bounty, policy: policy) } }
                        .controlSize(.small).disabled(busy || store.verifyingIDs.contains(bounty.id)).fixedSize()
                        .accessibilityLabel("Verify \(bounty.id.label) on POIDH v3 contract")
                    Button(
                        store.loadingClaimsIDs.contains(bounty.id)
                            ? "Loading claims…"
                            : (store.claimPages[bounty.id] == nil ? "On-chain claims" : "Refresh claims")
                    ) {
                        Task { await store.loadOnChainClaims(for: bounty.id, policy: readLiveContext().policy) }
                    }
                    .controlSize(.small)
                    .disabled(busy || store.loadingClaimsIDs.contains(bounty.id))
                    .fixedSize()
                }
            }
            Divider()
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    if let verification = store.verifications[bounty.id] { chainVerificationBanner(verification) }
                    else if let err = store.verificationErrors[bounty.id] {
                        Text(verbatim: "Chain check failed: \(err)").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                    if store.proofProjectID == projectID, store.proofBountyID == bounty.id {
                        if let proof = store.proofReview { proofPreflightBanner(proof.report, bounty: bounty, sourcePath: proof.sourcePath) }
                        else if let err = store.proofError { Text(verbatim: err).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
                    }
                    VStack(alignment: .leading, spacing: 4) {
                        TMFlowLayout(spacing: 8, lineSpacing: 4) {
                            Text(bounty.reward).fontWeight(.semibold).monospacedDigit().fixedSize(horizontal: false, vertical: true)
                            Text(bounty.kind).foregroundStyle(.secondary)
                        }
                        Text("\(bounty.submissions) · Chain \(String(bounty.id.network.rawValue)) · v3 #\(String(bounty.id.contractID))").font(.caption).monospacedDigit().foregroundStyle(.secondary)
                        Text(bounty.claimCount == nil ? "Feed only · \(receivedText). Check for issuer updates." : "Details · \(receivedText). The website may list corrections.").font(.caption).monospacedDigit().foregroundStyle(.secondary)
                    }
                    Divider()
                    Text(verbatim: bounty.displayTitle).font(.title3.weight(.semibold))
                    if !bounty.detailUnavailable { Text(bounty.decision).font(.callout).monospacedDigit().foregroundStyle(.secondary) }
                    if !bounty.requirements.isEmpty { clampedBody(bounty.requirements, key: "req:\(bounty.id.label)", limit: 2_000) }
                    if !bounty.issuerNotes.isEmpty {
                        Text("Issuer comments").font(.headline)
                        ForEach(Array(bounty.issuerNotes.prefix(noteLimit).enumerated()), id: \.offset) { i, note in clampedBody(note, key: "note:\(bounty.id.label):\(i)", limit: 1_200) }
                        PagedListFooter(total: bounty.issuerNotes.count, visible: noteLimitBinding, step: 20, noun: "comments")
                    }
                    if let claimsPage = store.claimPages[bounty.id] {
                        onChainClaimsSection(bounty, page: claimsPage)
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
                .frame(maxWidth: 760, alignment: .leading).padding(.bottom, 8)
                .frame(maxWidth: .infinity, alignment: .leading).textSelection(.enabled)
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
                    let checking = store.proofProjectID == projectID && store.checkingProof && !store.savingProof && store.proofBountyID == bounty.id
                    Button(checking ? "Checking…" : "Check Proof File…") {
                        pickProofFile(for: bounty)
                    }
                    .disabled(busy || store.checkingProof)
                    .accessibilityLabel(checking ? "Checking proof for \(bounty.id.label)" : "Check proof file for \(bounty.id.label)")
                    .help("Checks supported metadata and readable text locally. Nothing is uploaded.")
                    openBountyActionButtons(bounty)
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
                if networkNotice == nil {
                    TMFlowLayout(spacing: 8) {
                        if bounty.stage == .open { openBountyActionButtons(bounty) }
                        governanceActionButtons(bounty, now: now)
                    }
                }
            }
        }
        .padding(16).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    @ViewBuilder
    private func openBountyActionButtons(_ bounty: PoidhBounty) -> some View {
        if networkNotice == nil {
            let isIssuer = isPoidhIssuerWallet(bounty)
            if !isIssuer {
                Button("Submit Proof Claim…") {
                    activeActionSheet = .createClaim(id: bounty.id, title: bounty.displayTitle)
                }
                .disabled(busy)
                .help("Prepare, simulate, and review a POIDH v3 claim transaction before signing with Touch ID.")
                if bounty.multiplayer {
                    Button("Add ETH to Pool…") {
                        activeActionSheet = .joinOpenBounty(
                            id: bounty.id,
                            title: bounty.displayTitle,
                            minContributionWei: store.verifications[bounty.id]?.minContributionWei
                        )
                    }
                    .disabled(busy)
                    .help("Contribute ETH to this open multiplayer bounty after on-chain simulation and Touch ID.")
                    Button("Leave Pool…") {
                        activeActionSheet = .governanceAction(
                            id: bounty.id,
                            title: bounty.displayTitle,
                            actionTitle: "Leave Open Bounty Pool",
                            summary: "Withdraws your open-bounty contribution into pendingWithdrawals (unavailable while a vote is active).",
                            action: .withdrawFromOpenBounty(bountyUrl: bounty.id.url.absoluteString)
                        )
                    }
                    .disabled(busy)
                }
            } else {
                Button("Cancel Bounty…") {
                    let act: PoidhTxActionRequest = bounty.multiplayer
                        ? .cancelOpenBounty(bountyUrl: bounty.id.url.absoluteString)
                        : .cancelSoloBounty(bountyUrl: bounty.id.url.absoluteString)
                    activeActionSheet = .governanceAction(
                        id: bounty.id,
                        title: bounty.displayTitle,
                        actionTitle: bounty.multiplayer ? "Cancel Open Bounty" : "Cancel Solo Bounty",
                        summary: "Cancels this bounty on POIDH v3 and credits your refund to pendingWithdrawals.",
                        action: act
                    )
                }
                .disabled(busy)
            }
        }
    }

    @ViewBuilder
    private func governanceActionButtons(_ bounty: PoidhBounty, now: Date) -> some View {
        if bounty.stage == .voting {
            let deadlinePassed = bounty.voteDeadline.map { now >= $0 } ?? false
            if !deadlinePassed {
                Button("Vote Yes…") {
                    activeActionSheet = .governanceAction(
                        id: bounty.id,
                        title: bounty.displayTitle,
                        actionTitle: "Vote Yes on Claim",
                        summary: "Casts your contribution-weighted Yes vote in the active POIDH v3 vote round.",
                        action: .voteClaim(bountyUrl: bounty.id.url.absoluteString, voteYes: true)
                    )
                }
                .disabled(busy)
                Button("Vote No…") {
                    activeActionSheet = .governanceAction(
                        id: bounty.id,
                        title: bounty.displayTitle,
                        actionTitle: "Vote No on Claim",
                        summary: "Casts your contribution-weighted No vote in the active POIDH v3 vote round.",
                        action: .voteClaim(bountyUrl: bounty.id.url.absoluteString, voteYes: false)
                    )
                }
                .disabled(busy)
            }
            Button("Resolve Vote…") {
                activeActionSheet = .governanceAction(
                    id: bounty.id,
                    title: bounty.displayTitle,
                    actionTitle: "Resolve Contributor Vote",
                    summary: "Resolves this vote round on chain once the on-chain deadline has passed.",
                    action: .resolveVote(bountyUrl: bounty.id.url.absoluteString)
                )
            }
            .disabled(busy)
        } else if bounty.stage == .canceled && bounty.multiplayer && !isPoidhIssuerWallet(bounty) {
            Button("Claim Refund…") {
                activeActionSheet = .governanceAction(
                    id: bounty.id,
                    title: bounty.displayTitle,
                    actionTitle: "Claim Canceled Pool Refund",
                    summary: "Credits your contribution from this canceled open bounty to pendingWithdrawals.",
                    action: .claimRefundFromCancelledOpenBounty(bountyUrl: bounty.id.url.absoluteString)
                )
            }
            .disabled(busy)
        }
    }

    private func isPoidhIssuerWallet(_ bounty: PoidhBounty) -> Bool {
        guard let addr = store.walletStatus?.walletAddress else { return false }
        let issuer = store.verifications[bounty.id]?.onChainIssuer ?? bounty.issuer
        return addr.lowercased() == issuer.lowercased()
    }

    @ViewBuilder
    private func onChainClaimsSection(_ bounty: PoidhBounty, page: PoidhClaimsPageState) -> some View {
        let claims = page.items
        let isIssuer = isPoidhIssuerWallet(bounty)
        let hasExternal = store.verifications[bounty.id]?.everHadExternalContributor ?? bounty.contributors
        let loadingClaims = store.loadingClaimsIDs.contains(bounty.id)
        Divider()
        Text(page.headingLabel).font(.headline).monospacedDigit()
        Text(page.statusCaption)
            .font(.caption)
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
        if let err = page.lastError {
            Text(verbatim: "Claims load error: \(err)")
                .font(.caption)
                .foregroundStyle(.red)
                .fixedSize(horizontal: false, vertical: true)
        }
        if !claims.isEmpty {
            ForEach(claims) { claim in
                AdaptiveSplitRow(spacing: 8) {
                    VStack(alignment: .leading, spacing: 2) {
                        TMFlowLayout(spacing: 6) {
                            Text(verbatim: "#\(claim.id) · \(claim.name)")
                                .font(.callout.weight(.medium))
                            if claim.accepted {
                                StatusPill("Accepted", .ready).fixedSize()
                            }
                        }
                        if !claim.description.isEmpty {
                            Text(verbatim: claim.description)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .lineLimit(3)
                        }
                        Text(verbatim: "Claimant: \(claim.issuer)")
                            .font(.caption2.monospaced())
                            .foregroundStyle(.secondary)
                            .environment(\.layoutDirection, .leftToRight)
                    }
                } trailing: {
                    if isIssuer && bounty.stage == .open && !claim.accepted && networkNotice == nil {
                        HStack(spacing: 6) {
                            if !bounty.multiplayer || !hasExternal {
                                Button("Accept…") {
                                    activeActionSheet = .governanceAction(
                                        id: bounty.id,
                                        title: bounty.displayTitle,
                                        actionTitle: "Accept Claim #\(claim.id)",
                                        summary: "Finalizes bounty, credits claimant pendingWithdrawals (minus 2.5% fee), and transfers claim NFT.",
                                        action: .acceptClaim(bountyUrl: bounty.id.url.absoluteString, claimId: claim.id)
                                    )
                                }
                                .controlSize(.small)
                                .fixedSize()
                            }
                            if bounty.multiplayer {
                                Button("Start Vote…") {
                                    activeActionSheet = .governanceAction(
                                        id: bounty.id,
                                        title: bounty.displayTitle,
                                        actionTitle: "Start Vote for Claim #\(claim.id)",
                                        summary: "Starts a 48-hour contribution-weighted vote on claim #\(claim.id).",
                                        action: .submitClaimForVote(bountyUrl: bounty.id.url.absoluteString, claimId: claim.id)
                                    )
                                }
                                .controlSize(.small)
                                .fixedSize()
                            }
                        }
                    }
                }
            }
            if page.hasMore && networkNotice == nil {
                Button(loadingClaims ? "Loading more…" : "Load more claims") {
                    Task { await store.loadOnChainClaims(for: bounty.id, policy: readLiveContext().policy, loadMore: true) }
                }
                .controlSize(.small)
                .disabled(busy || loadingClaims)
                .fixedSize()
            }
        }
    }

    @ViewBuilder private func clampedBody(_ text: String, key: String, limit: Int) -> some View {
        let expanded = expandedBodies.contains(key)
        Text(verbatim: (!expanded && text.count > limit) ? "\(text.prefix(limit))…" : text).fixedSize(horizontal: false, vertical: true)
        if text.count > limit {
            Button(expanded ? "Show less" : "Show more") { if expanded { expandedBodies.remove(key) } else { expandedBodies.insert(key) } }.controlSize(.small)
        }
    }

    @ViewBuilder
    private func chainVerificationBanner(_ v: PoidhChainVerificationDTO) -> some View {
        let tone: Tone = v.status == "verified" ? .ready : v.status == "mismatch" ? .blocked : .attention
        let label = v.status == "verified" ? "Chain-verified" : v.status == "mismatch" ? "Chain mismatch" : "Not on chain"
        VStack(alignment: .leading, spacing: 4) {
            TMFlowLayout(spacing: 6) {
                StatusPill(label, tone, symbol: v.status == "verified" ? "checkmark.shield" : "exclamationmark.triangle").fixedSize()
                Text(verbatim: "\(v.verifiedViaTor ? "Tor" : "Direct HTTPS") · v3 \(v.contractAddress.prefix(10))…")
                    .font(.caption.monospaced()).foregroundStyle(.secondary).help(v.contractAddress)
                    .environment(\.layoutDirection, .leftToRight)
            }
            if let stage = v.onChainStage, let eth = v.onChainAmountEth {
                Text(verbatim: "On-chain: \(stage.capitalized) · \(eth)").font(.caption).monospacedDigit().foregroundStyle(.secondary)
            }
            ForEach(Array(v.mismatches.enumerated()), id: \.offset) { _, msg in
                Text(verbatim: msg).font(.caption).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func withdrawalDisclosure(compact: Bool) -> some View {
        let addrBinding = Binding(get: { withdrawalAddress }, set: { withdrawalAddress = String($0.prefix(64)) })
        let pendingCount = store.ops.filter { $0.status.needsReconciliation }.count
        let disclosureTitle = pendingCount > 0
            ? "POIDH Work Wallet & Activity (\(pendingCount.formatted()) in flight)"
            : "POIDH Work Wallet & Activity"
        return DisclosureGroup(disclosureTitle) {
            VStack(alignment: .leading, spacing: 12) {
                walletSummarySection
                if !store.drafts.isEmpty {
                    Divider()
                    localDraftsSection
                }
                Divider()
                recentOpsSection
                Divider()
                VStack(alignment: .leading, spacing: 8) {
                    Text("Check withdrawable ETH for any address (read-only)")
                        .font(.caption.weight(.medium))
                        .foregroundStyle(.secondary)
                    AdaptiveSplitRow(minSpacer: nil) {
                        TextField("0x EVM address", text: addrBinding)
                            .textFieldStyle(.roundedBorder)
                            .environment(\.layoutDirection, .leftToRight)
                    } trailing: {
                        HStack(spacing: 8) {
                            Picker("Chain", selection: $withdrawalNetwork) {
                                ForEach(PoidhID.Network.allCases) { Text($0.name).tag($0) }
                            }
                            .labelsHidden()
                            .fixedSize()
                            Button(store.checkingWithdrawal ? "Checking…" : "Check") {
                                Task {
                                    await store.checkPendingWithdrawals(
                                        network: withdrawalNetwork,
                                        address: withdrawalAddress,
                                        policy: policy
                                    )
                                }
                            }
                            .disabled(store.checkingWithdrawal || networkNotice != nil || !validWithdrawalAddress)
                            .fixedSize()
                        }
                    }
                    if !withdrawalAddress.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !validWithdrawalAddress {
                        Text("Enter a valid 42-character 0x EVM address.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                    if let check = store.withdrawalCheck {
                        Text(verbatim: "\(check.network.capitalized) Withdrawable ETH: \(check.amountEth) (\(check.verifiedViaTor ? "Tor" : "Direct HTTPS"))")
                            .font(.caption)
                            .monospacedDigit()
                            .textSelection(.enabled)
                            .fixedSize(horizontal: false, vertical: true)
                    } else if let err = store.withdrawalError {
                        Text(verbatim: err)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
            .padding(.top, 6)
        }
    }

    @ViewBuilder
    private var walletSummarySection: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let status = store.walletStatus, status.configured, let address = status.walletAddress {
                AdaptiveSplitRow(spacing: 8) {
                    HStack(spacing: 6) {
                        StatusPill("EOA Ready", .ready, symbol: "key.fill").fixedSize()
                        Text(address)
                            .font(.caption.monospaced())
                            .textSelection(.enabled)
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .help(address)
                            .environment(\.layoutDirection, .leftToRight)
                        CopyButton("Copy POIDH wallet address", side: 18, text: address)
                    }
                } trailing: {
                    HStack(spacing: 8) {
                        Picker("Wallet chain", selection: $walletNetwork) {
                            ForEach(PoidhID.Network.allCases) { Text($0.name).tag($0) }
                        }
                        .labelsHidden()
                        .fixedSize()
                        let checkingBalance = store.loadingBalanceNetworks.contains(walletNetwork)
                        Button(checkingBalance ? "Checking…" : "Check Balance") {
                            Task { await store.refreshWalletBalance(network: walletNetwork, policy: policy) }
                        }
                        .controlSize(.small)
                        .disabled(checkingBalance || networkNotice != nil)
                        .fixedSize()
                    }
                }
                if let bal = store.walletBalances[walletNetwork] {
                    AdaptiveSplitRow(spacing: 8) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(verbatim: "\(walletNetwork.name) Balance: \(bal.balanceEth) · Pending withdrawal: \(bal.pendingWithdrawalEth)")
                                .font(.caption)
                                .monospacedDigit()
                                .textSelection(.enabled)
                                .fixedSize(horizontal: false, vertical: true)
                            Text(verbatim: "\(bal.verifiedViaTor ? "Tor" : "Direct HTTPS") · \(bal.isEoa ? "Standard EOA verified" : "Warning: contract code detected")")
                                .font(.caption2)
                                .foregroundStyle(bal.isEoa ? .secondary : .red)
                        }
                    } trailing: {
                        if bal.hasWithdrawable && bal.isEoa && networkNotice == nil {
                            Button("Withdraw ETH…") {
                                activeActionSheet = .withdraw(network: walletNetwork, amountEth: bal.pendingWithdrawalEth)
                            }
                            .buttonStyle(.cloakProminent)
                            .controlSize(.small)
                            .fixedSize()
                        }
                    }
                }
            } else {
                AdaptiveSplitRow(spacing: 8) {
                    Text("No POIDH Work Wallet on this Mac yet. Create an isolated EOA wallet to prepare proof claims, join open pools, or withdraw winnings.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                } trailing: {
                    Button(store.loadingWallet ? "Creating…" : "Create POIDH Wallet") {
                        Task { await store.createWallet(policy: policy) }
                    }
                    .controlSize(.small)
                    .disabled(store.loadingWallet)
                    .fixedSize()
                }
            }
            if let err = store.walletError {
                Text(verbatim: err)
                    .font(.caption)
                    .foregroundStyle(.red)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    @ViewBuilder
    private var localDraftsSection: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Private Local Drafts (\(store.drafts.count.formatted()))")
                .font(.caption.weight(.medium))
                .foregroundStyle(.secondary)
            ForEach(store.drafts.prefix(10)) { draft in
                AdaptiveSplitRow(spacing: 8) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(verbatim: "\(draft.name) · \(draft.amountEth)")
                            .font(.caption.weight(.medium))
                            .monospacedDigit()
                        Text(verbatim: "\(draft.network.capitalized) · \(draft.isOpen ? "Open funding" : "Solo")")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                } trailing: {
                    HStack(spacing: 6) {
                        Button("Open") { activeActionSheet = .createBounty(draft: draft) }
                            .controlSize(.mini)
                            .fixedSize()
                        Button("Delete") { Task { await store.deleteDraft(draft.draftId, policy: policy) } }
                            .controlSize(.mini)
                            .fixedSize()
                    }
                }
            }
        }
    }

    @ViewBuilder
    private var recentOpsSection: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text("Transaction Activity")
                    .font(.caption.weight(.medium))
                    .foregroundStyle(.secondary)
                Spacer()
                Button("Refresh List") {
                    Task { await store.refreshOps(policy: policy) }
                }
                .controlSize(.mini)
                .fixedSize()
            }
            if store.ops.isEmpty {
                Text("No POIDH transactions prepared or sent on this Mac yet.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            } else {
                ForEach(store.ops.prefix(opsVisibleLimit)) { op in
                    AdaptiveSplitRow(spacing: 8) {
                        VStack(alignment: .leading, spacing: 2) {
                            TMFlowLayout(spacing: 6) {
                                StatusPill(op.status.label, opTone(op.status)).fixedSize()
                                Text(verbatim: "\(op.actionLabel) · \(op.network.capitalized)")
                                    .font(.caption.weight(.medium))
                                if op.valueWei != "0" {
                                    Text(op.valueEth)
                                        .font(.caption)
                                        .monospacedDigit()
                                        .foregroundStyle(.secondary)
                                }
                            }
                            if let txHash = op.txHash {
                                HStack(spacing: 4) {
                                    Text(verbatim: "\(txHash.prefix(14))…\(txHash.suffix(6))")
                                        .font(.caption2.monospaced())
                                        .foregroundStyle(.secondary)
                                        .textSelection(.enabled)
                                        .help(txHash)
                                        .environment(\.layoutDirection, .leftToRight)
                                    CopyButton("Copy transaction hash", side: 16, text: txHash)
                                    if let block = op.blockNumber {
                                        Text("Block \(block.formatted())")
                                            .font(.caption2)
                                            .monospacedDigit()
                                            .foregroundStyle(.secondary)
                                    }
                                }
                            }
                            if let err = op.lastError {
                                Text(verbatim: err)
                                    .font(.caption2)
                                    .foregroundStyle(.secondary)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                    } trailing: {
                        if op.status.needsReconciliation && networkNotice == nil {
                            Button(store.reconcilingOpIDs.contains(op.opId) ? "Checking…" : "Refresh Status") {
                                Task { await store.reconcileOp(op.opId, policy: readLiveContext().policy) }
                            }
                            .controlSize(.mini)
                            .disabled(store.reconcilingOpIDs.contains(op.opId))
                            .fixedSize()
                        }
                    }
                }
                PagedListFooter(total: store.ops.count, visible: $opsVisibleLimit, step: 10, noun: "transactions")
            }
        }
    }

    private func opTone(_ status: PoidhOpStatusDTO) -> Tone {
        switch status {
        case .confirmed: .ready
        case .reverted, .failedPreSend: .blocked
        case .dispatching, .submitted: .working
        case .prepared: .attention
        }
    }

    @ViewBuilder
    private func proofPreflightBanner(_ report: PoidhProofFileReportDTO, bounty: PoidhBounty, sourcePath: String) -> some View {
        let fields = report.metadataReport.removedFields
        VStack(alignment: .leading, spacing: 4) {
            TMFlowLayout(spacing: 6) {
                if !report.ready {
                    StatusPill("Save blocked", .blocked)
                } else if report.leakScan.binaryUnscanned {
                    StatusPill("Manual review needed", .attention)
                } else {
                    StatusPill("Checked locally", .off)
                }
                Text(verbatim: "\(report.fileName) (\(report.format))")
                    .font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                    .help(report.fileName).environment(\.layoutDirection, .leftToRight)
                Text(verbatim: "SHA-256 \(report.scrubbedSha256.prefix(12))…")
                    .font(.caption.monospaced()).foregroundStyle(.secondary)
                    .help(report.scrubbedSha256).environment(\.layoutDirection, .leftToRight)
            }
            Text(verbatim: report.checkSummary)
                .font(.caption).fixedSize(horizontal: false, vertical: true)
            if !fields.isEmpty {
                let extra = fields.count > 8 ? " +\((fields.count - 8).formatted()) more" : ""
                Text(verbatim: "Stripped metadata: \(fields.prefix(8).joined(separator: ", "))\(extra)")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            if report.ready {
                Button("Save Copy…") { saveProofCopy(for: bounty, sourcePath: sourcePath, suggestedName: report.fileName) }
                    .controlSize(.small).disabled(busy || store.checkingProof)
                    .accessibilityLabel("Save a copy of \(report.fileName) for \(bounty.id.label)")
                    .help("Saves the reviewed file under a new name. Existing files stay untouched.")
            }
            ForEach(Array(report.blockers.enumerated()), id: \.offset) { _, blocker in
                Text(verbatim: blocker).font(.caption).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func pickProofFile(for bounty: PoidhBounty) {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = false
        if panel.runModal() == .OK, let url = panel.url {
            Task { [store, projectID, policy] in
                await store.preflightProofFile(for: bounty, projectID: projectID, sourcePath: url.path, policy: policy)
            }
        }
    }

    private func saveProofCopy(for bounty: PoidhBounty, sourcePath: String, suggestedName: String) {
        let panel = NSSavePanel()
        panel.message = "Choose a new name. Cloak won’t replace an existing file or save an edited original."
        panel.nameFieldStringValue = "copy-\(suggestedName)"
        if panel.runModal() == .OK, let dest = panel.url {
            Task { [store, projectID, policy] in
                await store.preflightProofFile(for: bounty, projectID: projectID, sourcePath: sourcePath, exportPath: dest.path, policy: policy)
            }
        }
    }
}

private extension PoidhProofFileReportDTO {
    var checkSummary: String {
        let text = leakScan.binaryUnscanned
            ? "Text scan skipped. Inspect the contents yourself."
            : (leakScan.passed && ready ? "Text scan found no matches." : "Text scan completed.")
        let metadata = switch metadataReport.format {
        case "text", "binary": "Metadata removal skipped for this format."
        case _ where metadataReport.warning != nil: "Metadata check incomplete."
        default: metadataReport.scrubbed ? "Selected metadata removed." : "No metadata removed."
        }
        let change = originalSha256 == scrubbedSha256 ? "No bytes removed from this copy." : "Metadata processing changed the copy."
        return "\(text) \(metadata) \(change)"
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
