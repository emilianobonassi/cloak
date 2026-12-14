import AppKit
import CloakChat
import CloakControl
import CloakSupervisor
import SwiftUI

struct DraftAttachmentChip: View {
    let item: LocalAttachment; let modelSupportsImages: Bool; let onRemove: () -> Void
    @State private var inspecting = false
    @ScaledMetric(relativeTo: .caption) private var removeSize: CGFloat = 9

    var body: some View {
        HStack(spacing: 5) {
            Button { inspecting = true } label: {
                HStack(spacing: 5) {
                    Image(systemName: LlamaCard.attachmentSymbol(for: item.kind.rawValue)).font(.caption).foregroundStyle(.secondary).accessibilityHidden(true)
                    Text(item.name).font(.caption.weight(.medium)).lineLimit(1).truncationMode(.middle)
                    if let badge = item.detailBadge { Text("· \(badge)").font(.caption2).foregroundStyle(.secondary) }
                    if item.truncated { Text("· excerpt").font(.caption2).foregroundStyle(.secondary) }
                }
            }.buttonStyle(.tactile(Capsule(), pressScale: 0.97, outset: 2)).tip("Inspect extracted text, tables, transcript, or photo for \(item.name)")
                .popover(isPresented: $inspecting, arrowEdge: .top) { LocalAttachmentPreviewPopover(attachment: item, modelSupportsImages: modelSupportsImages) }
            Button(action: onRemove) { Label("Remove", systemImage: "xmark").labelStyle(.iconOnly).font(.system(size: removeSize, weight: .semibold)).foregroundStyle(.secondary).frame(width: 16, height: 16) }
                .buttonStyle(.tactile(Circle(), pressScale: 0.90, hoverOpacity: 0.12)).tip("Remove \(item.name)")
        }.padding(.horizontal, 9).padding(.vertical, 4).background(.quaternary.opacity(0.65), in: Capsule())
    }
}

struct AgentPill: View {
    @Binding var isOn: Bool
    @State private var showingInfo = false; @State private var hoveringPill = false; @State private var hoveringPopover = false
    @State private var hoverTask: Task<Void, Never>?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @ScaledMetric(relativeTo: .caption) private var dotSize: CGFloat = 7
    private static let docsURL = URL(string: "https://regents.sh/cloak#agent")!

    var body: some View {
        HStack(spacing: 2) {
            Button { isOn.toggle() } label: {
                HStack(spacing: 5) {
                    Image(systemName: isOn ? "circle.fill" : "circle").font(.system(size: dotSize, weight: .bold))
                        .foregroundStyle(isOn ? Color.green : Color.secondary).contentTransition(.symbolEffect(.replace))
                    Image(systemName: Chat.Kind.agentSymbol).foregroundStyle(HierarchicalShapeStyle.primary)
                    Text(Chat.Kind.agentName).font(.caption.weight(.medium)).foregroundStyle(HierarchicalShapeStyle.primary)
                }.padding(.horizontal, 10).frame(minHeight: 28).glassEffect(.regular.interactive(), in: .capsule).contentShape(.capsule)
            }
            .buttonStyle(.tactile(Capsule(), pressScale: 0.96, hoverOpacity: 0.08)).textSelection(.disabled)
            .animation(reduceMotion ? nil : Motion.quick, value: isOn)
            .onHover { hoveringPill = $0; schedulePopover() }

            Button { hoverTask?.cancel(); showingInfo.toggle() } label: {
                Image(systemName: "info.circle").font(.caption).foregroundStyle(.secondary).frame(width: 24, height: 24)
            }.buttonStyle(.tactile(Circle(), pressScale: 0.92)).accessibilityLabel("About Local Agent Box").help("About Local Agent Box")
        }
        .hoverPopover(isPresented: $showingInfo, arrowEdge: .top) {
            VStack(alignment: .leading, spacing: 0) {
                BulletNote("Local Agent Box", bullets: [
                    "Runs multi-step tasks inside an isolated Linux VM on this Mac.",
                    "Shell and coding tools never touch your macOS files directly.",
                    "Prompts are rewritten locally and routed over Tor.",
                    "Paid with Anon Inference, or Boundless/Tempo USDC.e in Private Cloud.",
                ])
                Divider()
                HStack(spacing: 12) {
                    Link(destination: Self.docsURL) { HStack(spacing: 3) { Text("Learn more"); Image(systemName: "arrow.up.right").font(.caption2) } }
                    Spacer()
                }.font(.callout).padding(.horizontal, 14).padding(.vertical, 10)
            }.frame(width: 310).onHover { hoveringPopover = $0; schedulePopover() }
        }
        .onDisappear { hoverTask?.cancel() }
        .accessibilityRepresentation { Toggle(Chat.Kind.agentName, isOn: $isOn).toggleStyle(.switch).accessibilityHint(Chat.Kind.agentAbout) }
    }

    private func schedulePopover() {
        hoverTask?.cancel()
        if hoveringPill || hoveringPopover {
            guard !showingInfo, NSApp.isActive else { return }
            hoverTask = Task { guard (try? await Task.sleep(for: .milliseconds(450))) != nil, NSApp.isActive, hoveringPill || hoveringPopover else { return }; showingInfo = true }
        } else if showingInfo {
            hoverTask = Task { guard (try? await Task.sleep(for: .milliseconds(250))) != nil, !hoveringPill, !hoveringPopover else { return }; showingInfo = false }
        }
    }
}

struct RewordingElsewhere: View {
    let cancel: () -> Void
    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "pencil.line").foregroundStyle(.secondary).accessibilityHidden(true)
            Text("Another chat is rewriting a prompt."); Spacer()
            Button("Cancel", action: cancel).tip("Cancel the other chat's prompt rewrite")
        }.padding(.horizontal, 12).padding(.vertical, 8).background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 10)).accessibilityElement(children: .contain)
    }
}

struct LlamaStop: View {
    let block: Chat.LlamaBlock; let showDetails, showLlamaSettings: () -> Void
    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: { if case .missing = block { return "arrow.down.circle" }; return "laptopcomputer" }()).foregroundStyle(.secondary).accessibilityHidden(true)
            Text(block.words); Spacer()
            switch block {
            case .missing(let dl): Button(dl.isUnderWay ? "Downloading Model…" : "Download Model…", action: dl.rewords ? showDetails : showLlamaSettings)
            case .mac(let dl) where dl.rewords: EmptyView()
            case .engineUnavailable: Button("Local Models…", action: showLlamaSettings)
            case .unknown, .mac: Button("Choose Model…", action: showLlamaSettings)
            }
        }.padding(.horizontal, 12).padding(.vertical, 8).background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 10))
    }
}
