import AppKit
import CloakAntseed
import CloakChat
import SwiftUI
import UniformTypeIdentifiers

struct AntseedColonySection: View {
    let mode: AntseedMode
    let chatModelID: String?
    let openModels: () -> Void
    let openChat: (String?) -> Void

    @State private var refreshing = false
    @State private var probe: Task<Void, Never>?
    @State private var probeResult: String?
    @State private var chatHandoff: Task<Void, Never>?
    @State private var joinImportMessage: String?
    @State private var joinImportIsError = false
    @State private var payoutWalletInput = ""
    @State private var showAllPoolOffers = false
    @State private var eventLimit = 20
    @State private var copiedDiagnostics = false

    private static let defaultVisiblePoolOffers = 6

    private var worker: ColonyWorker { mode.colony }
    private var chosen: AntseedLocalModel? { mode.localModels.first { $0.id == worker.plan.modelID } }
    private var chat: AntseedLocalModel? { mode.localModels.first { $0.id == chatModelID } }

    var body: some View {
        Section("Colony") {
            ViewThatFits(in: .horizontal) {
                HStack { phase; Spacer(); actions }
                VStack(alignment: .leading, spacing: 8) {
                    phase
                    TMFlowLayout(spacing: 8) { actions }
                }
            }
            if let collision = worker.externalColony.collisionNotice {
                AntseedAdaptiveRow {
                    Label { Text(verbatim: collision) } icon: { Image(systemName: "exclamationmark.triangle.fill") }
                        .font(.callout).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
                } trailing: {
                    Button("Re-check") { worker.refreshEnvironmentDiagnostics(model: chosen) }
                        .controlSize(.small).fixedSize().accessibilityIdentifier("colony.recheckExternal")
                }
            }
            if let verdict = worker.poolCodeVerdict, let notice = verdict.notice {
                Label { Text(verbatim: notice) } icon: { Image(systemName: "exclamationmark.triangle") }
                    .font(.callout).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            }
            if let message = worker.message {
                Label { Text(verbatim: message) } icon: { Image(systemName: "exclamationmark.triangle") }
                    .font(.callout).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            }
            if (worker.phase == .connecting || worker.phase == .retrying || worker.probePoolError != nil),
               let vpnHint = worker.networkConflicts.diagnosticHint {
                Label { Text(verbatim: vpnHint) } icon: { Image(systemName: "network.badge.shield.half.filled") }
                    .font(.callout).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            }
            hostReadinessRow
            if !worker.active {
                if let reason = worker.readiness(model: chosen) {
                    note(reason)
                } else {
                    note(
                        "Built directly into Cloak — no Antseed Colony app or Node.js required. Uses direct wss:// outside Tor "
                            + "with end-to-end encryption to this Mac, and pauses automatically if Cloak local AI needs memory."
                    )
                }
            } else if let session = worker.session, worker.phase != .starting {
                AntseedKeyValueRow(title: "Service", value: session.plan.service, monospaced: true, ltr: true)
                AntseedKeyValueRow(title: "Pool", value: session.plan.pool, monospaced: true, ltr: true)
                AntseedKeyValueRow(title: "Model", value: "\(session.model.model) · \(session.model.server)")
                if let leaseBytes = worker.activeLeaseBytes {
                    AntseedKeyValueRow(
                        title: "Memory lease",
                        value: "\(ColonyMemorySizing.formattedGiB(leaseBytes)) reserved (Memory Governor)",
                        allowTruncation: false
                    ).monospacedDigit()
                }
                if !mode.localModels.contains(session.model) {
                    note("Model missing. Stop sharing, restart your model server and refresh.", warning: true)
                }
                if let share = session.share?.trimmingCharacters(in: .whitespacesAndNewlines), !share.isEmpty,
                   worker.phase == .sharing || worker.phase == .paused {
                    let pct = Double(share).flatMap { $0.isFinite ? min(max($0, 0), 100).formatted(.number.precision(.fractionLength(0...2))) : nil } ?? share
                    AntseedKeyValueRow(title: "Worker share", value: "\(pct)% reported by pool", allowTruncation: false).monospacedDigit()
                }
                if let prot = worker.protection { note(prot.summary) }
                if worker.phase == .retrying { note("Reconnecting to pool. Stop to edit pool settings.") }
            }
            diagnosticsRow
        }
        .onDisappear { chatHandoff?.cancel() }
        .onChange(of: worker.plan.trimmedPool) { worker.clearStalePoolProbeIfNeeded() }

        if !worker.active {
            AntseedActionGuideSection(
                steps: AntseedActionGraph.colonySteps(
                    worker: worker,
                    localModels: mode.localModels,
                    chosenModel: chosen,
                    chatModel: chat
                ),
                onIntent: handleColonyIntent
            )
        }

        if let issue = worker.installation {
            Section("Built-in worker identity") {
                LabeledContent("Status") {
                    TMFlowLayout(spacing: 8) {
                        CalmStatusLabel(issue.words, .attention)
                        Button("Retry") { Task { await worker.checkInstallation() } }
                            .disabled(worker.checking).fixedSize().accessibilityIdentifier("colony.check")
                    }
                }
                if let detail = issue.detail { note(detail, warning: true) }
            }
        }
        if !worker.active {
            pool
            model
        }
        if let session = worker.session, worker.phase != .starting {
            activity(session)
            estimates(session)
            if worker.poolCodeVerdict == .verified { payoutSection }
        }
    }

