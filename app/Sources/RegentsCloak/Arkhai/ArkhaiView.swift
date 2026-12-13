import CloakChat
import CloakControl
import SwiftUI

struct ArkhaiView: View {
    let settings: AppSettings
    let chatAvailable: Bool
    var isVisible = true
    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    var breakUIOverride: BreakUIArkhaiOverride? = nil
    #endif
    let openChat: (String, @escaping () -> Void) -> Void

    fileprivate static func scope(_ settings: AppSettings) -> String {
        "cloak.arkhai.v1.\(settings.securityProfile.rawValue).\(settings.activeProjectProfileID?.uuidString ?? "global")"
    }

    var body: some View {
        let key = Self.scope(settings)
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        let overrideData = breakUIOverride ?? BreakUIStore.shared.arkhaiOverride
        ArkhaiPlanner(
            settings: settings,
            key: key,
            chatAvailable: chatAvailable,
            isVisible: isVisible,
            breakUIOverride: overrideData,
            openChat: openChat
        )
        .id("\(key)-\(BreakUIStore.shared.mode.rawValue)")
        #else
        ArkhaiPlanner(
            settings: settings,
            key: key,
            chatAvailable: chatAvailable,
            isVisible: isVisible,
            openChat: openChat
        )
        .id(key)
        #endif
    }
}

private struct ArkhaiPlanner: View {
    private struct Notice: Equatable {
        let id: Int
        let tone: Tone
        let text: String
    }

    let settings: AppSettings
    let key: String
    let chatAvailable: Bool
    let isVisible: Bool
    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    let breakUIOverride: BreakUIArkhaiOverride?
    #endif
    let openChat: (String, @escaping () -> Void) -> Void

    @AppStorage private var saved: Data?
    @State private var browsedTab = ArkhaiDraft.Tab.market
    @State private var showSettings = false
    @State private var confirmingClear = false
    @State private var notice: Notice?
    @State private var noticeSeq = 0
    @State private var pasteRejected = false
    @State private var clockEpoch = 0
    @State private var briefCopiedAt: Date?

    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    init(
        settings: AppSettings,
        key: String,
        chatAvailable: Bool,
        isVisible: Bool,
        breakUIOverride: BreakUIArkhaiOverride? = nil,
        openChat: @escaping (String, @escaping () -> Void) -> Void
    ) {
        self.settings = settings
        self.key = key
        self.chatAvailable = chatAvailable
        self.isVisible = isVisible
        self.breakUIOverride = breakUIOverride
        self.openChat = openChat
        _saved = AppStorage(key)
        if let overrideData = breakUIOverride {
            _pasteRejected = State(initialValue: overrideData.pasteRejected)
            if case .loaded(let loadedDraft) = overrideData.storage {
                _browsedTab = State(initialValue: loadedDraft.tab)
            }
        }
    }
    #else
    init(
        settings: AppSettings,
        key: String,
        chatAvailable: Bool,
        isVisible: Bool,
        openChat: @escaping (String, @escaping () -> Void) -> Void
    ) {
        self.settings = settings
        self.key = key
        self.chatAvailable = chatAvailable
        self.isVisible = isVisible
        self.openChat = openChat
        _saved = AppStorage(key)
    }
    #endif

    private var storage: ArkhaiDraft.StorageState {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if let overrideData = breakUIOverride { return overrideData.storage }
        #endif
        return ArkhaiDraft.decodeValidated(saved)
    }

    private var draft: ArkhaiDraft? {
        switch storage {
        case .empty:
            var value = ArkhaiDraft()
            value.tab = browsedTab
            return value
        case .loaded(var value):
            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            if breakUIOverride != nil {
                value.tab = browsedTab
            }
            #endif
            return value
        case .corrupt:
            return nil
        }
    }

    private func postNotice(_ text: String, tone: Tone = .attention) {
        noticeSeq &+= 1
        notice = Notice(id: noticeSeq, tone: tone, text: text)
    }

