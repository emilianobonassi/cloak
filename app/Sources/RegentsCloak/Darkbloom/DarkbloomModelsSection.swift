#if DARKBLOOM
import CloakDarkbloom
import CloakSupervisor
import SwiftUI

/// Payout-ranked eligible models, Model Autopilot pool management, search/filter catalog, download progress, and model switching.
struct DarkbloomModelsSection: View {
    enum ModelFilter: String, CaseIterable, Identifiable {
        case recommended = "Recommended", allNetwork = "All Network", onThisMac = "On This Mac"
        var id: Self { self }
    }

    let mode: DarkbloomMode
    var idleMaxRAMGB: Int = 0
    var networkServingAllowed: Bool = true
    let flashDownload: Bool
    let onRequestSwitch: () -> Void
    let onRequestCancelDownload: (String) -> Void
    var onOpenHardware: (() -> Void)? = nil
    var onOpenSettings: (() -> Void)? = nil

    @State private var filter: ModelFilter = .recommended
    @State private var searchQuery = ""
    @State private var showAllModels = false
    @State private var visibleLimit = 20
    @ScaledMetric(relativeTo: .caption) private var pctMinWidth: CGFloat = 34
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var eligibleIDs: Set<String> { Set(mode.eligibleModels.map(\.id)) }

    private var filteredModels: [DarkbloomSnapshot.Model] {
        let base: [DarkbloomSnapshot.Model] = switch filter {
        case .recommended: mode.eligibleModels
        case .allNetwork:
            (mode.snapshot?.models.filter(\.network) ?? []).sorted { l, r in
                let le = eligibleIDs.contains(l.id), re = eligibleIDs.contains(r.id)
                if le != re { return le }
                let lc = mode.chipDailyEarning(for: l.id)?.medianMicroUsdPerMachineDay ?? 0
                let rc = mode.chipDailyEarning(for: r.id)?.medianMicroUsdPerMachineDay ?? 0
                if lc != rc { return lc > rc }
                return l.resolvedDisplayName.localizedCaseInsensitiveCompare(r.resolvedDisplayName) == .orderedAscending
            }
        case .onThisMac:
            (mode.snapshot?.models.filter(\.downloaded) ?? []).sorted {
                $0.resolvedDisplayName.localizedCaseInsensitiveCompare($1.resolvedDisplayName) == .orderedAscending
            }
        }
        let q = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !q.isEmpty else { return base }
        return base.filter { m in
            m.resolvedDisplayName.localizedCaseInsensitiveContains(q)
                || m.id.localizedCaseInsensitiveContains(q)
                || (m.quantization?.localizedCaseInsensitiveContains(q) == true)
                || (m.description?.localizedCaseInsensitiveContains(q) == true)
        }
    }