    @ViewBuilder private var actions: some View {
        if worker.active {
            if worker.phase == .stopping {
                ProgressView().controlSize(.small).accessibilityLabel("Stopping")
            } else {
                if worker.phase == .sharing {
                    Button("Pause") { worker.pause() }
                        .help("Temporarily stop accepting new requests without dropping the pool connection.")
                        .fixedSize().accessibilityIdentifier("colony.pause")
                } else if worker.phase == .paused {
                    Button("Resume") { worker.resume() }
                        .buttonStyle(.cloakProminent).fixedSize().accessibilityIdentifier("colony.resume")
                }
                if (worker.phase == .sharing || worker.phase == .paused), let chat, worker.session?.model == chat {
                    Button("Stop and Chat") {
                        let activeModelID = worker.session?.model.id
                        chatHandoff?.cancel()
                        chatHandoff = Task {
                            await worker.stop()
                            if !Task.isCancelled, worker.phase == .stopped { openChat(activeModelID) }
                        }
                    }.help("Stop Colony and return to this model in Cloak Chat.").fixedSize()
                }
                Button(stopTitle, role: .destructive) { Task { await worker.stop() } }
                    .fixedSize().accessibilityIdentifier("colony.stop")
            }
        } else {
            Button(worker.phase == .failed ? "Retry Sharing" : "Start Sharing") {
                if let chosen { worker.start(model: chosen) }
            }.buttonStyle(.cloakProminent).fixedSize()
                .disabled(worker.readiness(model: chosen) != nil || probe != nil || refreshing)
                .accessibilityIdentifier("colony.start")
        }
    }

    private var stopTitle: String {
        switch worker.phase {
        case .starting, .connecting, .waiting, .retrying: "Cancel"
        case .stopUnconfirmed: "Retry Stop"
        default: "Stop Sharing"
        }
    }

    @ViewBuilder private var phase: some View {
        switch worker.phase {
        case .idle: CalmStatusLabel("Built-in · Off", .off)
        case .starting: CalmStatusLabel("Starting", .working)
        case .connecting: CalmStatusLabel("Connecting", .working)
        case .waiting: CalmStatusLabel("Handshaking", .working)
        case .sharing: CalmStatusLabel("Sharing (E2EE)", .ready)
        case .paused: CalmStatusLabel("Paused", .attention)
        case .retrying: CalmStatusLabel("Reconnecting", .working)
        case .stopping: CalmStatusLabel("Stopping", .working)
        case .stopUnconfirmed: CalmStatusLabel("Stop unconfirmed", .blocked)
        case .stopped: CalmStatusLabel("Stopped", .off)
        case .failed: CalmStatusLabel("Failed", .blocked)
        }
    }

