import AppKit
import CloakChat
import CloakControl
import SwiftUI

struct TaskCard: View {
    let chat: Chat; let conversation: UUID; let mode: Chat.Kind; let turn: Turn; let run: Agent.Run?; let newest: Bool; let showAgents: () -> Void
    @State private var showingSteps = false

    var body: some View {
        let steps = turn.steps ?? []
        Card {
            HStack(alignment: .top, spacing: 12) {
                if let reworded = turn.reworded {
                    let diff = WordDiffCache.diff(original: turn.original, reworded: reworded)
                    Pane(title: "Original", count: diff.tooLargeForDiff ? nil : diff.removed.count, mark: .removed) { TextBox(text: .constant(turn.original), label: "Original", editable: false, marks: diff.removed, mark: .removed) }
                    Pane(title: "Rewritten", count: diff.tooLargeForDiff ? nil : diff.added.count, mark: .added) { TextBox(text: .constant(reworded), label: "Rewritten", editable: false, marks: diff.added, mark: .added) }
                } else {
                    Pane(title: "Original", count: nil, mark: .removed) { TextBox(text: .constant(turn.original), label: "Original", editable: false) }
                    if run != nil {
                        Pane(title: "Rewritten", count: nil, mark: .added) {
                            HStack(spacing: 8) { ProgressView().controlSize(.small); StatusPill("Rewriting", .working) }
                                .frame(maxWidth: .infinity, alignment: .leading).padding(.vertical, 4).accessibilityElement(children: .combine)
                        }
                    }
                }
            }
            if !steps.isEmpty {
                if run != nil {
                    Pane(title: "Steps", count: nil, mark: .added) { StepList(steps: steps.suffix(5)) }
                } else {
                    VStack(alignment: .leading, spacing: 6) {
                        DisclosureHeader(String(localized: "^[\(steps.count) step](inflect: true)"), isExpanded: $showingSteps)
                        if showingSteps { StepList(steps: steps[...]).paneBox() }
                    }
                }
            }
            if let answer = turn.answer, !Chat.isBlank(answer) {
                Pane(title: "Answer", count: nil, mark: .added) { AnswerText(text: answer) } accessory: { VoiceSpeakButton(voice: chat.voice, turnID: turn.id, text: answer) }
            }
            if run == nil, turn.answer == nil {
                if let end = chat.agent.ends[turn.id] {
                    EndRow(title: end.title, words: end.words)
                    if end == .unreachable { HStack(spacing: 12) { Text("Connected Apps says why.").font(.callout).foregroundStyle(.secondary); Button("Connected Apps…", action: showAgents) } }
                    if mode == .v, case .failed = end, chat.payer.state == .none {
                        HStack(spacing: 12) { Text("Deposit to run.").font(.callout).foregroundStyle(.secondary); Button("Funds…") { chat.showingWallet = true } }
                    }
                } else { StatusPill("Not finished", .off) }
            }
            if newest, turn.answer == nil { Lights(reworded: turn.reworded.map { !Chat.isBlank($0) } ?? false, routed: chat.supervisor.phase == .running, linkable: mode == .token) }
            if let run {
                HStack(spacing: 8) { Busy(title: "Working", started: run.started); Spacer(); Button("Stop") { chat.agent.stop(conversation) } }.accessibilityElement(children: .contain)
            } else if newest, turn.answer == nil {
                HStack(spacing: 12) {
                    Spacer()
                    let block = chat.runBlock(in: mode)
                    if let block { Text(block).font(.callout).foregroundStyle(.secondary) }
                    if chat.walletBlocks(in: mode) { Button("Funds…") { chat.showingWallet = true } }
                    SymbolButton("Run Again", symbol: "arrow.clockwise") { chat.runAgain(turn, in: conversation) }.disabled(block != nil)
                }
            }
        }
    }
}

struct ChatUserBubble: View {
    let text: String
    var label: String = "Message"
    @State private var expanded = false
    @ScaledMetric(relativeTo: .body) private var bodySize: CGFloat = 14.5

    private var isLong: Bool {
        if text.count > 1200 { return true }
        var lines = 1
        for ch in text where ch == "\n" {
            lines += 1
            if lines > 12 { return true }
        }
        return false
    }

