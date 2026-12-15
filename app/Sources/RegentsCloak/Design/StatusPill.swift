import SwiftUI

/// Five semantic state tones shared across the app.
enum Tone: Sendable {
    case ready, working, attention, blocked, off

    var color: Color {
        switch self {
        case .ready: .green
        case .working: .blue
        case .attention: .orange
        case .blocked: .red
        case .off: .gray
        }
    }

    var symbol: String {
        switch self {
        case .ready: "checkmark.circle.fill"
        case .working: "arrow.triangle.2.circlepath"
        case .attention: "exclamationmark.triangle.fill"
        case .blocked: "xmark.octagon.fill"
        case .off: "minus.circle"
        }
    }

    func ink(in scheme: ColorScheme) -> Color {
        switch (self, scheme) {
        case (.off, _): .secondary
        case (_, .dark): color.mix(with: .white, by: 0.25)
        default: color.mix(with: .black, by: 0.38)
        }
    }
}

/// Compact state pill with automatic differentiate-without-color symbol fallback.
struct StatusPill: View {
    private let text: String; private let tone: Tone; private let symbol: String?; private let truncatable: Bool
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityDifferentiateWithoutColor) private var withoutColor

    init(_ text: String, _ tone: Tone, symbol: String? = nil, truncatable: Bool = true) {
        self.text = text; self.tone = tone; self.symbol = symbol; self.truncatable = truncatable
    }

    var body: some View {
        HStack(spacing: 4) {
            if let shown = symbol ?? (withoutColor ? tone.symbol : nil) {
                Image(systemName: shown).imageScale(.small).accessibilityHidden(true)
            }
            Text(text).monospacedDigit().lineLimit(1).truncationMode(.tail)
        }
        .font(.caption.weight(.medium))
        .foregroundStyle(tone.ink(in: scheme))
        .padding(.horizontal, 8).padding(.vertical, 3)
        .background(tone.color.opacity(scheme == .dark ? 0.22 : 0.14), in: Capsule())
        .fixedSize(horizontal: !truncatable, vertical: true)
        .help(text)
        .accessibilityElement(children: .combine)
    }
}

/// Calm inline status indicator (Apple System Settings craft — no colored capsule background).
struct CalmStatusLabel: View {
    private let text: String; private let tone: Tone; private let symbol: String?; private let truncatable: Bool; private let sep: Bool
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityDifferentiateWithoutColor) private var withoutColor

    init(_ text: String, _ tone: Tone = .off, symbol: String? = nil, truncatable: Bool = true, sep: Bool = false) {
        self.text = text; self.tone = tone; self.symbol = symbol; self.truncatable = truncatable; self.sep = sep
    }

    private var labelColor: Color { (tone == .off || tone == .ready) ? .secondary : tone.ink(in: scheme) }

    var body: some View {
        HStack(spacing: 5) {
            if sep { Text("·").foregroundStyle(.tertiary).accessibilityHidden(true) }
            if let shown = symbol ?? (withoutColor && tone != .off ? tone.symbol : nil) {
                Image(systemName: shown).imageScale(.small).foregroundStyle(tone == .off ? Color.secondary : tone.ink(in: scheme)).accessibilityHidden(true)
            } else if tone != .off {
                Circle().fill(tone.color).frame(width: 6, height: 6).accessibilityHidden(true)
            }
            Text(verbatim: text).monospacedDigit().lineLimit(1).truncationMode(.tail)
        }
        .font(.caption.weight(tone == .off ? .regular : .medium)).foregroundStyle(labelColor)
        .fixedSize(horizontal: !truncatable, vertical: true).help(text).accessibilityElement(children: .combine)
    }
}