    private var pool: some View {
        @Bindable var worker = mode.colony
        return Section("Pool") {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    Button("Import Join File (.command)…") { openJoinFilePanel() }
                        .fixedSize().accessibilityIdentifier("colony.importJoin")
                    if worker.probingPool {
                        ProgressView().controlSize(.small).accessibilityLabel("Inspecting pool")
                        Button("Cancel") { worker.cancelPoolProbe() }.fixedSize()
                    } else {
                        Button("Inspect Pool Models") { worker.probePoolOffers() }
                            .disabled(worker.plan.poolProblem != nil)
                            .fixedSize().accessibilityIdentifier("colony.inspectPool")
                    }
                    Spacer()
                }
                TMFlowLayout(spacing: 8) {
                    Button("Import Join File (.command)…") { openJoinFilePanel() }.fixedSize()
                    if worker.probingPool {
                        Button("Cancel") { worker.cancelPoolProbe() }.fixedSize()
                    } else {
                        Button("Inspect Pool Models") { worker.probePoolOffers() }
                            .disabled(worker.plan.poolProblem != nil).fixedSize()
                    }
                }
            }
            if let msg = joinImportMessage { note(msg, warning: joinImportIsError) }
            if let err = worker.probePoolError { note(err, warning: true) }

            TextField("Address", text: $worker.plan.pool, prompt: Text("wss://pool.example.org"), axis: .vertical)
                .lineLimit(1...3)
                .autocorrectionDisabled().environment(\.layoutDirection, .leftToRight).accessibilityIdentifier("colony.pool")
            if !worker.plan.trimmedPool.isEmpty, let prob = worker.plan.poolProblem { note(prob, warning: true) }

            if !worker.poolOffers.isEmpty {
                let visibleOffers = showAllPoolOffers
                    ? worker.poolOffers
                    : Array(worker.poolOffers.prefix(Self.defaultVisiblePoolOffers))
                let hiddenCount = max(0, worker.poolOffers.count - visibleOffers.count)
                VStack(alignment: .leading, spacing: 6) {
                    TMFlowLayout(spacing: 6) {
                        Text("Models accepted by pool (\(worker.poolOffers.count.formatted()))")
                            .font(.subheadline.weight(.medium)).monospacedDigit()
                        if worker.poolIsFreePool { CalmStatusLabel("Free pool", .ready) }
                    }
                    TMFlowLayout(spacing: 6) {
                        ForEach(visibleOffers) { offer in
                            let fits = offer.fitsHostMemory()
                            let selected = worker.plan.trimmedService == offer.service
                            let hint = offer.estimatedMinMemoryGiB.map { " (\($0)GB+)" } ?? ""
                            Button {
                                worker.applyOffer(offer)
                            } label: {
                                Label {
                                    Text(verbatim: "\(offer.service)\(hint)")
                                        .lineLimit(1)
                                        .truncationMode(.middle)
                                        .frame(maxWidth: 220, alignment: .leading)
                                        .environment(\.layoutDirection, .leftToRight)
                                } icon: {
                                    Image(systemName: selected ? "checkmark.circle.fill" : (fits ? "cpu" : "exclamationmark.triangle"))
                                }
                            }
                            .buttonStyle(.bordered)
                            .tint(selected ? .accentColor : (fits ? .secondary : .orange))
                            .disabled(!fits)
                            .help(
                                fits
                                    ? "\(offer.service) · \(offer.model)"
                                    : "Needs ~\(offer.estimatedMinMemoryGiB ?? 0) GB unified memory on this Mac (\(offer.service))."
                            )
                        }
                    }
                    if worker.poolOffers.count > Self.defaultVisiblePoolOffers {
                        let toggleLabel = showAllPoolOffers
                            ? "Show fewer models"
                            : "Show \(hiddenCount.formatted()) more (\(worker.poolOffers.count.formatted()) total)"
                        Button(toggleLabel) {
                            showAllPoolOffers.toggle()
                        }
                        .controlSize(.small).monospacedDigit()
                    }
                }
            }

