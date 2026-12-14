import CloakChat
import SwiftUI

/// Compact 7-day `New` pill for newly launched or newly discovered dynamic cloud models.
struct CloudModelNewBadge: View {
    let badge: CloudModelFreshness.Badge
    var compact: Bool = false

    var body: some View {
        Text("New")
            .font(compact ? .system(size: 9.5, weight: .semibold) : .caption2.weight(.semibold))
            .foregroundStyle(Color.accentColor)
            .padding(.horizontal, compact ? 5 : 6)
            .padding(.vertical, compact ? 1 : 2)
            .background(Color.accentColor.opacity(0.14), in: Capsule())
            .fixedSize()
            .help(badge.tooltip)
            .accessibilityLabel("New model. \(badge.tooltip)")
    }
}

/// Calm, honest privacy posture pill shown wherever a cloud model is listed or displayed.
struct CloudModelPrivacyPill: View {
    let badge: CloudModelPrivacyBadge
    var compact: Bool = false

    private var tint: Color {
        switch badge {
        case .verifiedTEE, .servedPrivately: .green
        case .canServePrivately: .teal
        }
    }

    var body: some View {
        HStack(spacing: 3) {
            Image(systemName: badge.symbol)
                .font(compact ? .system(size: 8.5, weight: .semibold) : .caption2.weight(.semibold))
                .accessibilityHidden(true)
            Text(badge.label)
                .font(compact ? .system(size: 9.5, weight: .medium) : .caption2.weight(.medium))
                .lineLimit(1)
        }
        .foregroundStyle(tint)
        .padding(.horizontal, compact ? 5 : 6)
        .padding(.vertical, compact ? 1 : 2)
        .background(tint.opacity(badge.isCurrentlyPrivate ? 0.13 : 0.09), in: Capsule())
        .overlay {
            if !badge.isCurrentlyPrivate {
                Capsule().strokeBorder(tint.opacity(0.35), lineWidth: 0.75)
            }
        }
        .fixedSize()
        .help(badge.tooltip)
        .accessibilityLabel("\(badge.label). \(badge.tooltip)")
    }
}

/// Inline first-selection serving mode chooser presented inside the cloud model picker when
/// selecting a model that can be served privately, with tooltips explaining cost, latency, and security guarantees.
struct CloudModelServingChooserView: View {
    let modelName: String
    let providerTitle: String
    let freshnessBadge: CloudModelFreshness.Badge?
    let options: [CloudModelServingOption]
    let onBack: () -> Void
    let onSelect: (CloudModelServingOption) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Button(action: onBack) {
                    HStack(spacing: 3) {
                        Image(systemName: "chevron.left").font(.caption2.weight(.semibold))
                        Text("Models").font(.caption.weight(.medium))
                    }
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 3)
                    .contentShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
                }
                .buttonStyle(.tactile(cornerRadius: 6, pressScale: 0.96, hoverOpacity: 0.08))
                .help("Return to the \(providerTitle) model list")
                Spacer(minLength: 4)
                Text("Serving mode")
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(.secondary)
            }

            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text(modelName)
                        .font(.callout.weight(.semibold))
                        .lineLimit(2)
                        .fixedSize(horizontal: false, vertical: true)
                    if let freshnessBadge {
                        CloudModelNewBadge(badge: freshnessBadge, compact: true)
                    }
                }
                Text("This model can be served privately. Hover Cost, Latency, or Security to compare guarantees.")
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(.horizontal, 2)

            ScrollView {
                VStack(alignment: .leading, spacing: 7) {
                    ForEach(options) { option in
                        ServingOptionCard(option: option) {
                            onSelect(option)
                        }
                    }
                }
                .padding(.vertical, 1)
            }

            Text("Dismisses this prompt for this model. Tor and ZDR options apply at the provider or shared cloud-Tor level. Reopen anytime via right-click or the options button.")
                .font(.caption2)
                .foregroundStyle(.tertiary)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, 2)
        }
        .textSelection(.enabled)
        .padding(12)
    }
}

private struct ServingOptionCard: View {
    let option: CloudModelServingOption
    let action: () -> Void

