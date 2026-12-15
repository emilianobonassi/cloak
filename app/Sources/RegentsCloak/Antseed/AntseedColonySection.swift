import CloakAntseed
import CloakChat
import SwiftUI

struct AntseedColonySection: View {
    let mode: AntseedMode
    let chatModelID: String?
    let openModels: () -> Void
    let openChat: (String?) -> Void

    @State private var refreshing = false
    @State private var probe: Task<Void, Never>?
    @State private var probeResult: String?
    @State private var chatHandoff: Task<Void, Never>?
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
            if worker.poolContractUnverified {
                Label { Text("Worker could not verify a pool contract. Payment is uncertain.") } icon: { Image(systemName: "exclamationmark.triangle") }
                    .font(.callout).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            }
            if let message = worker.message {
                Label { Text(verbatim: message) } icon: { Image(systemName: "exclamationmark.triangle") }
                    .font(.callout).fixedSize(horizontal: false, vertical: true)
            }
            if !worker.active {
                if let reason = worker.readiness(model: chosen) { note(reason) }
                else {
                    note("Start saves this setup and runs the worker outside Tor and Cloak’s sandbox. The worker creates or reuses its key and signs in to the pool. Sharing continues outside this tab until stopped.")
                }
            } else if let session = worker.session, worker.phase != .starting {
                AntseedKeyValueRow(title: "Service", value: session.plan.service, monospaced: true, ltr: true)
                AntseedKeyValueRow(title: "Pool", value: session.plan.pool, monospaced: true, ltr: true)
                AntseedKeyValueRow(title: "Model", value: "\(session.model.model) · \(session.model.server)")
                if !mode.localModels.contains(session.model) {
                    note("Model missing. Stop sharing, restart your model server and refresh.", warning: true)
                }
                if let share = session.share?.trimmingCharacters(in: .whitespacesAndNewlines), !share.isEmpty, worker.phase == .sharing {
                    let pct = Double(share).flatMap { $0.isFinite ? min(max($0, 0), 100).formatted(.number.precision(.fractionLength(0...2))) : nil } ?? share
                    AntseedKeyValueRow(title: "Worker share", value: "\(pct)% reported by pool").monospacedDigit()
                }
                if worker.phase == .retrying { note("The worker is retrying. Stop to edit the pool address.") }
            }
        }.onDisappear { chatHandoff?.cancel() }
        if !worker.active || worker.installation != nil { setup }
        if !worker.active {
            model
            pool
        }
        if let session = worker.session, worker.phase != .starting {
            activity(session)
            estimates(session)
        }
    }

    @ViewBuilder private var actions: some View {
        if worker.active {
            if worker.phase == .stopping {
                ProgressView().controlSize(.small).accessibilityLabel("Stopping")
            } else {
                if worker.phase == .sharing, let chat, worker.session?.model == chat {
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
        case .idle: CalmStatusLabel("Off", .off)
        case .starting: CalmStatusLabel("Checking setup", .working)
        case .connecting: CalmStatusLabel("Connecting", .working)
        case .waiting: CalmStatusLabel("Awaiting pool", .working)
        case .sharing: CalmStatusLabel("Service accepted", .ready)
        case .retrying: CalmStatusLabel("Reconnecting", .working)
        case .stopping: CalmStatusLabel("Stopping", .working)
        case .stopUnconfirmed: CalmStatusLabel("Stop unconfirmed", .blocked)
        case .stopped: CalmStatusLabel("Stopped", .off)
        case .failed: CalmStatusLabel("Failed", .blocked)
        }
    }

    private var setup: some View {
        Section("Pool worker") {
            LabeledContent("Antseed") {
                TMFlowLayout(spacing: 8) {
                    if worker.checking { ProgressView().controlSize(.small).accessibilityLabel("Checking worker") }
                    else if let issue = worker.installation { CalmStatusLabel(issue.words, .attention) }
                    else if worker.installed { CalmStatusLabel("Installed", .ready) }
                    Button("Check Again") { Task { await worker.checkInstallation() } }
                        .disabled(worker.checking).fixedSize().accessibilityIdentifier("colony.check")
                }
            }
            if let issue = worker.installation {
                if let detail = issue.detail { note(detail) }
                AntseedCopyable(text: Antseed.colonyInstall)
                DownloadSourceLink(url: Antseed.colonyPackage).environment(\.layoutDirection, .leftToRight)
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
                note("Start a chat model in Ollama, LM Studio, llama-server, mlx-serve, Basalt Mac or TensorFold, then refresh.")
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
                note("This server receives decrypted prompts. Its plugins or remote routes may send them off this Mac.")
            }
        }
        .onChange(of: chosen) { cancelProbe() }
        .onDisappear { cancelProbe() }
    }

    private var pool: some View {
        @Bindable var worker = mode.colony
        return Section("Pool") {
            TextField("Address", text: $worker.plan.pool, prompt: Text("wss://pool.example.org"), axis: .vertical)
                .autocorrectionDisabled().environment(\.layoutDirection, .leftToRight).accessibilityIdentifier("colony.pool")
            if !worker.plan.trimmedPool.isEmpty, let prob = worker.plan.poolProblem { note(prob, warning: true) }
            TextField("Service", text: $worker.plan.service, prompt: Text("Name from pool operator"), axis: .vertical)
                .autocorrectionDisabled().environment(\.layoutDirection, .leftToRight).accessibilityIdentifier("colony.service")
            if !worker.plan.trimmedService.isEmpty, let prob = worker.plan.serviceProblem { note(prob, warning: true) }
            Picker("Network", selection: $worker.plan.chain) {
                Text("Base").tag(ColonyPlan.Chain.base)
                Text("Base Sepolia").tag(ColonyPlan.Chain.test)
            }
            Stepper(value: $worker.plan.freePerHour, in: 0...10_000) {
                let value = Text(worker.plan.freePerHour == 0 ? "Off" : "Up to \(worker.plan.freePerHour.formatted()) per hour").monospacedDigit()
                ViewThatFits(in: .horizontal) {
                    LabeledContent("Free requests") { value }
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Free requests")
                        value.font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                }
            }.accessibilityIdentifier("colony.free")
            note(worker.plan.freePerHour == 0 ? "Free requests are off — free pools need a limit > 0 to accept work. The worker takes one request at a time and resets on restart." : "The worker takes one request at a time. Limit resets on restart. Checks can still run.", warning: worker.plan.freePerHour == 0)
            DisclosureGroup("Model revision") {
                TextField("Pin", text: $worker.plan.pin, prompt: Text("owner/model@commit"), axis: .vertical)
                    .autocorrectionDisabled().environment(\.layoutDirection, .leftToRight)
                if !worker.plan.trimmedPin.isEmpty, let prob = worker.plan.pinProblem { note(prob, warning: true) }
                note("Only declare a revision you verified locally. Cloak cannot attest the model or device.")
            }
        }
    }

    private func activity(_ session: ColonyWorker.Session) -> some View {
        Section(worker.active ? "Session" : "Last session") {
            let counts = "Channel \(session.metered.formatted()) · Free \(session.free.formatted()) · Checks \(session.checks.formatted())"
            ViewThatFits(in: .horizontal) {
                LabeledContent("Request starts") { Text(verbatim: counts).monospacedDigit() }
                VStack(alignment: .leading, spacing: 3) {
                    Text("Request starts")
                    Text(verbatim: counts).font(.callout).monospacedDigit().foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
            }
            note("The worker reports starts only. It does not report completions, token counts or GPU usage.")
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
            if let address = session.address {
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
                    Button(worker.estimateProblem == nil ? "Get Report" : "Retry Report") { worker.refreshEstimate() }
                        .fixedSize().accessibilityIdentifier("colony.report")
                }
                if !worker.installed { note("Reinstall the worker to request a report.") }
                note("Get Report signs a separate request with the worker key. Figures are pool estimates. Payout links, claims and verified balances are unavailable here.")
            } else {
                note("The worker has not reported its address.")
            }
        }
    }

    private func note(_ text: String, warning: Bool = false) -> some View {
        Text(verbatim: text).font(.callout).foregroundStyle(warning ? Color.orange : Color.secondary)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func cancelProbe() {
        probe?.cancel(); probe = nil; probeResult = nil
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