    var body: some View {
        let fitting = mode.eligibleModels
        let listed = filteredModels
        let selectedID = mode.recommended?.id
        let isFiltered = filter != .recommended || !searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        let topPreview: [DarkbloomSnapshot.Model] = {
            if showAllModels || isFiltered { return Array(listed.prefix(visibleLimit)) }
            guard listed.count > 4 else { return listed }
            var shown = Array(listed.prefix(4))
            for c in listed where c.id == selectedID || mode.isModelServing(c) {
                if !shown.contains(where: { $0.id == c.id }) { shown.append(c) }
            }
            return shown
        }()
        let hiddenCount = max(0, listed.count - topPreview.count)

        if mode.snapshot?.pair != nil {
            Section {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Model Autopilot").font(.callout.weight(.semibold))
                        Text("Paused while two-Mac cluster mode is active.")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }.frame(minWidth: 0, alignment: .leading)
                } trailing: {
                    CalmStatusLabel("Cluster Active", .off, truncatable: false)
                }
            }
        } else {
            autopilotSection(fitting: fitting)
        }

        Section {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, trailingWrap: .flow) {
                AdaptiveSegmentedPicker(title: "Catalog Filter", selection: $filter, fixedSegmented: false) {
                    ForEach(ModelFilter.allCases) { Text($0.rawValue).tag($0) }
                }
            } trailing: {
                TextField("Search models…", text: $searchQuery)
                    .textFieldStyle(.roundedBorder)
                    .controlSize(.small)
                    .frame(minWidth: 130, maxWidth: 220)
            }
            if listed.isEmpty {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                    Text(verbatim: emptyMessage).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                } trailing: {
                    let cleanQuery = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
                    if filter == .recommended,
                       cleanQuery.isEmpty,
                       mode.snapshot?.catalogError == nil,
                       idleMaxRAMGB > 0,
                       let onOpenHardware
                    {
                        Button("Open Hardware Limits", action: onOpenHardware)
                            .controlSize(.small)
                            .fixedSize()
                    }
                }
            } else {
                ForEach(topPreview) { entry in
                    modelRow(
                        entry,
                        isSelected: entry.id == selectedID,
                        isTopEarner: (mode.isRankedByChipEarnings || mode.pricing != nil) && fitting.count > 1 && entry.id == mode.topEarnerID,
                        fitsCap: eligibleIDs.contains(entry.id)
                    )
                }
                if showAllModels || isFiltered { PagedListFooter(total: listed.count, visible: $visibleLimit, step: 20, noun: "models") }
                if !isFiltered, hiddenCount > 0 || (showAllModels && listed.count > 4) {
                    DisclosureHeader(showAllModels ? "Show fewer" : "Show \(hiddenCount.formatted()) more", isExpanded: $showAllModels, secondaryTitle: true).monospacedDigit()
                }
            }
            if let error = mode.modelRefreshError {
                Label(error, systemImage: "exclamationmark.circle")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        } header: {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, trailingWrap: .flow) {
                TMFlowLayout(spacing: 6) {
                    HStack(spacing: 4) {
                        Text("Models")
                        InfoButton("About Model", note: modelNote)
                    }
                    if idleMaxRAMGB > 0 { MetricPill("Up to \(idleMaxRAMGB) GB") }
                    if MacHardwareProfile.current.isM5OrNewer { MetricPill(MacHardwareProfile.current.brandString, tint: .accentColor, fillOpacity: 0.12) }
                }
            } trailing: {
                TMFlowLayout(spacing: 6) {
                    if mode.isRankedByChipEarnings, fitting.count > 1 {
                        let chip = mode.hostChipName.trimmingCharacters(in: .whitespacesAndNewlines)
                        Text(verbatim: chip.isEmpty ? "Ranked by Mac earnings" : "Ranked by \(chip) earnings").font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.tail)
                    } else if mode.pricing != nil, fitting.count > 1 {
                        Text("Ranked by catalog rate").font(.caption).foregroundStyle(.secondary).fixedSize()
                    }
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
        .onChange(of: filter) { _, _ in visibleLimit = 20 }
        .onChange(of: searchQuery) { _, _ in visibleLimit = 20 }
    }

    @ViewBuilder
    private func autopilotSection(fitting: [DarkbloomSnapshot.Model]) -> some View {
        let ap = mode.snapshot?.autopilot
        let enabled = ap?.enabled == true
        let poolCount = ap?.selected.count ?? 0
        let pinCount = ap?.pinned.count ?? 0
        Section {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, trailingWrap: .flow) {
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 6) {
                        Text("Model Autopilot").font(.callout.weight(.semibold))
                        if enabled {
                            let cleanPhase = ap?.phase?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                            let label = ap?.paused == true ? "Paused" : (cleanPhase.isEmpty ? "Active" : cleanPhase.replacingOccurrences(of: "_", with: " ").capitalized)
                            CalmStatusLabel(label, ap?.paused == true ? .off : .ready, truncatable: label.count > 18)
                        } else {
                            CalmStatusLabel("Off", .off, truncatable: false)
                        }
                    }
                    if enabled {
                        Text("\(poolCount.formatted()) \(poolCount == 1 ? "model" : "models") in pool · \(pinCount.formatted()) pinned")
                            .font(.caption).foregroundStyle(.secondary).monospacedDigit()
                    } else {
                        Text("Rotates your Mac automatically across Darkbloom's highest-demand models within your memory budget.")
                            .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                }.frame(minWidth: 0, alignment: .leading)
            } trailing: {
                TMFlowLayout(spacing: 6) {
                    if enabled {
                        if ap?.paused == false || networkServingAllowed {
                            Button(ap?.paused == true ? "Resume" : "Pause") { mode.setAutopilotPaused(!(ap?.paused == true)) }
                                .controlSize(.small).fixedSize()
                        }
                        if networkServingAllowed {
                            Button("Sync Pool") { mode.refreshAutopilotModels() }.controlSize(.small).fixedSize()
                        }
                        Button("Disable", role: .destructive) { mode.disableAutopilot() }.controlSize(.small).fixedSize()
                    } else if !networkServingAllowed {
                        if let onOpenSettings { Button("Open Settings", action: onOpenSettings).controlSize(.small).fixedSize() }
                    } else if mode.snapshot?.linked != true {
                        Button("Link Account") { mode.linkAccount() }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                    } else if fitting.isEmpty {
                        if let onOpenHardware { Button("Open Hardware Limits", action: onOpenHardware).controlSize(.small).fixedSize() }
                    } else {
                        Button("Enable Autopilot") {
                            let pool = Array(fitting.prefix(4)).map(\.id)
                            let pinned = mode.recommended.flatMap { rec in rec.downloaded && pool.contains(rec.id) ? [rec.id] : nil } ?? []
                            mode.enrollAutopilot(models: pool, pinned: pinned, downloads: pool.filter { id in fitting.first(where: { $0.id == id })?.downloaded == false })
                        }.buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                    }
                }
            }
            if !enabled, !networkServingAllowed {
                Text("Autopilot requires All modes (Private Cloud) in Settings → General.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            } else if !enabled, mode.snapshot?.linked != true {
                Text(
                    "Link a free Darkbloom account first (no deposit or funding needed) "
                        + "to enroll in Model Autopilot."
                )
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            } else if !enabled, fitting.isEmpty {
                Text("Raise Idle Max RAM under Hardware to fit models into the Autopilot pool.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    @ViewBuilder
    private func modelRow(_ entry: DarkbloomSnapshot.Model, isSelected: Bool, isTopEarner: Bool, fitsCap: Bool) -> some View {
        let price = mode.price(for: entry), name = entry.resolvedDisplayName
        let chipEarn = mode.chipDailyEarning(for: entry.id)
        let chipMedian = chipEarn?.medianMicroUsdPerMachineDay
        let ap = mode.snapshot?.autopilot
        let isPinned = ap?.enabled == true && ap?.pinned.contains(entry.id) == true
        let inPool = ap?.enabled == true && ap?.selected.contains(entry.id) == true
        let sizeText = entry.sizeGb.flatMap { $0.isFinite && $0 >= 0 ? "\($0.formatted(.number.precision(.fractionLength(1)))) GB" : nil }
        let chipEarnText = chipMedian.flatMap { $0 > 0 ? "~\(DarkbloomCloudEarnings.formatMicroUSD($0))/day" : nil }
        let ctxText: String? = entry.contextLength.flatMap { length in
            if length >= 1_000_000 {
                if length % 1_000_000 == 0 {
                    return "\(length / 1_000_000)M ctx"
                }
                let millions = (Double(length) / 1_000_000)
                    .formatted(.number.precision(.fractionLength(1)))
                return "\(millions)M ctx"
            }
            return length >= 1_000 ? "\(length / 1_000)K ctx" : nil
        }
        let subtitle = [sizeText, chipEarnText, price?.compactRate, ctxText].compactMap(\.self).joined(separator: " · ")
        let desc = entry.description?.trimmingCharacters(in: .whitespacesAndNewlines)
        let serving = mode.isModelServing(entry)
        let hasBadges = serving || isTopEarner || isPinned || inPool || !fitsCap
        AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
            Button { if fitsCap { mode.selectModel(entry.id) } } label: {
                HStack(spacing: 8) {
                    Image(systemName: isSelected ? "largecircle.fill.circle" : "circle")
                        .foregroundStyle(isSelected ? AnyShapeStyle(.tint) : AnyShapeStyle(.secondary)).accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 3) {
                        Text(verbatim: name).fontWeight(isSelected ? .medium : .regular).lineLimit(1).truncationMode(.middle)
                            .frame(minWidth: 0, alignment: .leading)
                        if hasBadges {
                            TMFlowLayout(spacing: 5) {
                                if serving { CalmStatusLabel("Serving", .ready, truncatable: false) }
                                else if isTopEarner { CalmStatusLabel("Top Earner", .ready, truncatable: false) }
                                if isPinned { CalmStatusLabel("Pinned", .ready, truncatable: false) }
                                else if inPool { CalmStatusLabel("In pool", .off, truncatable: false) }
                                if !fitsCap { CalmStatusLabel("Exceeds cap", .off, truncatable: false) }
                            }
                        }
                        if !subtitle.isEmpty { Text(verbatim: subtitle).font(.caption).foregroundStyle(.secondary).monospacedDigit().lineLimit(1).truncationMode(.tail) }
                    }.frame(minWidth: 0, alignment: .leading)
                    Spacer(minLength: 0)
                }.frame(maxWidth: .infinity, alignment: .leading).contentShape(.rect)
            }.buttonStyle(.plain).accessibilityAddTraits(isSelected ? .isSelected : [])
        } trailing: {
            modelAction(entry, isSelected: isSelected, fitsCap: fitsCap, isPinned: isPinned, inPool: inPool)
        }
        .tip([
            name,
            chipEarn.flatMap { c in
                c.medianMicroUsdPerMachineDay.flatMap { med in
                    med > 0 ? "24h median on \(mode.hostChipName): \(DarkbloomCloudEarnings.formatMicroUSD(med))/day across \(c.machines) \(c.machines == 1 ? "Mac" : "Macs")." : nil
                }
            },
            price.map { "Darkbloom catalog rate: \($0.compactRate) tokens (in | out, 0% platform cut)." },
            desc.flatMap { $0.isEmpty ? nil : $0 },
        ].compactMap(\.self).joined(separator: " — "))
    }

    @ViewBuilder
    private func modelAction(_ model: DarkbloomSnapshot.Model, isSelected: Bool, fitsCap: Bool, isPinned: Bool, inPool: Bool) -> some View {
        HStack(spacing: 6) {
            if mode.snapshot?.autopilot?.enabled == true,
               isPinned || model.downloaded || (networkServingAllowed && inPool) {
                SymbolButton(isPinned ? "Unpin from Autopilot" : "Pin in Autopilot", symbol: isPinned ? "pin.fill" : "pin") {
                    mode.toggleAutopilotPin(model.id)
                }.overhanging()
            }
            if let op = mode.activeDownload(for: model.id) {
                let clamped = op.progress.flatMap { $0.isFinite ? min(max($0, 0), 1) : nil }
                HStack(spacing: 6) {
                    Group {
                        if let clamped { ProgressView(value: clamped).accessibilityValue(clamped.formatted(.percent.precision(.fractionLength(0)))) }
                        else { ProgressView(value: nil as Double?) }
                    }.frame(minWidth: 56, idealWidth: 84, maxWidth: 96).accessibilityLabel("Download")
                    if let clamped {
                        Text(clamped.formatted(.percent.precision(.fractionLength(0)))).font(.caption).foregroundStyle(.secondary).monospacedDigit().frame(minWidth: pctMinWidth, alignment: .trailing).fixedSize()
                    }
                    if op.cancellable { SymbolButton("Cancel Download", symbol: "xmark.circle") { onRequestCancelDownload(op.id) }.overhanging() }
                }
            } else if model.downloaded {
                if isSelected, fitsCap, mode.isOn, !mode.isModelServing(model) {
                    Button("Switch", action: onRequestSwitch).buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                } else {
                    Image(systemName: "checkmark.circle.fill").foregroundStyle(.green).tip("Downloaded").accessibilityLabel("Downloaded")
                }
            } else if !fitsCap {
                Text("Too large").font(.caption).foregroundStyle(.secondary).fixedSize()
            } else if !networkServingAllowed {
                Text("Offline").font(.caption).foregroundStyle(.secondary).fixedSize()
            } else if isSelected {
                Button { mode.downloadModel(model.id) } label: { Label("Download", systemImage: "arrow.down.circle.fill") }
                    .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                    .overlay(RoundedRectangle(cornerRadius: 7, style: .continuous).stroke(Color.accentColor, lineWidth: flashDownload ? 2 : 0).padding(-3).opacity(flashDownload ? 1 : 0))
                    .animation(reduceMotion ? nil : Motion.quick, value: flashDownload)
            } else {
                Button("Download") { mode.downloadModel(model.id) }.controlSize(.small).fixedSize()
            }
        }
    }

    private var emptyMessage: String {
        let q = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        if !q.isEmpty {
            let shown = q.count > 48 ? "\(q.prefix(48))…" : q
            return "No models match “\(shown)”."
        }
        switch filter {
        case .onThisMac: return "No Darkbloom models are downloaded on this Mac yet."
        case .allNetwork: return mode.snapshot?.catalogError != nil ? "Darkbloom's model list is unavailable." : "No network models reported."
        case .recommended: return noModel
        }
    }

    private var noModel: String {
        if mode.snapshot?.catalogError != nil { return "Darkbloom's model list is unavailable." }
        if mode.room == nil { return "Darkbloom doesn't say what fits." }
        return idleMaxRAMGB > 0 ? "No Darkbloom model fits within your \(idleMaxRAMGB) GB idle RAM cap. Raise Max RAM under Hardware to see fitting models." : "No model fits beside Cloak."
    }

    private var modelNote: String {
        let room = mode.snapshot?.memory.pinBudgetGb.map { " (\($0.formatted(.number.precision(.fractionLength(0)))) GB Darkbloom budget)" } ?? ""
        return "Darkbloom models that fit beside Cloak, which reserves \(Memory.text(mode.cloakMemory))\(room). Ranked by 24h median earnings on \(mode.hostChipName) when available, then live token payout rates (0% platform cut)."
    }
}
#endif