    private var fields: Binding<ArkhaiDraft> {
        Binding(get: { draft ?? ArkhaiDraft() }, set: { value in
            guard let prior = draft else { return }
            switch prior.applyingEdit(value) {
            case .rejectedPaste:
                pasteRejected = true
                AccessibilityNotification.Announcement(Self.pasteError).post()
            case .rejectedField:
                postNotice("Entry rejected. Use up to 16 UTF-8 bytes per number.")
            case .unchanged:
                pasteRejected = false
            case .saved(let next, let reviewCleared):
                pasteRejected = false
                #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
                if breakUIOverride != nil {
                    browsedTab = next.tab
                    return
                }
                #endif
                if !next.hasUserContent && saved == nil {
                    browsedTab = next.tab
                    notice = nil
                    return
                }
                if let encoded = try? JSONEncoder().encode(next) {
                    saved = encoded
                    browsedTab = next.tab
                    if reviewCleared {
                        postNotice("Terms changed. Choose a quote again to review it.")
                    } else {
                        notice = nil
                    }
                } else {
                    postNotice("Cloak couldn’t save this edit. The previous draft is unchanged.", tone: .blocked)
                }
            }
        })
    }

    var body: some View {
        let value = draft ?? ArkhaiDraft()
        let scheduleDates = isVisible ? [Date.now, value.nextExpiry(after: .now)].compactMap { $0 }.sorted() : []
        VStack(alignment: .leading, spacing: 0) {
            header(value)
            Divider()
            TimelineView(.explicit(scheduleDates)) { context in
                let _ = clockEpoch
                let rows = value.compare(at: max(context.date, Date.now))
                Form {
                    if let notice {
                        InlineNoticeBanner(notice.text, tone: notice.tone, onDismiss: { self.notice = nil })
                    }
                    if showSettings {
                        settingsSection
                    } else if storage == .corrupt {
                        corruptSection
                    } else {
                        switch value.tab {
                        case .market: market(value, rows)
                        case .deals: deals(value, rows)
                        case .sell: sell(value)
                        case .agents: agents(value, rows)
                        }
                    }
                }
                .formStyle(.grouped)
                .scrollContentBackground(.hidden)
                .contentMargins(.top, 8, for: .scrollContent)
                .id(showSettings ? "settings" : value.tab.rawValue)
            }
        }
        .onChange(of: notice?.id) { _, _ in
            if let message = notice?.text {
                AccessibilityNotification.Announcement(message).post()
            }
        }
        .task(id: briefCopiedAt) {
            guard briefCopiedAt != nil, (try? await Task.sleep(for: .seconds(1.5))) != nil else { return }
            briefCopiedAt = nil
        }
    }

