import CloakChat
import CloakControl
import CloakFFI
import SwiftUI

/// Native sheet for invoking a typed Step 4 SIWA action under a Cloak grant
/// (and visibly verifying Cloak's refusal when selecting an action outside the grant).
struct SiwaActionRunnerSheet: View {
    let agent: SiwaAgentRecordDTO
    let grant: SiwaActionGrantDTO
    let catalog: [SiwaServiceActionInfoDTO]
    let settings: AppSettings
    let dataDir: String
    let onExecuted: () -> Void
    let onClose: () -> Void

    @State private var selectedActionCode: String
    @State private var bodyJSON: String
    @State private var busy = false
    @State private var lastResult: SiwaActionExecutionResultDTO?
    @State private var refusalError: (code: String, message: String)?

    private var online: Bool { settings.regentsOnline }
    private var torNeeded: Bool { settings.regentsTorNeeded }

    private var permittedActions: [SiwaServiceActionInfoDTO] {
        catalog.filter { grant.allowedActions.contains($0.code) }
    }

    private var ungrantedActions: [SiwaServiceActionInfoDTO] {
        catalog.filter { !grant.allowedActions.contains($0.code) }
    }

    private var selectedInfo: SiwaServiceActionInfoDTO? {
        catalog.first { $0.code == selectedActionCode }
    }

    private var isSelectedPermitted: Bool {
        grant.allowedActions.contains(selectedActionCode)
    }

    init(
        agent: SiwaAgentRecordDTO,
        grant: SiwaActionGrantDTO,
        catalog: [SiwaServiceActionInfoDTO],
        settings: AppSettings,
        dataDir: String,
        onExecuted: @escaping () -> Void,
        onClose: @escaping () -> Void
    ) {
        self.agent = agent
        self.grant = grant
        self.catalog = catalog
        self.settings = settings
        self.dataDir = dataDir
        self.onExecuted = onExecuted
        self.onClose = onClose
        let initialCode = grant.allowedActions.first ?? catalog.first?.code ?? "regents_check_in"
        let initialTemplate = catalog.first(where: { $0.code == initialCode })?.defaultBodyTemplate ?? ""
        _selectedActionCode = State(initialValue: initialCode)
        _bodyJSON = State(initialValue: initialTemplate)
    }

    var body: some View {
        ActionSheetChrome(
            title: "Run Typed SIWA Action",
            subtitle: "\(agent.name) · \(grant.taskLabel ?? "Scoped action grant")",
            symbol: "bolt.shield",
            width: 580,
            minWidth: 400,
            minHeight: 420,
            height: 540,
            onDismissRequest: { if !busy { onClose() } }
        ) {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    if !online {
                        InlineNoticeBanner("Running signed actions requires All modes with Offline Session off.", tone: .off)
                    } else if torNeeded {
                        InlineNoticeBanner("Tor routing is on, but Tor isn’t running. Start Tor before sending signed requests.", tone: .off)
                    }

                    SectionGroup("Choose typed action") {
                        Picker("Action", selection: $selectedActionCode) {
                            if !permittedActions.isEmpty {
                                Section("Permitted by this grant") {
                                    ForEach(permittedActions) { item in
                                        Text("\(item.productTitle) · \(item.title)").tag(item.code)
                                    }
                                }
                            }
                            if !ungrantedActions.isEmpty {
                                Section("Outside this grant (Cloak will refuse)") {
                                    ForEach(ungrantedActions) { item in
                                        Text("\(item.productTitle) · \(item.title) [not in grant]").tag(item.code)
                                    }
                                }
                            }
                        }
                        .accessibilityIdentifier("cloak.siwa.runner.action")
                        .onChange(of: selectedActionCode) { _, next in
                            lastResult = nil
                            refusalError = nil
                            bodyJSON = catalog.first(where: { $0.code == next })?.defaultBodyTemplate ?? ""
                        }

                        if let info = selectedInfo {
                            HStack(spacing: 8) {
                                StatusPill(isSelectedPermitted ? "In grant" : "Outside grant", isSelectedPermitted ? .ready : .attention)
                                if info.consequential {
                                    StatusPill("Consequential write", .attention, symbol: "exclamationmark.shield")
                                }
                                Text("\(info.method) \(info.path)")
                                    .font(.system(.caption, design: .monospaced))
                                    .foregroundStyle(.secondary)
                                    .textSelection(.enabled)
                            }
                            Text(info.summary)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }

                    if let info = selectedInfo, info.method != "GET" {
                        SectionGroup("JSON request body") {
                            TextEditor(text: $bodyJSON)
                                .font(.system(.caption, design: .monospaced))
                                .frame(minHeight: 84, maxHeight: 140)
                                .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(.separator))
                                .accessibilityIdentifier("cloak.siwa.runner.body")
                        }
                    }

                    if let refusalError {
                        InlineNoticeBanner(
                            "\(refusalError.message) (code: \(refusalError.code))",
                            title: "Refused by Cloak",
                            tone: .blocked
                        )
                    }

                    if let lastResult {
                        SectionGroup("Signed response") {
                            HStack(spacing: 8) {
                                StatusPill("HTTP \(lastResult.httpStatus)", (200..<300).contains(lastResult.httpStatus) ? .ready : .attention)
                                Text("\(lastResult.remainingCalls) calls left on grant")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                            Text(lastResult.responseBody.prettyPrinted)
                                .font(.system(.caption, design: .monospaced))
                                .textSelection(.enabled)
                                .padding(10)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .background(Color(nsColor: .textBackgroundColor), in: RoundedRectangle(cornerRadius: 8))
                                .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(.separator))
                        }
                    }
                }
                .padding(18)
                .frame(maxWidth: .infinity, alignment: .leading)
                .disabled(busy)
            }
        } footer: {
            if busy { ProgressView("Signing & sending…").controlSize(.small) }
            Spacer(minLength: 8)
            Button("Done", action: onClose).keyboardShortcut(.cancelAction).disabled(busy)
            Button(isSelectedPermitted ? "Sign & Send" : "Test Refusal") {
                runAction()
            }
            .buttonStyle(.cloakProminent)
            .disabled(busy || (isSelectedPermitted && (!online || torNeeded)))
            .accessibilityIdentifier("cloak.siwa.runner.run")
        }
        .modalEditingGuard(busy)
    }

    private func runAction() {
        guard !busy else { return }
        let code = selectedActionCode
        let trimmedBody = bodyJSON.trimmingCharacters(in: .whitespacesAndNewlines)
        let profile = settings.effectiveSecurityProfile.rawValue
        let offline = settings.offlineSessionEnforced
        let viaTor = settings.tokenTor
        let torProxy = Launch.supervisor.torSocket

        busy = true
        lastResult = nil
        refusalError = nil
        Task {
            defer { busy = false; onExecuted() }
            do {
                let res = try await SiwaIdentityBridge.executeAction(
                    dataDir: dataDir,
                    agentId: agent.agentId,
                    grantId: grant.grantId,
                    action: code,
                    bodyJson: trimmedBody.isEmpty ? nil : trimmedBody,
                    securityProfile: profile,
                    offlineSessionEnforced: offline,
                    viaTor: viaTor,
                    torSocksProxy: torProxy
                )
                lastResult = res
            } catch let ffiErr as CloakFFIError {
                refusalError = (ffiErr.code, ffiErr.message)
            } catch {
                refusalError = ("error", error.localizedDescription)
            }
        }
    }
}