    var body: some View {
        HStack {
            Spacer(minLength: 48)
            VStack(alignment: .leading, spacing: 6) {
                Text(text.isEmpty ? "(Empty message)" : text)
                    .font(.system(size: bodySize))
                    .foregroundStyle(text.isEmpty ? .secondary : .primary)
                    .lineSpacing(4.5)
                    .lineLimit(isLong && !expanded ? 12 : nil)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                if isLong {
                    Button(expanded ? "Show less" : "Show full message") {
                        expanded.toggle()
                    }
                    .buttonStyle(.link)
                    .font(.caption)
                    .fixedSize()
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 10)
            .background(Color.primary.opacity(0.065), in: RoundedRectangle(cornerRadius: 20, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 20, style: .continuous)
                    .strokeBorder(Color.primary.opacity(0.07), lineWidth: 0.5)
            )
            .frame(maxWidth: 560, alignment: .trailing)
            .accessibilityLabel(label)
        }
    }
}

struct ChatAnswerCopyButton: View {
    let text: String
    @State private var copied = false
    @State private var resetTask: Task<Void, Never>?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @ScaledMetric(relativeTo: .caption) private var side: CGFloat = 24

    var body: some View {
        Button {
            Clipboard.copy(text)
            copied = true
            resetTask?.cancel()
            resetTask = Task {
                try? await Task.sleep(for: .milliseconds(1500))
                guard !Task.isCancelled else { return }
                copied = false
            }
        } label: {
            Image(systemName: copied ? "checkmark" : "doc.on.doc")
                .font(.caption.weight(.medium))
                .foregroundStyle(copied ? Color.green : Color.secondary)
                .contentTransition(reduceMotion ? .identity : .symbolEffect(.replace))
                .frame(width: side, height: side)
                .contentShape(.rect)
        }
        .buttonStyle(.tactile(Circle(), pressScale: 0.92))
        .tip(copied ? "Copied answer" : "Copy answer")
        .accessibilityLabel("Copy answer")
        .onDisappear { resetTask?.cancel() }
    }
}

struct LlamaCard: View {
    let chat: Chat
    let conversation: UUID
    let turn: Turn
    let answering: Chat.Answering?
    let newest: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var hoveringAnswer = false

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            if turn.handoffAssistantOnly != true {
                VStack(alignment: .trailing, spacing: 6) {
                    if let attachments = turn.attachments, !attachments.isEmpty {
                        let hasText = chat.hasLocalAttachments(for: turn.id)
                        HStack {
                            Spacer(minLength: 48)
                            ScrollView(.horizontal, showsIndicators: false) {
                                HStack(spacing: 6) {
                                    ForEach(attachments) {
                                        SentAttachmentChip(
                                            file: $0,
                                            loaded: chat.localAttachment(id: $0.id, in: turn.id),
                                            hasText: hasText,
                                            modelSupportsImages: chat.localModelSupportsImages
                                        )
                                    }
                                }
                            }
                            .frame(maxWidth: 560, alignment: .trailing)
                        }
                    }
                    ChatUserBubble(text: turn.original, label: "Message")
                }
            }
            let effectiveAnswering: Chat.Answering? = {
                #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
                if newest, BreakUIStore.shared.isActive, let p = BreakUIStore.shared.streamingThinkPartial {
                    return Chat.Answering(turn: turn.id, started: .now, stage: .answering, didColdStart: false, partial: p, task: Task {})
                }
                #endif
                return answering
            }()
            if effectiveAnswering == nil, let answer = turn.answer {
                VStack(alignment: .leading, spacing: 8) {
                    AnswerText(text: answer)
                    HStack(spacing: 6) {
                        ChatAnswerCopyButton(text: answer)
                        VoiceSpeakButton(voice: chat.voice, turnID: turn.id, text: answer)
                        Button {
                            chat.branchLocalConversation(from: conversation, through: turn.id)
                        } label: {
                            Label("Branch", systemImage: "arrow.triangle.branch")
                                .font(.caption2.weight(.medium))
                                .foregroundStyle(.secondary)
                                .padding(.horizontal, 7)
                                .padding(.vertical, 3)
                                .background(Color.primary.opacity(0.05), in: Capsule())
                        }
                        .buttonStyle(.tactile(Capsule(), pressScale: 0.96, hoverOpacity: 0.08))
                        .tip("Create a fresh local branch up through this turn without altering the original chat — ideal for comparing a candidate pinned model.")
                        if chat.settings.effectiveSecurityProfile.allowsAnyCloud {
                            Button {
                                chat.beginCloudContinuation(from: conversation, turn: turn)
                            } label: {
                                Label("Try a cloud model…", systemImage: "cloud")
                                    .font(.caption2.weight(.medium))
                                    .foregroundStyle(.secondary)
                                    .padding(.horizontal, 7)
                                    .padding(.vertical, 3)
                                    .background(Color.primary.opacity(0.05), in: Capsule())
                            }
                            .buttonStyle(.tactile(Capsule(), pressScale: 0.96, hoverOpacity: 0.08))
                            .tip("Open a linked cloud chat (NEAR \(Near.encryptionLabel) or another allowed provider) and review the exact outgoing request before sending. Local files and memory stay on this Mac.")
                        }
                        Spacer(minLength: 0)
                    }
                    .opacity(hoveringAnswer || newest ? 1 : 0.58)
                    .animation(reduceMotion ? nil : .easeOut(duration: 0.14), value: hoveringAnswer)
                }
                .onHover { hoveringAnswer = $0 }
            } else if let answering = effectiveAnswering {
                VStack(alignment: .leading, spacing: 10) {
                    if !answering.partial.isEmpty {
                        AnswerText(text: answering.partial)
                    }
                    let inThink = (answering.partial.contains("<think>") && !answering.partial.contains("</think>"))
                        || (answering.partial.contains("<|thought|>") && !answering.partial.contains("<|/thought|>"))
                    HStack(spacing: 8) {
                        LocalBusy(answering: answering, runtimePacks: chat.supervisor.runtimePacks)
                        Spacer(minLength: 4)
                        if inThink {
                            ViewThatFits(in: .horizontal) {
                                Button {
                                    chat.cutThinkingInLocalAnswer(in: conversation)
                                } label: {
                                    Label("Skip Thinking", systemImage: "forward.end.fill")
                                        .font(.caption.weight(.medium))
                                        .lineLimit(1)
                                }
                                .controlSize(.small)
                                .fixedSize()
                                Button {
                                    chat.cutThinkingInLocalAnswer(in: conversation)
                                } label: {
                                    Label("Skip", systemImage: "forward.end.fill")
                                        .font(.caption.weight(.medium))
                                        .lineLimit(1)
                                }
                                .controlSize(.small)
                                .fixedSize()
                            }
                            .tip("Close the active thinking block and generate the final answer immediately.")
                        }
                        Button("Stop") {
                            chat.stopAnswer(in: conversation)
                        }
                        .controlSize(.small)
                        .fixedSize()
                    }
                    .accessibilityElement(children: .contain)
                }
            } else {
                let stop = chat.answerStops[turn.id]
                VStack(alignment: .leading, spacing: 10) {
                    EndRow(title: stop?.title ?? "Not answered", words: stop?.words)
                    if newest, stop != .tooLong {
                        HStack(spacing: 12) {
                            Spacer()
                            if let block = chat.llamaBlock {
                                Text(block.words)
                                    .font(.callout)
                                    .foregroundStyle(.secondary)
                            }
                            SymbolButton("Ask Again", symbol: "arrow.clockwise") {
                                chat.ask(turn.id, in: conversation)
                            }
                            .disabled(chat.llamaBlock != nil)
                        }
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    static func attachmentSymbol(for kind: String) -> String {
        switch kind {
        case LocalAttachment.Kind.image.rawValue: "photo"; case LocalAttachment.Kind.audio.rawValue: "waveform"
        case LocalAttachment.Kind.video.rawValue: "film"; case LocalAttachment.Kind.pdf.rawValue, LocalAttachment.Kind.document.rawValue: "doc.richtext"
        default: "doc.text"
        }
    }
}

private struct SentAttachmentChip: View {
    let file: AttachedFile; let loaded: LocalAttachment?; let hasText, modelSupportsImages: Bool
    @State private var inspecting = false

    var body: some View {
        Button { if loaded != nil { inspecting = true } } label: {
            HStack(spacing: 5) {
                Image(systemName: LlamaCard.attachmentSymbol(for: file.kind)).font(.caption).foregroundStyle(.secondary).accessibilityHidden(true)
                Text(file.name).font(.caption.weight(.medium)).lineLimit(1).truncationMode(.middle)
                if let detail = file.detail ?? loaded?.detailBadge { Text("· \(detail)").font(.caption2).foregroundStyle(.secondary) }
                if file.truncated { Text("· excerpt").font(.caption2).foregroundStyle(.secondary) }
                if !hasText { Text("· Reattach to use").font(.caption2.weight(.medium)).foregroundStyle(.orange) }
            }.padding(.horizontal, 9).padding(.vertical, 4).background(.quaternary.opacity(0.65), in: Capsule())
        }
        .buttonStyle(.tactile(Capsule(), pressScale: 0.96, hoverOpacity: 0.08))
        .disabled(loaded == nil)
        .popover(isPresented: $inspecting, arrowEdge: .bottom) { if let loaded { LocalAttachmentPreviewPopover(attachment: loaded, modelSupportsImages: modelSupportsImages) } }
        .help(loaded != nil ? "Click to inspect extracted text, tables, transcript, or photo for \(file.name)." : "Extracted file text is cleared when Cloak quits for privacy. Reattach this file if you want follow-up turns to reference it.")
    }
}

struct LocalAttachmentPreviewPopover: View {
    let attachment: LocalAttachment; let modelSupportsImages: Bool
    @State private var copied = false

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Image(systemName: LlamaCard.attachmentSymbol(for: attachment.kind.rawValue)).foregroundStyle(.secondary).accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 1) {
                    Text(attachment.name).font(.subheadline.weight(.semibold)).lineLimit(1).truncationMode(.middle)
                    if let badge = attachment.detailBadge { Text(badge + (attachment.truncated ? " · truncated" : "")).font(.caption).foregroundStyle(.secondary) }
                }
                Spacer(minLength: 8)
                if attachment.hasExtractedText {
                    Button {
                        Clipboard.copy(attachment.text); copied = true
                        Task { try? await Task.sleep(for: .seconds(1.5)); copied = false }
                    } label: { Label(copied ? "Copied" : "Copy", systemImage: copied ? "checkmark" : "doc.on.doc").font(.caption) }.controlSize(.small)
                }
            }
            if let data = attachment.imageData, let nsImage = NSImage(data: data) {
                Image(nsImage: nsImage).resizable().scaledToFit().frame(maxWidth: 420, maxHeight: 180).clipShape(RoundedRectangle(cornerRadius: 8)).accessibilityLabel("Photo")
            }
            if attachment.hasImagePayload && !modelSupportsImages {
                InlineNoticeBanner(attachment.hasExtractedText ? "This model reads text only, so Cloak sends the text below, not the picture. Choose a photo model in Local Models." : "No text found, and this model reads text only. Choose a photo model in Local Models to ask about photos.", tone: .attention, symbol: "eye.slash")
            }
            if attachment.hasExtractedText {
                ScrollView { Text(attachment.text).font(.caption.monospaced()).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading) }
                    .frame(maxHeight: 260).padding(8).background(Color(nsColor: .textBackgroundColor), in: RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Color(nsColor: .separatorColor), lineWidth: 0.75))
            }
        }.padding(14).frame(width: 460)
    }
}