    private var accentTint: Color { option.isPrivate ? .green : .secondary }

    var body: some View {
        Button(action: action) {
            VStack(alignment: .leading, spacing: 6) {
                HStack(alignment: .top, spacing: 6) {
                    Image(systemName: option.isPrivate ? "lock.shield.fill" : "globe")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(accentTint)
                        .padding(.top, 1)
                        .accessibilityHidden(true)
                    Text(option.title)
                        .font(.callout.weight(.semibold))
                        .foregroundStyle(.primary)
                        .multilineTextAlignment(.leading)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 4)
                    if let badge = option.badge {
                        let isWarning = option.requiresSetup || option.disablesSharedTor
                        Text(badge)
                            .font(.system(size: 9.5, weight: .semibold))
                            .foregroundStyle(isWarning ? Color.orange : (option.isRecommended ? Color.green : Color.secondary))
                            .padding(.horizontal, 6)
                            .padding(.vertical, 2)
                            .background(
                                (isWarning ? Color.orange : (option.isRecommended ? Color.green : Color.primary))
                                    .opacity(isWarning || option.isRecommended ? 0.14 : 0.07),
                                in: Capsule()
                            )
                            .fixedSize()
                    }
                }
                .contentShape(Rectangle())
                .help(option.overallTooltip)

                VStack(alignment: .leading, spacing: 3) {
                    metricRow(
                        symbol: "dollarsign.circle",
                        label: "Cost",
                        value: option.costSummary,
                        tooltip: "Cost: \(option.costTooltip)"
                    )
                    metricRow(
                        symbol: "gauge.with.dots.needle.50percent",
                        label: "Latency",
                        value: option.latencySummary,
                        tooltip: "Latency: \(option.latencyTooltip)"
                    )
                    metricRow(
                        symbol: option.isPrivate ? "checkmark.shield" : "shield",
                        label: "Security",
                        value: option.securitySummary,
                        tooltip: "Security guarantee: \(option.securityTooltip)"
                    )
                    if let scopeNote = option.scopeNote, option.disablesSharedTor {
                        HStack(alignment: .firstTextBaseline, spacing: 4) {
                            Image(systemName: "exclamationmark.triangle.fill")
                                .font(.system(size: 9))
                                .foregroundStyle(.orange)
                                .accessibilityHidden(true)
                            Text(scopeNote)
                                .font(.caption2)
                                .foregroundStyle(.orange)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .padding(.top, 2)
                    }
                }
                .padding(.leading, 2)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                option.isRecommended ? Color.green.opacity(0.08) : Color.primary.opacity(0.035),
                in: RoundedRectangle(cornerRadius: 9, style: .continuous)
            )
            .overlay(
                RoundedRectangle(cornerRadius: 9, style: .continuous)
                    .strokeBorder(
                        option.isRecommended ? Color.green.opacity(0.32) : Color.primary.opacity(0.08),
                        lineWidth: option.isRecommended ? 1 : 0.75
                    )
            )
        }
        .buttonStyle(.tactile(cornerRadius: 9, pressScale: 0.985, hoverOpacity: 0.06))
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(option.title)\(option.badge.map { ", \($0)" } ?? "")")
        .accessibilityHint("Cost: \(option.costTooltip) Latency: \(option.latencyTooltip) Security: \(option.securityTooltip)")
    }

    private func metricRow(symbol: String, label: String, value: String, tooltip: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 5) {
            Image(systemName: symbol)
                .font(.caption2)
                .foregroundStyle(.secondary)
                .frame(width: 12)
                .accessibilityHidden(true)
            Text("\(label):")
                .font(.caption2.weight(.medium))
                .foregroundStyle(.secondary)
                .fixedSize()
            Text(value)
                .font(.caption2)
                .foregroundStyle(.primary)
                .lineLimit(2)
                .multilineTextAlignment(.leading)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            Image(systemName: "info.circle")
                .font(.system(size: 9))
                .foregroundStyle(.tertiary)
                .accessibilityHidden(true)
        }
        .contentShape(Rectangle())
        .help(tooltip)
    }
}
