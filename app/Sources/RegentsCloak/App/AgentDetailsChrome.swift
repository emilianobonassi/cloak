import AppKit
import SwiftUI

/// Standard Cloak UI Element Tiers for human + coding-agent vocabulary (`docs/design-guide.md`).
enum CloakElementTier: String, Sendable {
    case surface = "Surface"
    case group = "Group"
    case row = "Row"
    case action = "Action"
    case notice = "Notice"
}

struct CloakAgentField: Identifiable, Sendable {
    var id: String { "\(label):\(value)" }
    let label: String
    let value: String
    let monospaced: Bool

    init(_ label: String, _ value: String, monospaced: Bool = false) {
        self.label = label
        self.value = value
        self.monospaced = monospaced
    }
}

/// Technical, protocol, safety, and MCP metadata attached to any Cloak UI element.
/// Hidden by default so humans see calm macOS Settings chrome; revealed via Settings -> Advanced -> Show Agent Tooltips.
struct CloakAgentDetailSpec: Identifiable, Sendable {
    var id: String { elementID }
    let elementID: String
    let tier: CloakElementTier
    let title: String
    let summary: String
    let fields: [CloakAgentField]
    let mcpTools: [String]

    init(
        elementID: String,
        tier: CloakElementTier,
        title: String,
        summary: String,
        fields: [CloakAgentField] = [],
        mcpTools: [String] = []
    ) {
        self.elementID = elementID
        self.tier = tier
        self.title = title
        self.summary = summary
        self.fields = fields
        self.mcpTools = mcpTools
    }

    var copyableText: String {
        var lines: [String] = [
            "Element: \(elementID) (\(tier.rawValue))",
            "Title: \(title)",
            "Summary: \(summary)",
        ]
        for field in fields {
            lines.append("\(field.label): \(field.value)")
        }
        if !mcpTools.isEmpty {
            lines.append("MCP Tools: \(mcpTools.joined(separator: ", "))")
        }
        return lines.joined(separator: "\n")
    }
}

private struct CloakAgentDetailsModifier: ViewModifier {
    let spec: CloakAgentDetailSpec
    @Bindable var settings: AppSettings
    @State private var isHovered = false
    @State private var showSheet = false

    func body(content: Content) -> some View {
        content
            .onHover { hovering in
                if settings.showAgentTooltips {
                    isHovered = hovering
                } else if isHovered {
                    isHovered = false
                }
            }
            .overlay(alignment: .bottomLeading) {
                if settings.showAgentTooltips && isHovered {
                    Button {
                        showSheet = true
                    } label: {
                        HStack(spacing: 4) {
                            Image(systemName: "cpu")
                                .font(.system(size: 10, weight: .semibold))
                            Text(verbatim: spec.elementID)
                                .font(.system(size: 10, weight: .medium, design: .monospaced))
                        }
                        .foregroundStyle(.primary)
                        .padding(.horizontal, 7)
                        .padding(.vertical, 3.5)
                        .background(.ultraThinMaterial, in: Capsule())
                        .overlay(Capsule().strokeBorder(Color.primary.opacity(0.18), lineWidth: 0.75))
                        .shadow(color: .black.opacity(0.22), radius: 3, y: 1)
                    }
                    .buttonStyle(.plain)
                    .padding(6)
                    .help("Agent Details — \(spec.elementID) (\(spec.tier.rawValue))")
                    .accessibilityLabel("Agent Details for \(spec.title)")
                    .transition(.opacity)
                }
            }
            .sheet(isPresented: $showSheet) {
                CloakAgentDetailsSheet(spec: spec)
                    .applyBreakUILayoutDirection()
            }
    }
}

/// Apple macOS System Settings-style sheet presenting copyable technical & MCP metadata for an element.
struct CloakAgentDetailsSheet: View {
    let spec: CloakAgentDetailSpec
    @Environment(\.dismiss) private var dismiss
    @Environment(\.layoutDirection) private var layoutDirection
    @State private var copied = false

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            VStack(alignment: .leading, spacing: 3) {
                Text(verbatim: spec.title)
                    .font(.title3.weight(.semibold))
                Text(verbatim: "\(spec.elementID) · \(spec.tier.rawValue)")
                    .font(.caption.monospaced())
                    .foregroundStyle(.secondary)
                    .environment(\.layoutDirection, .leftToRight)
            }

            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    AppleSettingsGroup {
                        VStack(alignment: .leading, spacing: 8) {
                            Text(verbatim: spec.summary)
                                .font(.callout)
                                .foregroundStyle(.primary)
                                .fixedSize(horizontal: false, vertical: true)
                            if !spec.fields.isEmpty {
                                Divider()
                                ForEach(Array(spec.fields.enumerated()), id: \.element.id) { idx, field in
                                    if idx > 0 { Divider() }
                                    AdaptiveSplitRow(alignment: .top, spacing: 12, verticalSpacing: 4) {
                                        Text(verbatim: field.label)
                                            .font(.callout)
                                            .foregroundStyle(.primary)
                                    } trailing: {
                                        Text(verbatim: field.value)
                                            .font(field.monospaced ? .caption.monospaced() : .callout)
                                            .foregroundStyle(.secondary)
                                            .multilineTextAlignment(.trailing)
                                            .fixedSize(horizontal: false, vertical: true)
                                            .environment(\.layoutDirection, field.monospaced ? .leftToRight : layoutDirection)
                                    }
                                }
                            }
                        }
                        .padding(.horizontal, 14)
                        .padding(.vertical, 11)
                    }

