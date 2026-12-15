import AppKit
import CloakChat
import CloakControl
import CloakFFI
import CloakSupervisor
import SwiftUI

struct RegentsAgentsButton: View {
    var prominent = false
    var agentID: String?
    var body: some View {
        let label = prominent ? "Pair agent" : "Agents"
        Button { AppDelegate.current?.mainSelection.activeSheet = .agents(agentID) } label: {
            ViewThatFits(in: .horizontal) {
                Label(label, systemImage: "person.crop.circle.badge.plus").fixedSize()
                Image(systemName: "person.crop.circle.badge.plus")
            }
        }.buttonStyle(CloakPushButtonStyle(prominent: prominent)).controlSize(.small)
            .accessibilityLabel(label).accessibilityIdentifier("cloak.agents.open").tip("Pair a Regents agent or check permissions")
    }
}

/// Only the owner sheet can submit a pairing code. It never enters a product lookup or chat.
struct RegentsAgentsPanel: View {
    let settings: AppSettings, selection: MainWindowSelection
    let initialID: String?
    @State private var agents: [RegentsItem]?
    @State private var selected = ""
    @State private var name = ""
    @State private var code = ""
    @State private var progress: String?
    @State private var problem: String?
    @State private var showCodePage = false
    @State private var opTask: Task<Void, Never>?
    @State private var opSeq: UInt64 = 0
    private var busy: Bool { progress != nil }
    private var online: Bool { settings.regentsOnline }
    private var torNeeded: Bool { settings.regentsTorNeeded }

