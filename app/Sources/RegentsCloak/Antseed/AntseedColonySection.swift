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
            if let verdict = worker.poolCodeVerdict, let notice = verdict.notice {
                Label { Text(verbatim: notice) } icon: { Image(systemName: "exclamationmark.triangle") }
                    .font(.callout).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            }
            if let message = worker.message {
                Label { Text(verbatim: message) } icon: { Image(systemName: "exclamationmark.triangle") }
                    .font(.callout).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            }
            if !worker.active {
                if let reason = worker.readiness(model: chosen) { note(reason) }
                else {
                    note("Built directly into Cloak — no Antseed Colony app or Node.js required. Uses direct wss:// outside Tor with end-to-end encryption to this Mac, and pauses automatically if Cloak local AI needs memory.")
                }
            } else if let session = worker.session, worker.phase != .starting {
                AntseedKeyValueRow(title: "Service", value: session.plan.service, monospaced: true, ltr: true)
                AntseedKeyValueRow(title: "Pool", value: session.plan.pool, monospaced: true, ltr: true)
                AntseedKeyValueRow(title: "Model", value: "\(session.model.model) · \(session.model.server)")
                if !mode.localModels.contains(session.model) {
                    note("Model missing. Stop sharing, restart your model server and refresh.", warning: true)
                }
                if let share = session.share?.trimmingCharacters(in: .whitespacesAndNewlines), !share.isEmpty,
                   worker.phase == .sharing || worker.phase == .paused {
                    let pct = Double(share).flatMap { $0.isFinite ? min(max($0, 0), 100).formatted(.number.precision(.fractionLength(0...2))) : nil } ?? share
                    AntseedKeyValueRow(title: "Worker share", value: "\(pct)% reported by pool").monospacedDigit()
                }
                if let prot = worker.protection { note(prot.summary) }
                if worker.phase == .retrying { note("Reconnecting to pool. Stop to edit pool settings.") }
            }
        }.onDisappear { chatHandoff?.cancel() }

        if let issue = worker.installation {
            Section("Built-in worker identity") {
                LabeledContent("Status") {
                    TMFlowLayout(spacing: 8) {
                        StatusPill(issue.words, .attention)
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
                .autocorrectionDisabled().environment(\.layoutDirection, .leftToRight).accessibilityIdentifier("colony.pool")
            if !worker.plan.trimmedPool.isEmpty, let prob = worker.plan.poolProblem { note(prob, warning: true) }

            if !worker.poolOffers.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 6) {
                        Text("Models accepted by pool").font(.subheadline.weight(.medium))
                        if worker.poolIsFreePool { StatusPill("Free pool", .ready) }
                    }
                    TMFlowLayout(spacing: 6) {
                        ForEach(worker.poolOffers) { offer in
                            let fits = offer.fitsHostMemory()
                            let selected = worker.plan.trimmedService == offer.service
                            let hint = offer.estimatedMinMemoryGiB.map { " (\($0)GB+)" } ?? ""
                            Button {
                                worker.applyOffer(offer)
                            } label: {
                                Label(
                                    "\(offer.service)\(hint)",
                                    systemImage: selected ? "checkmark.circle.fill" : (fits ? "cpu" : "exclamationmark.triangle")
                                )
                            }
                            .buttonStyle(.bordered)
                            .tint(selected ? .accentColor : (fits ? .secondary : .orange))
                            .disabled(!fits)
                            .help(fits ? offer.model : "Needs ~\(offer.estimatedMinMemoryGiB ?? 0) GB unified memory on this Mac.")
                        }
                    }
                }
            }

            TextField("Service", text: $worker.plan.service, prompt: Text("Name from pool operator (e.g. qwen3.5-9b)"), axis: .vertical)
                .autocorrectionDisabled().environment(\.layoutDirection, .leftToRight).accessibilityIdentifier("colony.service")
            if !worker.plan.trimmedService.isEmpty, let prob = worker.plan.serviceProblem { note(prob, warning: true) }

            Picker("Network", selection: $worker.plan.chain) {
                Text("Base").tag(ColonyPlan.Chain.base)
                Text("Base Sepolia").tag(ColonyPlan.Chain.test)
            }
            Stepper(value: $worker.plan.freePerHour, in: 0...10_000, step: 10) {
                let value = Text(worker.plan.freePerHour == 0 ? "Off" : "Up to \(worker.plan.freePerHour.formatted()) per hour").monospacedDigit()
                ViewThatFits(in: .horizontal) {
                    LabeledContent("Free requests") { value }
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Free requests")
                        value.font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                }
            }.accessibilityIdentifier("colony.free")
            note(
                worker.plan.freePerHour == 0
                    ? "Free requests are off — Free pools need a limit > 0 to send traffic."
                    : "Serves up to \(worker.plan.freePerHour.formatted()) free buyer requests per hour (one at a time). Pool health checks always run.",
                warning: worker.plan.freePerHour == 0
            )

            DisclosureGroup("Model revision & custom RPC") {
                TextField("Pin", text: $worker.plan.pin, prompt: Text("owner/model@40-char-commit"), axis: .vertical)
                    .autocorrectionDisabled().environment(\.layoutDirection, .leftToRight)
                if !worker.plan.trimmedPin.isEmpty, let prob = worker.plan.pinProblem { note(prob, warning: true) }
                TextField("Custom RPC (optional)", text: $worker.plan.customRPC, prompt: Text("https://base.gateway.tenderly.co"), axis: .vertical)
                    .autocorrectionDisabled().environment(\.layoutDirection, .leftToRight)
                if !worker.plan.trimmedCustomRPC.isEmpty, let prob = worker.plan.rpcProblem { note(prob, warning: true) }
                TextField("Channels contract (optional)", text: $worker.plan.channelsOverride, prompt: Text("0x…"), axis: .vertical)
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
                    ForEach(mode.localModels) { Text(verbatim: "\($0.model) · \($0.server)").tag($0.id) }
                }.accessibilityIdentifier("colony.model")
            } else {
                note("Start a chat model in Cloak’s local mlx-serve / llama-server, Ollama, LM Studio, Basalt Mac, or TensorFold, then refresh.")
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
            DisclosureGroup("Activity") {
                if session.events.isEmpty {
                    note("No events yet.")
                } else {
                    VStack(alignment: .leading, spacing: 6) {
                        ForEach(session.events) { event in
                            HStack(alignment: .firstTextBaseline, spacing: 10) {
                                Text(verbatim: AntseedFormat.timestamp(event.date, seconds: true))
                                    .monospacedDigit().foregroundStyle(.secondary).fixedSize()
                                Text(verbatim: event.text).fixedSize(horizontal: false, vertical: true)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            }
                        }
                    }.font(.callout).frame(maxWidth: .infinity, alignment: .leading).padding(.vertical, 6)
                }
            }
        }
    }

    private func estimates(_ session: ColonyWorker.Session) -> some View {
        Section("Pool estimates") {
            AntseedKeyValueRow(title: worker.active ? "Source" : "Last pool", value: session.plan.pool, monospaced: true, ltr: true)
            if let address = session.address ?? worker.workerAddress {
                LabeledContent("Worker") {
                    HStack(spacing: 4) {
                        Text(verbatim: ShieldedWalletAddress.short(address)).monospaced()
                            .environment(\.layoutDirection, .leftToRight).tip(address).accessibilityLabel(address)
                        CopyButton("Copy Worker Address", text: address)
                    }
                }
                if let report = worker.estimate {
                    LabeledContent("Today") { Text(verbatim: "\(AntseedFormat.groupDecimalString(report.today)) USDC").monospacedDigit() }
                    LabeledContent("7 days") { Text(verbatim: "\(AntseedFormat.groupDecimalString(report.week)) USDC").monospacedDigit() }
                    LabeledContent("All time") { Text(verbatim: "\(AntseedFormat.groupDecimalString(report.total)) USDC").monospacedDigit() }
                    LabeledContent("Total requests") { Text(verbatim: report.requests.formatted()).monospacedDigit() }
                    if report.outputTokens > 0 {
                        LabeledContent("Output tokens") { Text(verbatim: report.outputTokens.formatted()).monospacedDigit() }
                    }
                    LabeledContent("Last report") { Text(report.readAt, format: .dateTime.month().day().hour().minute().second()).monospacedDigit() }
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
        Section("Payout wallet link") {
            if let linked = worker.linkedPayoutWallet {
                LabeledContent("Linked payout wallet") {
                    HStack(spacing: 4) {
                        Text(verbatim: ShieldedWalletAddress.short(linked)).monospaced()
                            .environment(\.layoutDirection, .leftToRight).tip(linked)
                        CopyButton("Copy Payout Wallet", text: linked)
                    }
                }
            }
            TextField("Payout wallet (0x…)", text: $payoutWalletInput, prompt: Text("0x…"))
                .autocorrectionDisabled().environment(\.layoutDirection, .leftToRight)
            HStack(spacing: 8) {
                Button(worker.linkingPayout ? "Signing…" : "Sign Link Code") {
                    Task { await worker.generatePayoutLink(wallet: payoutWalletInput) }
                }
                .disabled(worker.linkingPayout || payoutWalletInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                .fixedSize().accessibilityIdentifier("colony.linkPayout")
                if let link = worker.pendingPayoutLink {
                    CopyButton("Copy antseed-link Code", text: link.code)
                }
            }
            if let err = worker.payoutLinkError { note(err, warning: true) }
            if let link = worker.pendingPayoutLink {
                AntseedKeyValueRow(title: "Link code", value: link.code, monospaced: true, ltr: true)
                note("Paste this code into the Antseed dashboard (Rewards → Link a Mac) to bind your payout wallet on Base.")
            } else {
                note("Requires Touch ID or your Mac password. Cloak only signs links for verified AntseedColonyPool contracts.")
            }
        }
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
                joinImportMessage = "Imported pool settings from \(url.lastPathComponent). Click Inspect Pool Models to view accepted models."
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

    private func cancelProbe() { probe?.cancel(); probe = nil; probeResult = nil }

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
