#if DARKBLOOM
import CloakDarkbloom
import CloakSupervisor
import SwiftUI

/// Payout-ranked eligible models, download progress, and model switching.
struct DarkbloomModelsSection: View {
    let mode: DarkbloomMode
    var idleMaxRAMGB: Int = 0
    let flashDownload: Bool
    let onRequestSwitch: () -> Void
    let onRequestCancelDownload: (String) -> Void

    @State private var showAllModels = false
    @State private var visibleLimit = 20
    @ScaledMetric(relativeTo: .caption) private var pctMinWidth: CGFloat = 34
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let fitting = mode.eligibleModels
        let selectedID = mode.recommended?.id
        let topPreview: [DarkbloomSnapshot.Model] = {
            if showAllModels { return Array(fitting.prefix(visibleLimit)) }
            guard fitting.count > 3 else { return fitting }
            var shown = Array(fitting.prefix(3))
            for c in fitting where c.id == selectedID || mode.isModelServing(c) {
                if !shown.contains(where: { $0.id == c.id }) { shown.append(c) }
            }
            return shown
        }()
        let hiddenCount = max(0, fitting.count - topPreview.count)

        Section {
            if fitting.isEmpty {
                Text(noModel).foregroundStyle(.secondary)
            } else {
                ForEach(topPreview) { entry in
                    modelRow(entry, isSelected: entry.id == selectedID, isTopEarner: mode.pricing != nil && fitting.count > 1 && entry.id == mode.topEarnerID)
                }
                if showAllModels { PagedListFooter(total: fitting.count, visible: $visibleLimit, step: 20, noun: "models") }
                if hiddenCount > 0 || (showAllModels && fitting.count > 3) {
                    DisclosureHeader(showAllModels ? "Show fewer" : "Show \(hiddenCount.formatted()) more", isExpanded: $showAllModels, secondaryTitle: true).monospacedDigit()
                }
            }
            if let error = mode.modelRefreshError { Label(error, systemImage: "exclamationmark.circle").font(.callout).foregroundStyle(.secondary) }
        } header: {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, trailingWrap: .flow) {
                TMFlowLayout(spacing: 6) {
                    HStack(spacing: 4) { Text("Model"); InfoButton("About Model", note: modelNote) }
                    if idleMaxRAMGB > 0 { MetricPill("Up to \(idleMaxRAMGB) GB") }
                    if MacHardwareProfile.current.isM5OrNewer { MetricPill(MacHardwareProfile.current.brandString, tint: .accentColor, fillOpacity: 0.12) }
                }
            } trailing: {
                TMFlowLayout(spacing: 6) {
                    if mode.pricing != nil, fitting.count > 1 { Text("Ranked by payout").font(.caption).foregroundStyle(.secondary).fixedSize() }
                    Button { mode.refreshModels() } label: {
                        HStack(spacing: 4) {
                            Text(mode.refreshingModels ? "Refreshing…" : "Refresh")
                            if mode.refreshingModels { ProgressView().controlSize(.small) }
                            else { Image(systemName: "arrow.clockwise").accessibilityHidden(true) }
                        }
                    }
                    .buttonStyle(.borderless).font(.caption).fixedSize().disabled(mode.refreshingModels)
                    .accessibilityLabel(mode.refreshingModels ? "Refreshing model list" : "Refresh model list and payout rates")
                }
            }
        }
        .onChange(of: showAllModels) { _, expanded in if !expanded { visibleLimit = 20 } }
    }

    @ViewBuilder
    private func modelRow(_ entry: DarkbloomSnapshot.Model, isSelected: Bool, isTopEarner: Bool) -> some View {
        let price = mode.price(for: entry), name = entry.resolvedDisplayName
        let sizeText = entry.sizeGb.flatMap { $0.isFinite && $0 >= 0 ? "\($0.formatted(.number.precision(.fractionLength(1)))) GB" : nil }
        let subtitle = [sizeText, price?.compactRate].compactMap(\.self).joined(separator: " · ")
        let desc = entry.description?.trimmingCharacters(in: .whitespacesAndNewlines)
        LabeledContent { modelAction(entry, isSelected: isSelected) } label: {
            Button { mode.selectModel(entry.id) } label: {
                HStack(spacing: 8) {
                    Image(systemName: isSelected ? "largecircle.fill.circle" : "circle")
                        .foregroundStyle(isSelected ? AnyShapeStyle(.tint) : AnyShapeStyle(.secondary)).accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 6) {
                            Text(verbatim: name).fontWeight(isSelected ? .medium : .regular).lineLimit(1).truncationMode(.middle).frame(minWidth: 0)
                            if mode.isModelServing(entry) { StatusPill("Serving", .ready, truncatable: false) }
                            else if isTopEarner { StatusPill("Top Earner", .ready, truncatable: false) }
                        }
                        if !subtitle.isEmpty { Text(verbatim: subtitle).font(.caption).foregroundStyle(.secondary).monospacedDigit().lineLimit(1) }
                    }
                    Spacer(minLength: 0)
                }.frame(maxWidth: .infinity, alignment: .leading).contentShape(.rect)
            }.buttonStyle(.plain).accessibilityAddTraits(isSelected ? .isSelected : [])
        }
        .tip([name, price.map { "Darkbloom payout rate: \($0.compactRate) tokens (in | out, 0% platform cut)." }, desc.flatMap { $0.isEmpty ? nil : $0 }].compactMap(\.self).joined(separator: " — "))
    }

    @ViewBuilder
    private func modelAction(_ model: DarkbloomSnapshot.Model, isSelected: Bool) -> some View {
        if let op = mode.activeDownload(for: model.id) {
            let clamped = op.progress.flatMap { $0.isFinite ? min(max($0, 0), 1) : nil }
            HStack(spacing: 6) {
                Group {
                    if let clamped { ProgressView(value: clamped).accessibilityValue(clamped.formatted(.percent.precision(.fractionLength(0)))) }
                    else { ProgressView(value: nil as Double?) }
                }.frame(width: 90).accessibilityLabel("Download")
                if let clamped {
                    Text(clamped.formatted(.percent.precision(.fractionLength(0)))).font(.caption).foregroundStyle(.secondary).monospacedDigit().frame(minWidth: pctMinWidth, alignment: .trailing).fixedSize()
                }
                if op.cancellable { SymbolButton("Cancel Download", symbol: "xmark.circle") { onRequestCancelDownload(op.id) }.overhanging() }
            }
        } else if model.downloaded {
            if isSelected, mode.isOn, !mode.isModelServing(model) {
                Button("Switch", action: onRequestSwitch).buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
            } else {
                Image(systemName: "checkmark.circle.fill").foregroundStyle(.green).tip("Downloaded").accessibilityLabel("Downloaded")
            }
        } else if isSelected {
            Button { mode.downloadModel(model.id) } label: { Label("Download", systemImage: "arrow.down.circle.fill") }
                .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                .overlay(RoundedRectangle(cornerRadius: 7, style: .continuous).stroke(Color.accentColor, lineWidth: flashDownload ? 2 : 0).padding(-3).opacity(flashDownload ? 1 : 0))
                .animation(reduceMotion ? nil : Motion.quick, value: flashDownload)
        } else {
            Button("Download") { mode.downloadModel(model.id) }.controlSize(.small).fixedSize()
        }
    }

    private var noModel: String {
        if mode.snapshot?.catalogError != nil { return "Darkbloom's model list is unavailable." }
        if mode.room == nil { return "Darkbloom doesn't say what fits." }
        return idleMaxRAMGB > 0 ? "No Darkbloom model fits within your \(idleMaxRAMGB) GB idle RAM cap. Raise Max RAM below to see fitting models." : "No model fits beside Cloak."
    }

    private var modelNote: String {
        let room = mode.snapshot?.memory.pinBudgetGb.map { " (\($0.formatted(.number.precision(.fractionLength(0)))) GB Darkbloom budget)" } ?? ""
        return "Darkbloom models that fit beside Cloak, which reserves \(Memory.text(mode.cloakMemory))\(room). Ranked highest payout first using Darkbloom's live token pricing (0% platform cut)."
    }
}
#endif