    var body: some View {
        ActionSheetChrome(title: "Agents", subtitle: "Pairing links an agent to your Regents account. Set app permissions separately in Cloak Incognito.", symbol: "person.2", height: 460, onDismissRequest: close) {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    if let agents {
                        if !agents.isEmpty {
                            Picker("Agent", selection: Binding(get: { selected }, set: { code = ""; problem = nil; selected = $0 })) {
                                ForEach(agents, id: \.input) { agent in Text(agent.title).tag(agent.input) }
                                Text("Create another agent…").tag("")
                            }.accessibilityIdentifier("cloak.agents.identity")
                        }
                        if let agent = agents.first(where: { $0.input == selected }) { details(agent) }
                        else { creation }
                    } else if !busy { Button("Reload agents", action: refresh) }
                    if !online { InlineNoticeBanner("Pairing and online checks require All modes with Offline Session off. You can still create an agent on this Mac.", tone: .off) }
                    else if torNeeded { InlineNoticeBanner("Tor routing is on, but Tor isn’t running. Start Tor before pairing or checking status on Regents.", tone: .off) }
                    if let problem { InlineNoticeBanner(problem, tone: .attention) }
                }.padding(18).frame(maxWidth: .infinity, alignment: .leading).disabled(busy)
            }
        } footer: {
            Button("Open Cloak Incognito") {
                close()
                let origin = selection.sphere
                selection.connectedAppsTab = .apps
                if origin != .connectedApps { selection.navigate(to: .connectedApps, returnTo: .init(sphere: origin, label: origin.fullTitle)) }
            }.disabled(busy).accessibilityIdentifier("cloak.agents.incognito")
            Spacer()
            if let progress { ProgressView(progress).controlSize(.small) }
            Button("Done", action: close).keyboardShortcut(.cancelAction).disabled(busy)
        }
        .modalEditingGuard(busy)
        .onAppear(perform: refresh)
        .onChange(of: online) { _, isOnline in code = ""; showCodePage = false; if !isOnline { cancelOp() } }
        .onChange(of: torNeeded) { _, needed in if needed { cancelOp() } }
        .onChange(of: settings.activeProjectProfileID) { cancelOp(); code = ""; showCodePage = false; selection.activeSheet = nil }
        .onDisappear { cancelOp(); code = "" }
        .sheet(isPresented: $showCodePage) {
            let url = URL(string: "https://regents.sh/account/agents")!
            ExternalBrowserConfirmSheet(url: url, onConfirm: {
                if online && !NSWorkspace.shared.open(url) { problem = "The browser couldn’t open the Agents page." }
            }, onClose: { showCodePage = false })
        }
    }

    @ViewBuilder private var creation: some View {
        let label = name.trimmingCharacters(in: .whitespacesAndNewlines)
        SectionGroup("Create a local agent") {
            Text("Give the agent a name on this Mac. You can then pair it with a one-time code from regents.sh.")
                .fixedSize(horizontal: false, vertical: true)
            TextField("Agent name", text: $name).textFieldStyle(.roundedBorder).accessibilityIdentifier("cloak.agents.name")
            if label.unicodeScalars.count > 80 { Text("Use up to 80 characters.") }
            Button("Create local agent") { submit("create", label) }.buttonStyle(.cloakProminent)
                .disabled(!(1...80).contains(label.unicodeScalars.count)).accessibilityIdentifier("cloak.agents.create")
        }
    }

    @ViewBuilder private func details(_ agent: RegentsItem) -> some View {
        SectionGroup(agent.kind) { Text(agent.detail).textSelection(.enabled).fixedSize(horizontal: false, vertical: true) }
        if !agent.op.isEmpty {
            Divider()
            if agent.op == "pair" {
                let length = code.trimmingCharacters(in: .whitespacesAndNewlines).utf8.count
                SectionGroup("Pair with Regents") {
                    Text("Get a one-time code from regents.sh. Pairing sends this agent’s identity and code to Regents.")
                        .fixedSize(horizontal: false, vertical: true)
                    HStack {
                        SecureField("One-time pairing code", text: $code).textFieldStyle(.roundedBorder).privacySensitive().accessibilityIdentifier("cloak.agents.code")
                        Button("Pair agent") { submit("pair", agent.input) }.buttonStyle(.cloakProminent)
                            .disabled(!(1...128).contains(length) || torNeeded).accessibilityIdentifier("cloak.agents.pair")
                    }
                    if length > 128 { Text("Use a code of up to 128 characters.") }
                }.disabled(!online)
            }
            TMFlowLayout(spacing: 8) {
                Button { code = ""; showCodePage = true } label: { Label(agent.op == "pair" ? "Get pairing code" : "Manage on Regents", systemImage: "arrow.up.right") }
                    .accessibilityIdentifier("cloak.agents.web")
                Button("Check pairing on Regents") { submit("status", agent.input) }.disabled(torNeeded).accessibilityIdentifier("cloak.agents.status")
            }.disabled(!online)
        }
    }

    private func cancelOp() {
        opSeq &+= 1
        opTask?.cancel()
        opTask = nil
        progress = nil
    }

    private func close() { if !busy { cancelOp(); code = ""; selection.activeSheet = nil } }

    private func refresh() {
        guard !busy else { return }
        opSeq &+= 1
        let seq = opSeq
        progress = "Reading agents…"; problem = nil
        let call = RegentsWorkCall(settings, "identities")
        opTask = Task {
            defer { if opSeq == seq { progress = nil; opTask = nil } }
            do {
                let page = try await call.read()
                guard !Task.isCancelled, opSeq == seq else { return }
                agents = page.items
                if let initialID { selected = page.items.first { $0.input == initialID }?.input ?? "" }
                else { selected = page.items.first?.input ?? "" }
            } catch {
                guard !Task.isCancelled, opSeq == seq else { return }
                problem = error.localizedDescription
            }
        }
    }

    private func submit(_ op: String, _ input: String) {
        guard !busy, op == "create" || (online && !torNeeded) else { return }
        opSeq &+= 1
        let seq = opSeq
        var request = ["op": op, "input": input]
        if op == "pair" { request["code"] = code.trimmingCharacters(in: .whitespacesAndNewlines) }
        code = ""; problem = nil
        progress = op == "create" ? "Creating…" : op == "pair" ? "Pairing…" : "Checking…"
        let call = RegentsWorkCall(settings, request: request)
        opTask = Task {
            defer { if opSeq == seq { progress = nil; opTask = nil } }
            do {
                let updated = try await call.readAgent()
                guard !Task.isCancelled, opSeq == seq, op == "create" || (online && !torNeeded) else { return }
                if let index = agents?.firstIndex(where: { $0.input == updated.input }) { agents?[index] = updated }
                else { agents?.append(updated) }
                selected = updated.input; name = ""
                AccessibilityNotification.Announcement(updated.kind).post()
            } catch {
                guard !Task.isCancelled, opSeq == seq else { return }
                problem = error.localizedDescription; AccessibilityNotification.Announcement(error.localizedDescription).post()
            }
        }
    }
}
