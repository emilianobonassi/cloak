import SwiftUI

/// Icon-only toolbar-style button with circular hover and tooltip.
struct SymbolButton: View {
    let title, symbol: String; let action: () -> Void
    @ScaledMetric(relativeTo: .body) private var side: CGFloat = 28

    init(_ title: String, symbol: String, action: @escaping () -> Void) {
        self.title = title; self.symbol = symbol; self.action = action
    }

    var body: some View {
        Button(action: action) {
            Label(title, systemImage: symbol).labelStyle(.iconOnly).frame(width: side, height: side).contentShape(.rect)
        }.buttonStyle(.tactile(Circle(), pressScale: 0.93)).tip(title)
    }
}

extension View {
    /// Lets a 28pt control sit inline beside form text without inflating row height.
    func overhanging() -> some View { padding(.vertical, -6) }
}

/// Circular send/stop button style scaling with Dynamic Type.
struct RoundButtonStyle: ButtonStyle {
    var diameter: CGFloat = 26
    var monochrome = false
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @ScaledMetric(relativeTo: .body) private var scale: CGFloat = 1

    func makeBody(configuration: Configuration) -> some View {
        let side = diameter * scale
        let pressed = configuration.isPressed && isEnabled
        let fill: AnyShapeStyle = if isEnabled {
            monochrome ? AnyShapeStyle(Color.primary) : AnyShapeStyle(.tint)
        } else {
            AnyShapeStyle(Color.primary.opacity(0.14))
        }
        let ink: AnyShapeStyle = if isEnabled {
            monochrome ? AnyShapeStyle(Color(nsColor: .windowBackgroundColor)) : AnyShapeStyle(.white)
        } else {
            AnyShapeStyle(.tertiary)
        }
        configuration.label.labelStyle(.iconOnly)
            .font(.system(size: side * 0.48, weight: .semibold))
            .foregroundStyle(ink)
            .frame(width: side, height: side)
            .background(fill, in: Circle())
            .scaleEffect(pressed && !reduceMotion ? 0.92 : 1.0)
            .opacity(pressed ? 0.82 : 1)
            .animation(reduceMotion ? .easeOut(duration: 0.08) : Motion.quick, value: pressed)
            .hover(Circle(), outset: 3)
            .frame(width: max(side, 28), height: max(side, 28))
            .contentShape(.rect)
    }
}