            TextField("Service", text: $worker.plan.service, prompt: Text("Name from pool operator (e.g. qwen3.5-9b)"), axis: .vertical)
                .lineLimit(1...3)
                .autocorrectionDisabled().environment(\.layoutDirection, .leftToRight).accessibilityIdentifier("colony.service")
            if !worker.plan.trimmedService.isEmpty, let prob = worker.plan.serviceProblem { note(prob, warning: true) }

            Picker("Network", selection: $worker.plan.chain) {
                Text("Base").tag(ColonyPlan.Chain.base)
                Text("Base Sepolia").tag(ColonyPlan.Chain.test)
            }
            Stepper(value: $worker.plan.freePerHour, in: 0...10_000, step: 10) {
                let freeLabel = worker.plan.freePerHour == 0
                    ? "Off"
                    : "Up to \(worker.plan.freePerHour.formatted()) per hour"
                let value = Text(freeLabel).monospacedDigit()
                ViewThatFits(in: .horizontal) {
                    LabeledContent("Free requests") { value }
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Free requests")
                        value.font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                }
            }.accessibilityIdentifier("colony.free")
            let freeQuotaCopy = worker.plan.freePerHour == 1
                ? "Serves up to 1 free buyer request per hour (one at a time). Pool health checks always run."
                : "Serves up to \(worker.plan.freePerHour.formatted()) free buyer requests per hour "
                    + "(one at a time). Pool health checks always run."
            note(
                worker.plan.freePerHour == 0
                    ? "Free requests are off — Free pools need a limit > 0 to send traffic."
                    : freeQuotaCopy,
                warning: worker.plan.freePerHour == 0
            )

