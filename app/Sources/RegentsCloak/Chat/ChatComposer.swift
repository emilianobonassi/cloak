import AppKit
import CloakChat
import CloakControl
import CloakFFI
import SwiftUI
import UniformTypeIdentifiers

@MainActor
func pickLocalFiles(for chat: Chat) {
    let panel = NSOpenPanel()
    panel.title = "Attach Files"; panel.message = "PDFs, photos, recordings, text or code. Files stay on this Mac; recordings may need a speech language download."
    panel.canChooseFiles = true; panel.canChooseDirectories = false; panel.allowsMultipleSelection = true
    let handle: (NSApplication.ModalResponse) -> Void = { if $0 == .OK, !panel.urls.isEmpty { chat.attachLocalFiles(panel.urls) } }
    NSApp.activate(ignoringOtherApps: true)
    if let window = NSApp.keyWindow ?? NSApp.mainWindow { panel.beginSheetModal(for: window, completionHandler: handle) } else { panel.begin(completionHandler: handle) }
}

struct Compose: View {
    private struct FocusKey: Hashable { var selection: UUID?; var tick: Int }

    @Bindable var chat: Chat
    var fixedConversationID: UUID? = nil
    let showDetails, showNearSettings, showLlamaSettings, showLocalAccessSettings: () -> Void
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.colorScheme) private var colorScheme
    @State private var agentToast: Bool?
    @State private var agentToastTask: Task<Void, Never>?
    @State private var isDroppingLocalFiles = false
    @ScaledMetric(relativeTo: .callout) private var toastDotSize: CGFloat = 7
    @ScaledMetric(relativeTo: .body) private var composerFontSize: CGFloat = 14.5
    private static let attachmentsStayHere = "Attachments stay on this Mac. Drop files in a \(Chat.Kind.llama.name) chat, or paste a text excerpt here."

    private func ensureTargetSelected() { if let id = fixedConversationID, chat.selection != id { chat.selection = id } }

    var body: some View {
        let conversation = fixedConversationID.flatMap { id in chat.conversations.first { $0.id == id } } ?? chat.selected
        let mode = conversation.map(chat.kind(of:)) ?? chat.kind
        let agent = conversation.map(chat.isAgent) ?? false, near = conversation.map(chat.isNear) ?? false, llama = conversation.map(chat.isLlama) ?? false
        let running = conversation.flatMap { chat.agent.runs[$0.id] } != nil, answering = conversation.flatMap { chat.answering[$0.id] } != nil
        let neverReword = !agent && !near && !llama && chat.settings.neverReword
        let sends = neverReword || near || (!agent && !chat.settings.review), label = agent ? "Task" : "Message"

        VStack(alignment: .leading, spacing: 10) {
            if let conversation, let stop = chat.stops[conversation.id], stop.turn == nil {
                Notice(symbol: "exclamationmark.circle.fill", tint: .orange, title: stop.title, detail: stop.detail) { chat.stops[conversation.id] = nil }
            }
            if let problem = chat.problem {
                Notice(symbol: "externaldrive.badge.exclamationmark", tint: .red, title: problem.title, detail: problem.detail) { chat.problem = nil }
            }
            statusBanner(mode: mode, agent: agent, near: near, llama: llama, sends: sends, conversation: conversation)
            if chat.rewordsElsewhere { RewordingElsewhere(cancel: chat.cancel) }
            if !near, !llama { DetailsRow(chat: chat) }
            if let enabled = agentToast {
                HStack(spacing: 6) {
                    Image(systemName: "circle.fill").font(.system(size: toastDotSize, weight: .bold)).foregroundStyle(enabled ? Color.green : Color.secondary).accessibilityHidden(true)
                    Image(systemName: Chat.Kind.agentSymbol).imageScale(.small).accessibilityHidden(true)
                    Text(enabled ? "Local agent box enabled" : "Local agent box disabled").font(.callout.weight(.medium))
                }.padding(.horizontal, 12).padding(.vertical, 6).glassEffect(.regular, in: .capsule).transition(.opacity.combined(with: .move(edge: .bottom)))
            }
            if llama, (!chat.localAttachments.isEmpty || chat.attachingLocalFiles || chat.localAttachmentError != nil) { attachmentsSection }
            if conversation?.isContextIsolated == true {
                Text("\(conversation?.taskmarketTitle != nil ? "Taskmarket" : "Isolated chat") · Project notes, memory, skills and folder search are off for this chat.")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            } else if llama { localSkillAndGroundingBar(conversation: conversation) }
            voiceBanner
            if !llama, let cloudNotice = chat.cloudComposerNotice {
                InlineNoticeBanner(cloudNotice, tone: .attention, symbol: "exclamationmark.shield.fill") { chat.cloudComposerNotice = nil }
            }
            inputBubble(mode: mode, label: label, llama: llama, near: near, agent: agent, sends: sends, neverReword: neverReword, running: running, answering: answering, conversation: conversation)
        }
        .frame(maxWidth: 760)
        .frame(maxWidth: .infinity)
        .padding(.horizontal, 18)
        .padding(.top, 4)
        .padding(.bottom, 14)
        .animation(reduceMotion ? nil : Motion.settle, value: chat.picks.details)
        .animation(reduceMotion ? nil : Motion.settle, value: agentToast)
        .onAppear { if chat.localSkillCatalog.isEmpty { chat.refreshLocalSkillCatalog() } }
        .onDisappear { agentToastTask?.cancel(); agentToast = nil; chat.voice.stopAll() }
    }

    @ViewBuilder
    private func statusBanner(mode: Chat.Kind, agent: Bool, near: Bool, llama: Bool, sends: Bool, conversation: Conversation?) -> some View {
        if let autoStart = chat.autoStarting {
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small); Text("Starting Cloak…").fontWeight(.medium)
                    Text(timerInterval: autoStart.started...Date.distantFuture, countsDown: false).monospacedDigit().foregroundStyle(.secondary)
                    Spacer(); Button("Stop") { chat.stopAutoStart() }.controlSize(.small)
                }
                StartupProgressView(supervisor: chat.supervisor)
            }.padding(.horizontal, 12).padding(.vertical, 10).background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 10))
        } else if llama {
            if let block = chat.llamaBlock, conversation?.turns.isEmpty != true {
                LlamaStop(block: block, showDetails: showDetails, showLlamaSettings: showLlamaSettings)
            }
        } else if near {
            if chat.nearMode.route == nil, !chat.canAutoStart {
                Waiting(supervisor: chat.supervisor, download: chat.rewordingDownload, to: "send through Tor", autoStarts: false, showDetails: showDetails)
            }
        } else if mode == .token, !agent, !chat.settings.tokenTor {
        } else if chat.supervisor.phase != .running, !(chat.canAutoStart && (chat.supervisor.phase == .paused || chat.supervisor.phase == .ready)) {
            Waiting(supervisor: chat.supervisor, download: chat.rewordingDownload, to: agent ? "run" : sends ? "send" : "rewrite", autoStarts: chat.canAutoStart, showDetails: showDetails)
        }
    }

    @ViewBuilder private var attachmentsSection: some View {
        VStack(alignment: .leading, spacing: 6) {
            if !chat.localAttachments.isEmpty || chat.attachingLocalFiles {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 6) {
                        ForEach(chat.localAttachments) { item in
                            DraftAttachmentChip(item: item, modelSupportsImages: chat.localModelSupportsImages) { chat.removeLocalAttachment(item.id) }
                        }
                        if chat.attachingLocalFiles {
                            HStack(spacing: 5) { ProgressView().controlSize(.mini); StatusPill(chat.attachingMediaFiles ? "Transcribing" : "Reading file", .working) }
                        }
                    }
                }
                if chat.hasUnsupportedImageAttachment {
                    InlineNoticeBanner(text: "Active model (\(chat.activeModelName(for: .llama))) can't view images — only text. Switch to a vision model before sending.", tone: .attention, symbol: "eye.slash.fill") {
                        if let vision = chat.recommendedVisionDownload {
                            Button(vision.state == .installed ? "Switch to \(vision.model.label)" : "Download \(vision.model.label)") { chat.switchToRecommendedVisionModel() }
                                .buttonStyle(.cloakProminent).controlSize(.mini)
                        }
                        Button("Models…", action: showLlamaSettings).controlSize(.mini)
                    }
                } else if chat.hasOCROnlyImageAttachment {
                    InlineNoticeBanner(text: "Reading text only — \(chat.activeModelName(for: .llama)) can't see the picture's layout or charts.", tone: .off, symbol: "doc.text.viewfinder") {
                        if let vision = chat.recommendedVisionDownload {
                            Button(vision.state == .installed ? "Use \(vision.model.label)" : "Get \(vision.model.label)") { chat.switchToRecommendedVisionModel() }.controlSize(.mini)
                        }
                    }
                }
            }
            if let error = chat.localAttachmentError {
                HStack(spacing: 6) {
                    Image(systemName: "exclamationmark.circle").foregroundStyle(.orange).accessibilityHidden(true)
                    Text(error).foregroundStyle(.secondary); Spacer(minLength: 0)
                    Button { chat.localAttachmentError = nil } label: { Label("Dismiss", systemImage: "xmark").labelStyle(.iconOnly).font(.caption2).frame(width: 18, height: 18) }.buttonStyle(.tactile(Circle(), pressScale: 0.90)).tip("Dismiss")
                }.font(.caption)
            }
        }
    }

    @ViewBuilder private var voiceBanner: some View {
        if chat.voice.isListening {
            HStack(spacing: 8) {
                VoiceLevelBars(level: chat.voice.level)
                Text(chat.voice.statusTitle).font(.caption.weight(.medium)).foregroundStyle(.secondary)
                Spacer(minLength: 0)
                Button("Stop") { chat.voice.stopDictation() }.controlSize(.mini)
            }.padding(.horizontal, 10).padding(.vertical, 5)
                .background(Color.red.opacity(0.08), in: Capsule()).overlay(Capsule().strokeBorder(Color.red.opacity(0.22), lineWidth: 0.75))
        } else if let voiceError = chat.voice.errorInfo {
            HStack(spacing: 6) {
                Image(systemName: "mic.slash").foregroundStyle(.orange).accessibilityHidden(true)
                Text(voiceError.message).foregroundStyle(.secondary); Spacer(minLength: 0)
                if let pane = voiceError.settingsPane { Button(pane.buttonTitle) { chat.voice.openSettings(pane) }.controlSize(.mini) }
                Button { chat.voice.dismissError() } label: { Label("Dismiss", systemImage: "xmark").labelStyle(.iconOnly).font(.caption2).frame(width: 18, height: 18) }.buttonStyle(.tactile(Circle(), pressScale: 0.90)).tip("Dismiss")
            }.font(.caption)
        }
    }

    private func inputBubble(
        mode: Chat.Kind,
        label: String,
        llama: Bool,
        near: Bool,
        agent: Bool,
        sends: Bool,
        neverReword: Bool,
        running: Bool,
        answering: Bool,
        conversation: Conversation?
    ) -> some View {
        let placeholder = agent ? "Give the agent a task…" : "Ask Cloak"
        let hasDraftOrFiles = !Chat.isBlank(chat.draft) || (llama && !chat.localAttachments.isEmpty)
        let modelDisplay = chat.activeModelName(for: mode, conversation: conversation)
        let bubbleShape = RoundedRectangle(cornerRadius: 24, style: .continuous)
        let bubbleFill = colorScheme == .dark ? Color.primary.opacity(0.065) : Color(nsColor: .textBackgroundColor)
        let borderColor: Color = if chat.voice.isListening {
            Color.red.opacity(0.65)
        } else if llama && isDroppingLocalFiles {
            Color.accentColor
        } else {
            Color.primary.opacity(colorScheme == .dark ? 0.14 : 0.12)
        }

        return VStack(alignment: .leading, spacing: 6) {
            TextBox(
                text: $chat.draft,
                label: label,
                maxHeight: 168,
                fontSize: composerFontSize,
                autofocus: true,
                focusTrigger: FocusKey(selection: conversation?.id ?? chat.selection, tick: chat.composerFocus),
                submit: {
                    ensureTargetSelected()
                    chat.submit()
                }
            ) { urls in
                if llama {
                    ensureTargetSelected()
                    chat.attachLocalFiles(urls)
                } else {
                    chat.cloudComposerNotice = Self.attachmentsStayHere
                }
            }
            .overlay(alignment: .topLeading) {
                if chat.draft.isEmpty {
                    Text(placeholder)
                        .font(.system(size: composerFontSize))
                        .foregroundStyle(.tertiary)
                        .padding(.leading, 7)
                        .padding(.top, 5)
                        .allowsHitTesting(false)
                        .accessibilityHidden(true)
                }
            }

            composerActionRow(
                mode: mode,
                llama: llama,
                near: near,
                agent: agent,
                sends: sends,
                neverReword: neverReword,
                running: running,
                answering: answering,
                hasDraftOrFiles: hasDraftOrFiles,
                modelDisplay: modelDisplay,
                conversation: conversation
            )
        }
        .padding(.horizontal, 14)
        .padding(.top, 10)
        .padding(.bottom, 10)
        .background(bubbleFill, in: bubbleShape)
        .overlay(
            bubbleShape.strokeBorder(
                borderColor,
                lineWidth: (chat.voice.isListening || (llama && isDroppingLocalFiles)) ? 1.5 : 1
            )
        )
        .shadow(color: Color.black.opacity(colorScheme == .dark ? 0.28 : 0.06), radius: 14, y: 4)
        .overlay(alignment: .center) {
            if llama && isDroppingLocalFiles {
                Label("Drop PDFs, photos, audio/video, or files locally", systemImage: "paperclip")
                    .font(.caption.weight(.medium))
                    .padding(.horizontal, 12)
                    .padding(.vertical, 6)
                    .background(.regularMaterial, in: Capsule())
                    .allowsHitTesting(false)
            }
        }
        .contentShape(bubbleShape)
        .onTapGesture { chat.composerFocus += 1 }
        .arrivalPulse(llama ? .localChatComposer : .cloudChatComposer, cornerRadius: 24)
        .onDrop(of: [.fileURL], isTargeted: $isDroppingLocalFiles) { providers in
            if llama {
                return FileDropHelper.handleFileURLs(providers) { chat.attachLocalFiles($0) }
            }
            chat.cloudComposerNotice = Self.attachmentsStayHere
            return false
        }
    }

    @ViewBuilder
    private func composerActionRow(
        mode: Chat.Kind,
        llama: Bool,
        near: Bool,
        agent: Bool,
        sends: Bool,
        neverReword: Bool,
        running: Bool,
        answering: Bool,
        hasDraftOrFiles: Bool,
        modelDisplay: String,
        conversation: Conversation?
    ) -> some View {
        let showModeControls = conversation.map {
            $0.turns.isEmpty && chat.rewording?.conversation != $0.id && chat.autoStarting?.conversation != $0.id
        } ?? false
        let showTokenTor = mode == .token && !agent
        let showCoverToggle = mode == .v || (mode == .token && (agent || chat.settings.tokenTor))
        let setupReq = ModeSetupRequirement.evaluate(chat: chat, mode: mode, agent: agent, conversation: conversation)
        let localActiveCount = conversation?.isContextIsolated == true ? 0 : chat.settings.activeLocalContextSummary.count
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        let effBudget = BreakUIStore.shared.isActive
            ? BreakUIStore.shared.contextBudget
            : (conversation.flatMap { $0.turns.isEmpty ? nil : chat.localContextBudget(for: $0) })
        #else
        let effBudget = conversation.flatMap { $0.turns.isEmpty ? nil : chat.localContextBudget(for: $0) }
        #endif

        AdaptiveSplitRow(alignment: .center, spacing: 8, verticalSpacing: 6, trailingWrap: .trailing) {
            TMFlowLayout(spacing: 6) {
                composerPlusControl(
                    mode: mode,
                    llama: llama,
                    localActiveCount: localActiveCount,
                    showModeControls: showModeControls
                )

                if llama {
                    if localActiveCount > 0 {
                        Button(action: showLocalAccessSettings) {
                            HStack(spacing: 5) {
                                Image(systemName: "circle.fill")
                                    .font(.system(size: 6, weight: .bold))
                                    .foregroundStyle(.green)
                                    .accessibilityHidden(true)
                                Text("Local Access (\(localActiveCount.formatted()))")
                                    .font(.caption.weight(.medium))
                                    .lineLimit(1)
                            }
                            .foregroundStyle(.secondary)
                            .padding(.horizontal, 8)
                            .frame(minHeight: 26)
                            .contentShape(.capsule)
                        }
                        .buttonStyle(.tactile(Capsule(), pressScale: 0.96, hoverOpacity: 0.08))
                        .tip("Configure offline-only Mac info, Hermes memory, approved folders, and macOS Calendar, Reminders & Contacts.")
                    }
                    if chat.localModelCapabilities.reasoningEffort && chat.settings.localReasoningEffort != .balanced {
                        Button {
                            chat.settings.localReasoningEffort = .balanced
                        } label: {
                            Text(chat.settings.localReasoningEffort.title)
                                .font(.caption.weight(.medium))
                                .foregroundStyle(.secondary)
                                .padding(.horizontal, 8)
                                .frame(minHeight: 26)
                                .background(Color.primary.opacity(0.06), in: Capsule())
                        }
                        .buttonStyle(.plain)
                        .tip("Response effort: \(chat.settings.localReasoningEffort.detail) (click to reset to Balanced)")
                    }
                    if let conversation, let budget = effBudget {
                        localContextMeterPill(conversation: conversation, budget: budget)
                    }
                } else {
                    if showModeControls && mode.hasAgent {
                        AgentPill(isOn: Binding(
                            get: { chat.agentOn },
                            set: {
                                chat.agentOn = $0
                                showAgentToast(enabled: $0)
                            }
                        ))
                    }
                    if showTokenTor {
                        CompactPrivacyToggleButton(
                            symbol: torSymbol,
                            label: "Tor",
                            isOn: chat.settings.tokenTor,
                            isActive: chat.settings.tokenTor && chat.supervisor.phase == .running,
                            isBusy: chat.settings.tokenTor && chat.supervisor.phase.state == .preparing,
                            tip: chat.settings.tokenTor
                                ? (chat.supervisor.phase == .running ? "Tor is ON — hides your IP from \(chat.usesVenice(for: conversation) ? "Venice" : "Boundless") (slower). Click to switch to direct HTTPS." : "Tor is ON (connects through Tor on Send). Click to switch to direct HTTPS.")
                                : "Tor is OFF — faster direct HTTPS (provider sees your IP). Click to route through Tor."
                        ) {
                            let next = !chat.settings.tokenTor
                            chat.settings.tokenTor = next
                            if next, chat.supervisor.phase != .running, chat.supervisor.phase.state != .preparing, chat.rewordingDownload.state == .installed {
                                chat.supervisor.send(.start)
                            }
                        }
                    }
                    if showCoverToggle {
                        CoverTrafficToggleButton(settings: chat.settings, supervisor: chat.supervisor)
                    }
                    if near {
                        NearSwitches(settings: chat.settings, nearMode: chat.nearMode, supervisor: chat.supervisor, download: chat.rewordingDownload)
                    }
                    if neverReword {
                        Image(systemName: "exclamationmark.triangle.fill")
                            .font(.caption)
                            .foregroundStyle(.orange)
                            .tip("Prompt rewriting is off — messages send as written.")
                            .accessibilityLabel("Prompt rewriting is off — messages send as written.")
                    } else if agent, let conversation, chat.supervisor.phase == .running, chat.startsFresh(conversation) {
                        Label("Starts fresh", systemImage: "info.circle")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .tip("The agent won't remember the earlier tasks here.")
                    }
                }

                if let setupReq {
                    ModeSetupPill(
                        requirement: setupReq,
                        openFunds: { chat.showingWallet = true },
                        openNearSettings: showNearSettings,
                        openLocalModels: showLlamaSettings
                    )
                } else if agent, chat.supervisor.phase == .running, let block = chat.runBlock(in: mode) {
                    Text(block)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                    Button("Funds…") { chat.showingWallet = true }
                        .controlSize(.small)
                }
            }
        } trailing: {
            HStack(spacing: 6) {
                if !modelDisplay.isEmpty {
                    Button {
                        if llama {
                            showLlamaSettings()
                        } else if near {
                            showNearSettings()
                        } else {
                            chat.showingWallet = true
                        }
                    } label: {
                        Text(modelDisplay)
                            .font(.system(size: 12.5, weight: .medium))
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                            .truncationMode(.tail)
                            .frame(maxWidth: 168, alignment: .trailing)
                    }
                    .buttonStyle(.plain)
                    .layoutPriority(-1)
                    .tip("\(mode.name) · \(modelDisplay)")
                }

                if !llama && !agent && !Chat.isBlank(chat.draft) {
                    let mustRewrite = chat.requiresLocalRewrite(for: mode)
                    Button {
                        ensureTargetSelected()
                        chat.openDraftCloudReview()
                    } label: {
                        Image(systemName: "eye")
                            .font(.system(size: 14, weight: .medium))
                            .foregroundStyle(.secondary)
                            .frame(width: 30, height: 30)
                            .contentShape(Circle())
                    }
                    .buttonStyle(.tactile(Circle(), pressScale: 0.92))
                    .fixedSize()
                    .accessibilityLabel("Review cloud request")
                    .disabled(mustRewrite && !chat.canReword)
                    .tip(mustRewrite ? "Rewrite locally and review cloud request before sending." : "Review cloud request — inspect destination, outgoing text, replacements, included context, and spending before sending.")
                }

                if hasDraftOrFiles || running || answering || !chat.voice.isListening {
                    VoiceMicButton(voice: chat.voice, borderless: true) {
                        chat.voice.toggleDictation(currentDraft: { chat.draft }) { chat.draft = $0 }
                    }
                    .fixedSize()
                }

                if running || answering, let conversation {
                    Button("Stop", systemImage: "stop.fill") {
                        if llama {
                            chat.stopAnswer(in: conversation.id)
                        } else {
                            chat.agent.stop(conversation.id)
                        }
                    }
                    .buttonStyle(RoundButtonStyle(diameter: 32, monochrome: true))
                    .fixedSize()
                    .tip("Stop")
                    .keyboardShortcut(".", modifiers: .command)
                } else if hasDraftOrFiles {
                    let title = agent ? "Run" : llama ? "Ask" : sends ? "Send" : "Rewrite"
                    Button(title, systemImage: !agent && !llama && !sends ? "pencil.line" : "arrow.up") {
                        ensureTargetSelected()
                        chat.submit()
                    }
                    .buttonStyle(RoundButtonStyle(diameter: 32, monochrome: true))
                    .fixedSize()
                    .tip(llama ? localAskTip ?? title : title)
                    .disabled(!chat.canSubmit)
                } else {
                    Button(chat.voice.isListening ? "Stop dictation" : "Voice dictation", systemImage: chat.voice.isListening ? "stop.fill" : "waveform") {
                        chat.voice.toggleDictation(currentDraft: { chat.draft }) { chat.draft = $0 }
                    }
                    .buttonStyle(RoundButtonStyle(diameter: 32, monochrome: true))
                    .fixedSize()
                    .tip(chat.voice.isListening ? "Stop dictation (⌘⇧D)" : "Start on-device voice input (⌘⇧D)")
                }
            }
            .fixedSize()
        }
    }

    @ViewBuilder
    private func composerPlusControl(
        mode: Chat.Kind,
        llama: Bool,
        localActiveCount: Int,
        showModeControls: Bool
    ) -> some View {
        Menu {
            if llama {
                Button {
                    pickLocalFiles(for: chat)
                } label: {
                    Label("Attach Files…", systemImage: "paperclip")
                }
                Button(action: showLocalAccessSettings) {
                    Label(
                        localActiveCount > 0 ? "Local Access (\(localActiveCount.formatted()))…" : "Local Access…",
                        systemImage: "person.crop.rectangle.stack"
                    )
                }
                if chat.localModelCapabilities.reasoningEffort {
                    Menu {
                        ForEach(LocalReasoningEffort.allCases) { opt in
                            Button {
                                chat.settings.localReasoningEffort = opt
                            } label: {
                                if opt == chat.settings.localReasoningEffort {
                                    Label(opt.title, systemImage: "checkmark")
                                } else {
                                    Text(opt.title)
                                }
                            }
                        }
                    } label: {
                        Label("Response Effort (\(chat.settings.localReasoningEffort.title))", systemImage: "gauge.with.dots.needle.50percent")
                    }
                }
                Divider()
                Button(action: showLlamaSettings) {
                    Label("Manage Local Models…", systemImage: "cpu")
                }
            } else {
                if showModeControls && mode.hasAgent {
                    Button {
                        chat.agentOn.toggle()
                        showAgentToast(enabled: chat.agentOn)
                    } label: {
                        Label(
                            chat.agentOn ? "Disable Local Agent Box" : "Enable Local Agent Box",
                            systemImage: Chat.Kind.agentSymbol
                        )
                    }
                }
                Button {
                    chat.cloudComposerNotice = Self.attachmentsStayHere
                } label: {
                    Label("About Local Attachments", systemImage: "paperclip")
                }
                Divider()
                Button {
                    if mode == .near {
                        showNearSettings()
                    } else {
                        chat.showingWallet = true
                    }
                } label: {
                    Label("Cloud Provider Settings…", systemImage: "slider.horizontal.3")
                }
            }
        } label: {
            Image(systemName: "plus")
                .font(.system(size: 16, weight: .regular))
                .foregroundStyle(.secondary)
                .frame(width: 30, height: 30)
                .contentShape(Circle())
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .hover(Circle())
        .fixedSize()
        .accessibilityLabel(llama ? "Attach files and local options" : "Chat options")
        .tip(llama ? "Attach files, Local Access, or Response Effort" : "Chat options")
    }

    private func showAgentToast(enabled: Bool) {
        agentToastTask?.cancel(); agentToast = enabled
        agentToastTask = Task { try? await Task.sleep(for: .seconds(2.2)); if !Task.isCancelled { agentToast = nil } }
    }

    private var localAskTip: String? {
        if chat.waitingQuestion != nil, chat.downloadToWaitFor != nil { return "A question is already waiting for the download." }
        return chat.downloadToWaitFor == nil ? nil : "Asks once the download finishes."
    }

    private var activeAtMentionQuery: String? {
        guard let lastToken = chat.draft.split(whereSeparator: \.isWhitespace).last,
              lastToken.hasPrefix("@"), !chat.draft.hasSuffix(" "), !chat.draft.hasSuffix("\n") else { return nil }
        return String(lastToken.dropFirst()).lowercased()
    }

    private func insertSkillMention(_ name: String) {
        if let atRange = chat.draft.range(of: "@", options: .backwards) {
            chat.draft.replaceSubrange(atRange.lowerBound..., with: "@\(name) ")
        } else {
            chat.draft += (chat.draft.isEmpty || chat.draft.hasSuffix(" ") ? "" : " ") + "@\(name) "
        }
    }

    @ViewBuilder
    private func localSkillAndGroundingBar(conversation: Conversation?) -> some View {
        let catalog: [SkillCatalogEntryDTO] = {
            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            if BreakUIStore.shared.isActive { return BreakUIStore.shared.skills }
            #endif
            return chat.localSkillCatalog
        }()
        let query = activeAtMentionQuery
        let suggestions: [SkillCatalogEntryDTO] = {
            guard let query else { return [] }
            return catalog
                .filter { $0.userInvocable && (query.isEmpty || $0.name.localizedCaseInsensitiveContains(query) || $0.description.localizedCaseInsensitiveContains(query)) }
                .prefix(6)
                .map { $0 }
        }()
        let grounding: LocalGroundingResultDTO? = {
            #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
            if BreakUIStore.shared.isActive { return BreakUIStore.shared.grounding }
            #endif
            return conversation.flatMap { chat.loadedGroundingByConversation[$0.id] }
        }()
        let trailingFade = LinearGradient(stops: [.init(color: .black, location: 0), .init(color: .black, location: 0.92), .init(color: .clear, location: 1)], startPoint: .leading, endPoint: .trailing)
        if !suggestions.isEmpty {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 6) {
                    Text("Skills").font(.caption2.weight(.semibold)).foregroundStyle(.secondary).fixedSize()
                    ForEach(suggestions) { skill in
                        Button { insertSkillMention(skill.name) } label: {
                            HStack(spacing: 4) {
                                Text("@\(skill.name)").font(.caption.weight(.semibold)).lineLimit(1).truncationMode(.middle)
                                Text(skill.source).font(.caption2).foregroundStyle(.secondary).lineLimit(1).truncationMode(.tail)
                            }
                            .frame(maxWidth: 240, alignment: .leading).padding(.horizontal, 8).padding(.vertical, 3)
                            .background(Color.accentColor.opacity(0.12), in: Capsule())
                        }
                        .buttonStyle(.plain)
                        .tip(skill.description.isEmpty ? "\(skill.name) (\(skill.source))" : "@\(skill.name) (\(skill.source)) · \(skill.description) · \(skill.byteLen.formatted()) B")
                    }
                }
            }.mask(trailingFade)
        } else if let grounding, (!grounding.loadedSkills.isEmpty || !grounding.loadedAgentsFiles.isEmpty) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 6) {
                    ForEach(grounding.loadedSkills) { receipt in
                        let ok = receipt.status == "loaded"
                        HStack(spacing: 4) {
                            Image(systemName: ok ? "checkmark.seal.fill" : "exclamationmark.triangle.fill")
                                .font(.caption2).foregroundStyle(ok ? .green : .orange)
                            Text("@\(receipt.name)").font(.caption2.weight(.medium)).lineLimit(1).truncationMode(.middle)
                            if ok && !receipt.sha256Prefix.isEmpty {
                                Text(receipt.sha256Prefix.prefix(7)).font(.caption2.monospaced()).foregroundStyle(.tertiary).fixedSize()
                            }
                        }
                        .frame(maxWidth: 220, alignment: .leading).padding(.horizontal, 7).padding(.vertical, 2)
                        .background(Color.primary.opacity(0.05), in: Capsule())
                        .tip("@\(receipt.name) · \(receipt.detail)")
                    }
                    ForEach(grounding.loadedAgentsFiles) { af in
                        let clean = af.blockedSecrets.isEmpty
                        HStack(spacing: 4) {
                            Image(systemName: clean ? "doc.text.fill" : "exclamationmark.shield.fill")
                                .font(.caption2).foregroundStyle(clean ? Color.secondary : Color.orange)
                            Text(af.label.split(separator: "/").last.map(String.init) ?? "AGENTS.md").font(.caption2.weight(.medium)).lineLimit(1).truncationMode(.middle)
                        }
                        .frame(maxWidth: 220, alignment: .leading).padding(.horizontal, 7).padding(.vertical, 2)
                        .background(Color.primary.opacity(0.05), in: Capsule())
                        .tip(clean ? "\(af.label) · \(af.byteLen.formatted()) B · sha256:\(af.sha256Prefix)" : "Blocked by Privacy Shield: \(af.blockedSecrets.joined(separator: ", "))")
                    }
                }
            }.mask(trailingFade)
        }
    }

    private static func compactTokens(_ n: Int, fractionDigits: Int = 1) -> String {
        if n >= 1_000_000 { let v = Double(n) / 1_000_000.0; return "\(v.formatted(.number.precision(.fractionLength(0...fractionDigits))))M" }
        if n >= 1_000 { let v = Double(n) / 1_000.0; return "\(v.formatted(.number.precision(.fractionLength(0...fractionDigits))))k" }
        return n.formatted()
    }

    @ViewBuilder
    private func localContextMeterPill(conversation: Conversation, budget: ContextBudgetReportDTO) -> some View {
        let compacting = chat.compactingConversationID == conversation.id
        let canCompact = budget.recommendedCompactTurnCount >= 1 && !compacting
        let tone: Color = budget.utilizationPct >= 78 ? .orange : .secondary
        let meterLabel = budget.contextWindow > 0 ? "\(Self.compactTokens(budget.totalTokens)) / \(Self.compactTokens(budget.contextWindow, fractionDigits: 0))" : "\(Self.compactTokens(budget.totalTokens)) tok"
        HStack(spacing: 5) {
            Text(meterLabel).font(.caption2.monospacedDigit()).foregroundStyle(tone).lineLimit(1).fixedSize()
            if compacting {
                ProgressView().controlSize(.mini)
            } else if canCompact {
                Button("Compact") { chat.compactLocalConversation(conversation.id) }
                    .buttonStyle(.borderless).font(.caption2.weight(.medium)).lineLimit(1).fixedSize()
                    .tip("Compacts older turns into a lossless rolling checkpoint ($0 on-device) while keeping every original message visible.")
            }
        }
        .padding(.horizontal, 8).frame(minHeight: 24).fixedSize()
        .background(Color.primary.opacity(0.04), in: Capsule())
        .tip(budget.contextWindow > 0 ? "Local context usage: \(budget.utilizationPct)% (\(budget.totalTokens.formatted()) of \(budget.contextWindow.formatted()) tokens). Auto-compacts losslessly at 78%." : "Local context usage: \(budget.totalTokens.formatted()) tokens.")
    }
}