    private func header(_ value: ArkhaiDraft) -> some View {
        let titleGroup = HStack(spacing: 8) {
            Text(verbatim: "Arkhai SCM").font(.headline).fixedSize()
            StatusPill("Local draft", .off, symbol: "doc.text")
        }
        let settingsButton = Button {
            notice = nil
            pasteRejected = false
            confirmingClear = false
            showSettings.toggle()
        } label: {
            Label(showSettings ? "Done" : "Settings", systemImage: showSettings ? "checkmark" : "gearshape")
        }
        .buttonStyle(.cloakPush)
        .fixedSize()

        return VStack(alignment: .leading, spacing: 8) {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    titleGroup
                    Spacer(minLength: 4)
                    settingsButton
                }
                VStack(alignment: .leading, spacing: 6) {
                    titleGroup
                    settingsButton
                }
            }
            Text(verbatim: "\(settings.securityProfile.title)\(settings.offlineSessionEnforced ? " · Offline" : "") · No registry")
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            if !showSettings && draft != nil {
                let tabs = Picker("Arkhai SCM section", selection: fields.tab) {
                    ForEach(ArkhaiDraft.Tab.allCases, id: \.self) { tab in
                        Text(verbatim: tab.rawValue).tag(tab)
                    }
                }
                .labelsHidden()
                ViewThatFits(in: .horizontal) {
                    tabs.pickerStyle(.segmented).fixedSize()
                    tabs.pickerStyle(.menu)
                }
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.bar)
    }

    private var corruptSection: some View {
        Section {
            VStack(alignment: .leading, spacing: 8) {
                InlineNoticeBanner(
                    "Cloak couldn’t read this draft. Clear it in Settings to start again.",
                    tone: .blocked
                )
                Button("Open Settings") {
                    notice = nil
                    pasteRejected = false
                    confirmingClear = false
                    showSettings = true
                }
                .buttonStyle(.cloakPush)
            }
        }
    }

    private var settingsSection: some View {
        let isEmpty = storage == .empty
        return Section("Draft storage") {
            Text(verbatim: settings.activeProjectProfile?.name ?? "No project")
                .fontWeight(.medium)
                .fixedSize(horizontal: false, vertical: true)
            note("Cloak saves requests, quotes, reviews and seller estimates on this Mac for the current project and privacy mode. Enter public terms only.")
            note("No SCM adapter, trusted registry, buyer identity or storefront is connected. Connected Apps have no SCM permissions.")
            if isEmpty {
                note("No draft saved in this mode.")
            }
            Button("Clear local draft…", role: .destructive) { confirmingClear = true }
                .disabled(isEmpty)
                .confirmationDialog("Clear this project’s Arkhai draft in this mode?", isPresented: $confirmingClear) {
                    Button("Clear local draft", role: .destructive) {
                        saved = nil
                        browsedTab = .market
                        pasteRejected = false
                        showSettings = false
                        postNotice("Local draft cleared.", tone: .ready)
                    }
                } message: {
                    Text("Removes the request, quotes, review and seller estimate. Copies in Chat and on the clipboard stay separate.")
                }
        }
    }

    private static let pasteError = "Paste rejected. Use at most 4,096 bytes. The previous draft remains unchanged."

    private func placeholder(_ example: String) -> Text {
        Text(verbatim: "e.g. \(example)")
    }

    @ViewBuilder
    private func market(_ value: ArkhaiDraft, _ rows: [ArkhaiDraft.Quote]) -> some View {
        Section("Fixed-term VM") {
            note("One VM · No renewal · Total includes fees")
            Picker("GPU", selection: fields.gpu) {
                ForEach(ArkhaiDraft.GPU.allCases, id: \.self) { gpu in
                    Text(verbatim: gpu.rawValue).tag(gpu)
                }
            }
            TextField("GPU count", text: fields.count, prompt: placeholder("1")).monospacedDigit()
            TextField("Hours", text: fields.hours, prompt: placeholder("2")).monospacedDigit()
            TextField("Total limit (USD)", text: fields.ceiling, prompt: placeholder("8.00")).monospacedDigit()
            if let issue = value.requestIssue {
                note(issue)
            } else {
                Button("Prepare review brief") { fields.tab.wrappedValue = .agents }
                    .buttonStyle(.cloakPush)
            }
        }
        Section("Public quotes") {
            let bytes = value.quotes.utf8.count
            note("No registry connected. Paste up to three fixed-term quotes, one per line. Use ? for unknown terms.")
            Text(verbatim: ArkhaiDraft.format)
                .font(.callout.monospaced())
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .environment(\.layoutDirection, .leftToRight)
            note("Use USD per whole VM, total fees for the term and an expiry in YYYY-MM-DDTHH:mmZ format. Edits clear your review.")
            TextEditor(text: fields.quotes)
                .font(.body.monospaced())
                .scrollContentBackground(.hidden)
                .padding(6)
                .frame(minHeight: 88, maxHeight: 168)
                .autocorrectionDisabled()
                .background(Color(nsColor: .textBackgroundColor), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).strokeBorder(.separator))
                .environment(\.layoutDirection, .leftToRight)
                .accessibilityLabel("Public VM quotes")
            Text(verbatim: "\(ArkhaiDraft.grouped(bytes)) / \(ArkhaiDraft.grouped(ArkhaiDraft.maxBytes)) B")
                .font(.caption)
                .foregroundStyle(bytes >= 3686 ? .orange : .secondary)
                .monospacedDigit()
            if pasteRejected {
                InlineNoticeBanner(Self.pasteError, tone: .blocked, onDismiss: { pasteRejected = false })
            }
        }
        if !rows.isEmpty {
            Section("Comparison") {
                note("Sorted by total including fees. \(unknowns)")
                ForEach(rows) { row in
                    VStack(alignment: .leading, spacing: 6) {
                        summary(row, selected: value.review == row.id)
                        if row.reason == nil {
                            let isSelected = value.review == row.id
                            let title = isSelected ? "Open review" : "Review quote"
                            let refSuffix = row.reference.isEmpty ? "" : ", \(row.reference)"
                            Button(title) {
                                guard key == ArkhaiView.scope(settings),
                                      draft == value,
                                      let updated = value.selectReview(row.id, at: .now)
                                else {
                                    clockEpoch &+= 1
                                    postNotice("Quote changed or expired. Check the current terms.")
                                    return
                                }
                                fields.wrappedValue = updated
                            }
                            .buttonStyle(.cloakPush)
                            .accessibilityLabel("\(title), row \(row.id)\(refSuffix)")
                        }
                    }
                }
            }
        }
    }

    private func statusPill(for row: ArkhaiDraft.Quote, selected: Bool) -> (String, Tone)? {
        if let reason = row.reason {
            if reason.hasPrefix("Expired") { return ("Expired", .blocked) }
            if reason == "Over budget." { return ("Over budget", .attention) }
            return ("Excluded", .off)
        }
        return selected ? ("Under review", .ready) : nil
    }

    @ViewBuilder
    private func summary(_ row: ArkhaiDraft.Quote, selected: Bool = false) -> some View {
        if row.id > 0 {
            let heading = row.reference.isEmpty ? "Row \(row.id)" : "Row \(row.id) · \u{2068}\(row.reference)\u{2069}"
            VStack(alignment: .leading, spacing: 4) {
                Text(verbatim: heading)
                    .fontWeight(.medium)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                if let pill = statusPill(for: row, selected: selected) {
                    StatusPill(pill.0, pill.1)
                }
            }
        }
        if let total = row.total {
            Text(verbatim: "\(ArkhaiDraft.usd(total)) total")
                .font(.headline)
                .monospacedDigit()
                .fixedSize(horizontal: false, vertical: true)
            note(row.detail)
        }
        if let reason = row.reason {
            note("Excluded · \(reason)")
        }
    }

    private let unknowns = "Availability, delivery, preemption and settlement are unverified."

    private func deals(_ value: ArkhaiDraft, _ rows: [ArkhaiDraft.Quote]) -> some View {
        let state = value.reviewState(in: rows)
        return Section("Local review") {
            VStack(alignment: .leading, spacing: 6) {
                switch state {
                case .active(let selected):
                    summary(selected, selected: true)
                    if let limit = value.limit, let reqCount = value.countValue, let reqHours = value.hoursValue {
                        note("\(reqCount) × \(value.gpu.rawValue) · \(ArkhaiDraft.grouped(reqHours)) h · \(ArkhaiDraft.usd(limit)) limit · No renewal")
                        note(unknowns)
                    }
                case .excluded(let selected):
                    summary(selected)
                case .orphaned(let id):
                    note("Saved review (Row \(id)) no longer matches any pasted quote.")
                case .none:
                    note("Choose a matching quote in Market to review its terms here.")
                }
            }
            TMFlowLayout(spacing: 8) {
                if case .active = state, value.limit != nil {
                    Button("Prepare review brief") { fields.tab.wrappedValue = .agents }
                        .buttonStyle(.cloakProminent)
                }
                if state != .none {
                    Button("Clear review") {
                        fields.review.wrappedValue = nil
                        postNotice("Review cleared.", tone: .off)
                    }
                    .buttonStyle(.cloakPush)
                }
                Button("Open Market") { fields.tab.wrappedValue = .market }
                    .buttonStyle(.cloakPush)
            }
            note("A review starts no negotiation, creates no agreement and authorizes no funding or access. Cloak has no delivery, usage or billing records.")
        }
    }

    private func sell(_ value: ArkhaiDraft) -> some View {
        Section("Seller estimate") {
            TextField("VM hourly floor (USD)", text: fields.floor, prompt: placeholder("4.25")).monospacedDigit()
            TextField("Hours", text: fields.sellHours, prompt: placeholder("24")).monospacedDigit()
            if let gross = value.gross {
                Text(verbatim: "\(gross) gross before fees")
                    .font(.headline)
                    .monospacedDigit()
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                note("Enter a positive hourly price with up to two decimals and 1–9,999 whole hours.")
            }
            note("No storefront connected. This estimate reserves no capacity and publishes no listing.")
        }
    }

    private func agents(_ value: ArkhaiDraft, _ rows: [ArkhaiDraft.Quote]) -> some View {
        Section("Review brief") {
            switch value.reviewState(in: rows) {
            case .active(let selected):
                note("Row \(selected.id) under review · No agreement or payment")
            case .excluded(let selected):
                note("Row \(selected.id) excluded from this brief. \(selected.reason ?? "")")
            case .orphaned(let id):
                note("Saved review (Row \(id)) is missing and excluded from this brief.")
            case .none where !rows.isEmpty && rows.allSatisfy({ $0.reason != nil }):
                note("All pasted quotes were excluded; only request terms enter this brief.")
            case .none:
                EmptyView()
            }
            if let brief = value.brief(rows) {
                Text(verbatim: brief)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                note("Only matching terms enter the brief. Seller references stay here. Opens a fresh isolated Local Chat draft without altering existing drafts. Nothing is sent or authorized.")
                TMFlowLayout(spacing: 8) {
                    Button("Draft in Local Chat") {
                        if let current = checkedBrief(brief) {
                            openChat(current) {
                                postNotice("Local Chat couldn’t open. Copy the brief instead.", tone: .blocked)
                            }
                        }
                    }
                    .buttonStyle(.cloakProminent)
                    Button {
                        guard let current = checkedBrief(brief) else { return }
                        Clipboard.copy(current)
                        briefCopiedAt = .now
                        AccessibilityNotification.Announcement("Copied").post()
                    } label: {
                        Label(
                            briefCopiedAt == nil ? "Copy brief" : "Copied",
                            systemImage: briefCopiedAt == nil ? "doc.on.doc" : "checkmark"
                        )
                    }
                    .buttonStyle(.cloakPush)
                    if !chatAvailable {
                        Button("Open Chat") { AppDelegate.current?.showChat() }
                            .buttonStyle(.cloakPush)
                    }
                }
                note("Paste any public quote lines back into Market for comparison.")
            } else {
                note("Complete the request in Market before preparing a brief.")
            }
            Button("Open Market") { fields.tab.wrappedValue = .market }
                .buttonStyle(.cloakPush)
        }
    }

    private func checkedBrief(_ brief: String) -> String? {
        guard key == ArkhaiView.scope(settings),
              let current = draft,
              let verified = current.verifiedBrief(displayed: brief, at: .now)
        else {
            clockEpoch &+= 1
            postNotice("Terms changed or expired. Review the updated brief.")
            return nil
        }
        return verified
    }

    private func note(_ message: String) -> some View {
        Text(verbatim: message)
            .font(.callout)
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
    }
}