                    if !spec.mcpTools.isEmpty {
                        VStack(alignment: .leading, spacing: 6) {
                            Text("Agent MCP Tools")
                                .font(.subheadline.weight(.semibold))
                            AppleSettingsGroup {
                                Text(verbatim: spec.mcpTools.joined(separator: "\n"))
                                    .font(.caption.monospaced())
                                    .foregroundStyle(.secondary)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .environment(\.layoutDirection, .leftToRight)
                                    .padding(.horizontal, 14)
                                    .padding(.vertical, 10)
                            }
                        }
                    }
                }
            }
            .frame(maxHeight: 420)

            HStack {
                Button {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(spec.copyableText, forType: .string)
                    copied = true
                } label: {
                    Label(copied ? "Copied" : "Copy for Agent", systemImage: copied ? "checkmark" : "doc.on.doc")
                }
                .buttonStyle(.cloakPush)
                Spacer()
                Button("Done") { dismiss() }
                    .buttonStyle(.cloakProminent)
                    .keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(minWidth: 420, idealWidth: 480, maxWidth: 560, maxHeight: 620)
        .textSelection(.enabled)
    }
}

/// Apple macOS System Settings grouped container surface (`docs/design-guide.md`).
struct AppleSettingsGroup<Content: View>: View {
    let content: Content
    init(@ViewBuilder content: () -> Content) { self.content = content() }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            content
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(0.035), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75))
    }
}

/// Apple macOS System Settings key-value row with optional muted subtitle and adaptive trailing content.
/// Top-aligns and wraps trailing content underneath on narrow panes or 200% zoom so actions never clip.
struct AppleSettingsRow<Trailing: View>: View {
    let title: String
    let subtitle: String?
    let monospacedSubtitle: Bool
    let trailing: Trailing
    @Environment(\.layoutDirection) private var layoutDirection

    init(
        _ title: String,
        subtitle: String? = nil,
        monospacedSubtitle: Bool = false,
        @ViewBuilder trailing: () -> Trailing
    ) {
        self.title = title
        self.subtitle = subtitle
        self.monospacedSubtitle = monospacedSubtitle
        self.trailing = trailing()
    }

    var body: some View {
        let cleanTitle = title.components(separatedBy: .whitespacesAndNewlines).filter { !$0.isEmpty }.joined(separator: " ")
        let displayTitle = cleanTitle.isEmpty ? title : cleanTitle
        AdaptiveSplitRow(alignment: .top, spacing: 12, verticalSpacing: 6) {
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: displayTitle)
                    .font(.callout)
                    .foregroundStyle(.primary)
                    .lineLimit(2)
                    .truncationMode(.middle)
                    .fixedSize(horizontal: false, vertical: true)
                    .help(displayTitle)
                if let subtitle, !subtitle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    Text(verbatim: subtitle)
                        .font(monospacedSubtitle ? .caption.monospaced() : .caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(monospacedSubtitle ? 1 : 3)
                        .truncationMode(monospacedSubtitle ? .middle : .tail)
                        .fixedSize(horizontal: false, vertical: true)
                        .environment(\.layoutDirection, monospacedSubtitle ? .leftToRight : layoutDirection)
                        .help(subtitle)
                }
            }
            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
        } trailing: {
            trailing.fixedSize(horizontal: false, vertical: true)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
    }
}

/// Apple macOS System Settings pure blue inline text link (`Learn more…`, `Open on Bio ↗`).
struct AppleBlueLink: View {
    let title: String
    var external: Bool = false
    let action: () -> Void
    @State private var pushedCursor = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 3) {
                Text(verbatim: title)
                if external {
                    Image(systemName: "arrow.up.right").font(.caption2.weight(.semibold))
                }
            }
            .font(.callout)
            .foregroundStyle(Color.accentColor)
        }
        .buttonStyle(.plain)
        .onHover { hovering in
            if hovering {
                if !pushedCursor {
                    NSCursor.pointingHand.push()
                    pushedCursor = true
                }
            } else if pushedCursor {
                NSCursor.pop()
                pushedCursor = false
            }
        }
        .onDisappear {
            if pushedCursor {
                NSCursor.pop()
                pushedCursor = false
            }
        }
    }
}

/// Apple macOS System Settings full-width external web row (`Get Support on Web  ↗`).
struct AppleExternalLinkRow: View {
    let title: String
    let subtitle: String?
    let url: URL
    let onExternalURL: (URL) -> Void
    @State private var isHovered = false

    init(_ title: String, subtitle: String? = nil, url: URL, onExternalURL: @escaping (URL) -> Void) {
        self.title = title
        self.subtitle = subtitle
        self.url = url
        self.onExternalURL = onExternalURL
    }

    var body: some View {
        Button {
            onExternalURL(url)
        } label: {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: title).font(.callout).foregroundStyle(.primary)
                    if let subtitle, !subtitle.isEmpty {
                        Text(verbatim: subtitle).font(.caption).foregroundStyle(.secondary)
                    }
                }
                Spacer(minLength: 8)
                Image(systemName: "arrow.up.right")
                    .font(.callout.weight(.medium))
                    .foregroundStyle(.secondary)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 11)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color.primary.opacity(isHovered ? 0.055 : 0.035), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { isHovered = $0 }
        .help("Open \(url.host ?? url.absoluteString) in your default browser")
    }
}

extension View {
    func cloakAgentDetails(_ spec: CloakAgentDetailSpec, settings: AppSettings) -> some View {
        modifier(CloakAgentDetailsModifier(spec: spec, settings: settings))
    }
}