            DisclosureGroup("Model revision & custom RPC") {
                TextField("Pin", text: $worker.plan.pin, prompt: Text("owner/model@40-char-commit"), axis: .vertical)
                    .lineLimit(1...3)
                    .autocorrectionDisabled().environment(\.layoutDirection, .leftToRight)
                if !worker.plan.trimmedPin.isEmpty, let prob = worker.plan.pinProblem { note(prob, warning: true) }
                TextField(
                    "Custom RPC (optional)",
                    text: $worker.plan.customRPC,
                    prompt: Text("https://base.gateway.tenderly.co"),
                    axis: .vertical
                )
                    .lineLimit(1...3)
                    .autocorrectionDisabled().environment(\.layoutDirection, .leftToRight)
                if !worker.plan.trimmedCustomRPC.isEmpty, let prob = worker.plan.rpcProblem { note(prob, warning: true) }
                TextField("Channels contract (optional)", text: $worker.plan.channelsOverride, prompt: Text("0x…"), axis: .vertical)
                    .lineLimit(1...2)
                    .autocorrectionDisabled().environment(\.layoutDirection, .leftToRight)
                if !worker.plan.trimmedChannelsOverride.isEmpty, let prob = worker.plan.channelsProblem { note(prob, warning: true) }
                note("Importing a .command Join file reads flags as plain text — Cloak never executes shell scripts.")
            }
        }
    }

    private var model: some View {
        @Bindable var worker = mode.colony
        return Section("Local model") {
            if !mode.localModels.isEmpty {
                Picker("Model", selection: $worker.plan.modelID) {
                    Text("Choose").tag("")
                    if !worker.plan.modelID.isEmpty && chosen == nil { Text("Unavailable").tag(worker.plan.modelID) }
                    ForEach(mode.localModels) {
                        Text(verbatim: "\($0.model) · \($0.server)")
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .tag($0.id)
                    }
                }.accessibilityIdentifier("colony.model")
            } else {
                note(
                    "Start a chat model in Cloak’s local mlx-serve / llama-server, Ollama, LM Studio, "
                        + "Basalt Mac, or TensorFold, then refresh."
                )
            }
            let chatAction: some View = Group {
                if let chat, chosen != chat {
                    Button("Use Chat Model") { worker.plan.modelID = chat.id }
                        .fixedSize().help("\(chat.model) · \(chat.server)").accessibilityIdentifier("colony.chat")
                } else if chosen != nil && chosen == chat { CalmStatusLabel("Chat model", .ready) }
            }
            let openBtn = Button("Open Models", action: openModels).fixedSize()
            let refreshBtn = Button(refreshing ? "Refreshing…" : "Refresh") {
                refreshing = true
                Task { await mode.refreshModels(); refreshing = false }
            }.disabled(refreshing).fixedSize().accessibilityIdentifier("colony.refresh")
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) { chatAction; Spacer(minLength: 8); openBtn; refreshBtn }
                TMFlowLayout(spacing: 8) { chatAction; openBtn; refreshBtn }
            }
            if let chosen {
                AntseedKeyValueRow(title: "Server", value: "\(chosen.baseURL) · \(chosen.model)", monospaced: true, ltr: true)
                let probeControl: some View = Group {
                    if probe != nil {
                        HStack(spacing: 6) {
                            ProgressView().controlSize(.small).accessibilityLabel("Testing model")
                            Button("Cancel") { cancelProbe() }.fixedSize().accessibilityIdentifier("colony.cancelProbe")
                        }
                    } else {
                        Button("Test Model") { test(chosen) }.fixedSize().accessibilityIdentifier("colony.test")
                    }
                }
                let probeNote = note(probeResult ?? "Sends “Reply OK” to this server. No pool connection.")
                ViewThatFits(in: .horizontal) {
                    HStack(alignment: .firstTextBaseline, spacing: 8) { probeControl; probeNote }
                    VStack(alignment: .leading, spacing: 6) { probeControl; probeNote }
                }
                note("Decrypted buyer prompts are forwarded only to this local loopback server.")
            }
        }
        .onChange(of: chosen) { cancelProbe() }
        .onDisappear { cancelProbe() }
    }

    private func activity(_ session: ColonyWorker.Session) -> some View {
        Section(worker.active ? "Session" : "Last session") {
            let counts = "Channel \(session.metered.formatted()) · Free \(session.free.formatted()) · Checks \(session.checks.formatted())"
            ViewThatFits(in: .horizontal) {
                LabeledContent("Requests served") { Text(verbatim: counts).monospacedDigit() }
                VStack(alignment: .leading, spacing: 3) {
                    Text("Requests served")
                    Text(verbatim: counts).font(.callout).monospacedDigit().foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
            }
            DisclosureGroup("Activity (\(session.events.count.formatted()))") {
                if session.events.isEmpty {
                    note("No events yet.")
                } else {
                    VStack(alignment: .leading, spacing: 6) {
                        ForEach(session.events.prefix(eventLimit)) { event in
                            let stamp = AntseedFormat.timestamp(event.date, seconds: true)
                            ViewThatFits(in: .horizontal) {
                                HStack(alignment: .firstTextBaseline, spacing: 10) {
                                    Text(verbatim: stamp).monospacedDigit().foregroundStyle(.secondary).fixedSize()
                                    Text(verbatim: event.text).fixedSize(horizontal: false, vertical: true)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                }
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(verbatim: stamp).font(.caption).monospacedDigit().foregroundStyle(.secondary)
                                    Text(verbatim: event.text).fixedSize(horizontal: false, vertical: true)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                }
                            }
                        }
                        AntseedMoreButton(total: session.events.count, limit: $eventLimit, step: 20)
                    }.font(.callout).frame(maxWidth: .infinity, alignment: .leading).padding(.vertical, 6)
                }
            }
        }
    }

    private func estimates(_ session: ColonyWorker.Session) -> some View {
        Section("Pool estimates") {
            AntseedKeyValueRow(title: worker.active ? "Source" : "Last pool", value: session.plan.pool, monospaced: true, ltr: true)
            if let address = session.address ?? worker.workerAddress {
                AntseedAdaptiveRow {
                    Text("Worker")
                } trailing: {
                    HStack(spacing: 4) {
                        Text(verbatim: ShieldedWalletAddress.short(address)).monospaced()
                            .environment(\.layoutDirection, .leftToRight).tip(address).accessibilityLabel(address)
                        CopyButton("Copy Worker Address", text: address)
                    }
                }
                if let report = worker.estimate {
                    AntseedKeyValueRow(
                        title: "Today",
                        value: "\(AntseedFormat.groupDecimalString(report.today)) USDC",
                        ltr: true,
                        allowTruncation: false
                    ).monospacedDigit()
                    AntseedKeyValueRow(
                        title: "7 days",
                        value: "\(AntseedFormat.groupDecimalString(report.week)) USDC",
                        ltr: true,
                        allowTruncation: false
                    ).monospacedDigit()
                    AntseedKeyValueRow(
                        title: "All time",
                        value: "\(AntseedFormat.groupDecimalString(report.total)) USDC",
                        ltr: true,
                        allowTruncation: false
                    ).monospacedDigit()
                    AntseedKeyValueRow(
                        title: "Total requests",
                        value: report.requests.formatted(),
                        ltr: true,
                        allowTruncation: false
                    ).monospacedDigit()
                    if report.outputTokens > 0 {
                        AntseedKeyValueRow(
                            title: "Output tokens",
                            value: report.outputTokens.formatted(),
                            ltr: true,
                            allowTruncation: false
                        ).monospacedDigit()
                    }
                    AntseedKeyValueRow(
                        title: "Last report",
                        value: AntseedFormat.timestamp(report.readAt, seconds: true),
                        allowTruncation: false
                    ).monospacedDigit()
                }
                if let issue = worker.estimateProblem { note(issue, warning: true) }
                if worker.reading {
                    AntseedAdaptiveRow {
                        HStack(spacing: 6) {
                            ProgressView().controlSize(.small)
                            Text(worker.cancellingReport ? "Cancelling…" : "Requesting report…")
                        }
                    } trailing: {
                        Button("Cancel") { worker.cancelEstimate() }
                            .disabled(worker.cancellingReport).fixedSize().accessibilityIdentifier("colony.cancelReport")
                    }
                } else if worker.canRequestEstimate {
                    Button(worker.estimateProblem == nil ? "Refresh Report" : "Retry Report") { worker.refreshEstimate() }
                        .fixedSize().accessibilityIdentifier("colony.report")
                }
                note("Figures are pool-reported estimates; claimable USDC settles on-chain in the verified pool contract.")
            } else {
                note("Worker identity not initialized yet.")
            }
        }
    }

    private var payoutSection: some View {
        let trimmedPayout = payoutWalletInput.trimmingCharacters(in: .whitespacesAndNewlines)
        let payoutValid = ColonyPlan.isValidEthereumAddress(trimmedPayout)
        let antseedWalletAddr: String? = if case .ready(let addr) = mode.wallet { addr } else { nil }
        return Section("Payout wallet link") {
            if let linked = worker.linkedPayoutWallet {
                AntseedAdaptiveRow {
                    Text("Linked payout wallet")
                } trailing: {
                    HStack(spacing: 4) {
                        Text(verbatim: ShieldedWalletAddress.short(linked)).monospaced()
                            .environment(\.layoutDirection, .leftToRight).tip(linked)
                        CopyButton("Copy Payout Wallet", text: linked)
                    }
                }
            }
            TextField("Payout wallet (0x…)", text: $payoutWalletInput, prompt: Text("0x…"))
                .autocorrectionDisabled().environment(\.layoutDirection, .leftToRight)
            if !trimmedPayout.isEmpty && !payoutValid {
                note("Enter a valid non-zero 40-character 0x Ethereum address.", warning: true)
            }
            TMFlowLayout(spacing: 8) {
                signPayoutButton(valid: payoutValid)
                if let antseedWalletAddr, trimmedPayout.lowercased() != antseedWalletAddr.lowercased() {
                    Button("Use Antseed Wallet") { payoutWalletInput = antseedWalletAddr }
                        .controlSize(.small).fixedSize()
                }
            }
            if let err = worker.payoutLinkError { note(err, warning: true) }
            if let link = worker.pendingPayoutLink {
                let preview = link.code.count > 44
                    ? "\(link.code.prefix(24))…\(link.code.suffix(12))"
                    : link.code
                AntseedAdaptiveRow {
                    Text("Link code")
                } trailing: {
                    HStack(spacing: 6) {
                        Text(verbatim: preview).font(.callout.monospaced()).foregroundStyle(.secondary)
                            .lineLimit(1).truncationMode(.middle)
                            .environment(\.layoutDirection, .leftToRight)
                            .textSelection(.enabled).help(link.code)
                        CopyButton("Copy Full Link Code", text: link.code)
                    }
                }
                note("Paste this code into the Antseed dashboard (Rewards → Link a Mac) to bind your payout wallet on Base.")
            } else {
                note("Requires Touch ID or your Mac password. Cloak only signs links for verified AntseedColonyPool contracts.")
            }
        }
    }

    private func signPayoutButton(valid: Bool) -> some View {
        Button(worker.linkingPayout ? "Signing…" : "Sign Link Code") {
            Task { await worker.generatePayoutLink(wallet: payoutWalletInput) }
        }
        .disabled(worker.linkingPayout || !valid)
        .fixedSize().accessibilityIdentifier("colony.linkPayout")
    }

    private func handleColonyIntent(_ intent: AntseedActionIntent) {
        switch intent {
        case .importColonyJoin: openJoinFilePanel()
        case .inspectColonyPool: worker.probePoolOffers()
        case .setColonyFreeLimit: worker.plan.freePerHour = max(worker.plan.freePerHour, 120)
        case .openLocalModels: openModels()
        case .refreshLocalModels:
            guard !refreshing else { return }
            refreshing = true
            Task {
                await mode.refreshModels()
                refreshing = false
            }
        case .useChatModel:
            if let chat { worker.plan.modelID = chat.id }
        case .recheckExternalColony: worker.refreshEnvironmentDiagnostics(model: chosen)
        case .startColony:
            if let chosen { worker.start(model: chosen) }
        default: break
        }
    }

    private var hostReadinessRow: some View {
        let cond = worker.hostConditions
        let powerText = cond.onBattery ? "On battery" : "AC power"
        let thermalText = cond.thermalSeriousOrCritical ? "High thermal" : "Thermal normal"
        let hasWarning = cond.onBattery || cond.lowPowerMode || cond.thermalSeriousOrCritical || !cond.ramHeadroomSufficient
        let plannedLease = worker.activeLeaseBytes ?? ColonyMemorySizing.estimatedLeaseBytes(
            service: worker.plan.trimmedService,
            pin: worker.plan.trimmedPin,
            modelName: chosen?.model ?? worker.session?.model.model ?? ""
        )
        return AntseedAdaptiveRow {
            Text("Mac readiness")
        } trailing: {
            TMFlowLayout(spacing: 6) {
                CalmStatusLabel(powerText, cond.onBattery ? .attention : .ready)
                Text("·").font(.caption).foregroundStyle(.tertiary).accessibilityHidden(true)
                CalmStatusLabel(thermalText, cond.thermalSeriousOrCritical ? .attention : .ready)
                if cond.lowPowerMode {
                    Text("·").font(.caption).foregroundStyle(.tertiary).accessibilityHidden(true)
                    CalmStatusLabel("Low power mode", .attention)
                }
                if !cond.ramHeadroomSufficient {
                    Text("·").font(.caption).foregroundStyle(.tertiary).accessibilityHidden(true)
                    CalmStatusLabel("Low RAM", .blocked)
                }
                Text("·").font(.caption).foregroundStyle(.tertiary).accessibilityHidden(true)
                Text(verbatim: "Lease \(ColonyMemorySizing.formattedGiB(plannedLease))")
                    .font(.caption).monospacedDigit()
                    .foregroundStyle(hasWarning ? Color.orange : Color.secondary)
            }
        }
    }

    private var diagnosticsRow: some View {
        AntseedAdaptiveRow {
            Text("Diagnostics")
        } trailing: {
            HStack(spacing: 8) {
                Button(copiedDiagnostics ? "Copied Scrubbed Report" : "Copy Scrubbed Diagnostics") {
                    let report = worker.scrubbedDiagnosticReport()
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(report, forType: .string)
                    copiedDiagnostics = true
                    Task {
                        try? await Task.sleep(for: .seconds(2))
                        copiedDiagnostics = false
                    }
                }
                .controlSize(.small).fixedSize().accessibilityIdentifier("colony.copyDiagnostics")
            }
        }
        .help(
            "Copies Colony session events and optional AntseedColonyFree/activity.log tail "
                + "with private pool URLs, wallet addresses, and secrets automatically scrubbed."
        )
    }

    private func openJoinFilePanel() {
        let panel = NSOpenPanel()
        panel.title = "Import Antseed Colony Join File"
        panel.message = "Cloak reads pool flags as plain text and never executes the .command script."
        panel.allowsMultipleSelection = false
        panel.canChooseDirectories = false
        panel.allowedContentTypes = [.plainText, .shellScript, .data]
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do {
            let text = try String(contentsOf: url, encoding: .utf8)
            if let err = worker.importJoinCommand(text) {
                joinImportMessage = err
                joinImportIsError = true
            } else {
                joinImportMessage = "Imported pool settings from \(url.lastPathComponent). "
                    + "Click Inspect Pool Models to view accepted models."
                joinImportIsError = false
                worker.probePoolOffers()
            }
        } catch {
            joinImportMessage = "Could not read \(url.lastPathComponent): \(error.localizedDescription)"
            joinImportIsError = true
        }
    }

    private func note(_ text: String, warning: Bool = false) -> some View {
        Text(verbatim: text).font(.callout).foregroundStyle(warning ? Color.orange : Color.secondary)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func cancelProbe() {
        probe?.cancel()
        probe = nil
        probeResult = nil
    }

    private func test(_ model: AntseedLocalModel) {
        guard let url = URL(string: model.baseURL) else { return }
        probeResult = nil
        probe = Task {
            let payload: [String: Any] = [
                "messages": [["role": "user", "content": "Reply OK"]],
                "max_tokens": 128,
                "reasoning_effort": "none",
                "chat_template_kwargs": ["enable_thinking": false],
            ]
            let request = (try? JSONSerialization.data(withJSONObject: payload)) ?? Data(#"{"messages":[{"role":"user","content":"Reply OK"}],"max_tokens":128}"#.utf8)
            let start = Date()
            let data = try? await LocalServerDiscovery.complete(baseURL: url, modelID: model.model, body: request, timeout: 45)
            guard !Task.isCancelled else { return }
            probe = nil
            struct Answer: Decodable {
                struct Choice: Decodable { struct Message: Decodable { let content: String? }; let message: Message? }
                let choices: [Choice]?
                struct Usage: Decodable { let prompt_tokens, completion_tokens: Int }
                let usage: Usage?
            }
            let reply = data.flatMap { try? JSONDecoder().decode(Answer.self, from: $0) }
            let content = reply?.choices?.first?.message?.content?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            guard !content.isEmpty else {
                probeResult = "No visible reply within 128 tokens and 45 seconds. Reasoning models may need more. Check the server and retry."
                return
            }
            let timing = Date().timeIntervalSince(start).formatted(.number.precision(.fractionLength(1)))
            let usage = reply?.usage.map { " · \($0.prompt_tokens.formatted()) in · \($0.completion_tokens.formatted()) out" } ?? ""
            probeResult = "Test reply in \(timing) s\(usage)"
        }
    }
}