private struct StepList: View {
    let steps: ArraySlice<Step>
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            ForEach(steps.indices, id: \.self) { i in
                let step = steps[i]
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(step.label).fontWeight(.medium)
                    if let detail = step.detail { Text(detail).font(.callout.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle) }
                }.accessibilityElement(children: .combine)
            }
        }.frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 2).padding(.vertical, 6).accessibilityElement(children: .contain).accessibilityLabel("Steps")
    }
}

private struct EndRow: View {
    let title: String; let words: String?
    var body: some View {
        InlineNoticeBanner(words ?? title, title: words != nil ? title : nil, tone: .attention, symbol: "exclamationmark.circle.fill")
            .accessibilityElement(children: .combine)
    }
}

struct Card<Content: View>: View {
    var highlighted = false; @ViewBuilder let content: Content
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    var body: some View {
        VStack(alignment: .leading, spacing: 12) { content }
            .padding(16).background(Color(nsColor: .textBackgroundColor), in: RoundedRectangle(cornerRadius: 12))
            .overlay {
                RoundedRectangle(cornerRadius: 12).strokeBorder(.separator)
                RoundedRectangle(cornerRadius: 12).strokeBorder(Color.accentColor).opacity(highlighted ? 1 : 0).animation(reduceMotion ? nil : .hover, value: highlighted)
            }
    }
}

struct Pane<Content: View, Accessory: View>: View {
    let title: String; let count: Int?; let mark: TextBox.Mark
    @ViewBuilder let content: Content; @ViewBuilder let accessory: Accessory
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                Text(title).font(.subheadline.weight(.semibold)); Spacer()
                if let count { MetricPill(mark == .removed ? "\(count.formatted()) removed" : "\(count.formatted()) added", tint: Color(nsColor: mark.tint), fillOpacity: 0.15) }
                accessory
            }
            content.paneBox()
        }.frame(maxWidth: .infinity, alignment: .leading)
    }
}

extension Pane where Accessory == EmptyView {
    init(title: String, count: Int?, mark: TextBox.Mark, @ViewBuilder content: () -> Content) {
        self.init(title: title, count: count, mark: mark, content: content, accessory: { EmptyView() })
    }
}

extension View {
    fileprivate func paneBox() -> some View {
        padding(.horizontal, 10)
            .padding(.vertical, 6)
            .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 8))
            .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(.separator.opacity(0.6)))
    }
}
