import CloakChat
import CloakControl
import SwiftUI

/// Native macOS owner-approval sheet for issuing a scoped SIWA action grant
/// across Regents, Techtree, Keyfleet, and Patchbay.
struct SiwaGrantApprovalSheet: View {
    let agent: SiwaAgentRecordDTO
    let catalog: [SiwaServiceActionInfoDTO]
    let defaultOrigin: String
    let dataDir: String
    let onApproved: (SiwaActionGrantDTO) -> Void
    let onCancel: () -> Void

    @State private var draft = SiwaGrantDraft()
    @State private var busy = false
    @State private var problem: String?

    private static let productOrder = ["regents", "techtree", "keyfleet", "patchbay"]

    private var groupedCatalog: [(product: String, title: String, actions: [SiwaServiceActionInfoDTO])] {
        Self.productOrder.compactMap { slug in
            let items = catalog.filter { $0.product == slug }
            guard let first = items.first else { return nil }
            return (slug, first.productTitle, items)
        }
    }

    private var hasConsequential: Bool { draft.hasConsequentialWrites(in: catalog) }
    private var canApprove: Bool { !busy && draft.canApprove(in: catalog) }

    var body: some View {
        ActionSheetChrome(
            title: "Approve Agent Access",
            subtitle: draft.approvalHeadline(agentName: agent.name, catalog: catalog),
            symbol: hasConsequential ? "exclamationmark.shield.fill" : "checkmark.shield.fill",
            symbolTint: hasConsequential ? .orange : .accentColor,
            width: 620,
            minWidth: 420,
            minHeight: 460,
            height: 600,
            onDismissRequest: { if !busy { onCancel() } }
        ) {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    summaryCard
                    presetsRow
                    scopeControls
                    ForEach(groupedCatalog, id: \.product) { group in
                        productSection(group.title, actions: group.actions)
                    }
                    if let problem {
                        InlineNoticeBanner(problem, tone: .attention)
                    }
                }
                .padding(18)
                .frame(maxWidth: .infinity, alignment: .leading)
                .disabled(busy)
            }
        } footer: {
            if busy { ProgressView("Approving…").controlSize(.small) }
            Spacer(minLength: 8)
            Button("Cancel") { if !busy { onCancel() } }
                .keyboardShortcut(.cancelAction)
                .disabled(busy)
            Button {
                approve()
            } label: {
                if hasConsequential {
                    Label("Approve with Touch ID", systemImage: "touchid")
                } else {
                    Text("Approve Access")
                }
            }
            .buttonStyle(.cloakProminent)
            .keyboardShortcut(.defaultAction)
            .disabled(!canApprove)
            .accessibilityIdentifier("cloak.siwa.approve.confirm")
        }
        .modalEditingGuard(busy)
    }

    private var summaryCard: some View {
        SectionGroup("What you are approving", symbol: "doc.text.magnifyingglass") {
            VStack(alignment: .leading, spacing: 6) {
                ForEach(draft.approvalSummaryLines(agentName: agent.name, catalog: catalog), id: \.self) { line in
                    Text(line)
                        .font(.callout)
                        .foregroundStyle(line.hasPrefix("Consequential") ? .orange : .primary)
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                }
                Text(hasConsequential ? SiwaHonestyCopy.consequentialBiometricNote : SiwaHonestyCopy.routineGrantNote)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .cloakSurfaceCard(cornerRadius: 10)
        }
    }

    private var presetsRow: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Quick presets").font(.caption.weight(.medium)).foregroundStyle(.secondary)
            TMFlowLayout(spacing: 8) {
                presetButton("Cross-product read briefing", codes: [
                    "regents_check_in", "techtree_list_projects", "keyfleet_read_profile", "patchbay_read_inbox",
                ])
                presetButton("Techtree reads", codes: [
                    "techtree_list_projects", "techtree_list_orders", "techtree_list_model_climb_reports",
                ])
                presetButton("Keyfleet reads", codes: [
                    "keyfleet_read_profile", "keyfleet_list_shards", "keyfleet_list_personal_fleets",
                ])
                presetButton("Patchbay reads", codes: [
                    "patchbay_read_inbox", "patchbay_list_subscriptions", "patchbay_read_updates",
                ])
            }
        }
    }

    private func presetButton(_ label: String, codes: [String]) -> some View {
        Button(label) {
            draft.selectedActionCodes = Set(codes)
            problem = nil
        }
        .controlSize(.small)
    }

    private var scopeControls: some View {
        SectionGroup("Limits & context", symbol: "slider.horizontal.3") {
            HStack(spacing: 12) {
                Picker("Call limit", selection: $draft.maxCalls) {
                    ForEach(SiwaGrantDraft.callLimitOptions, id: \.self) { count in
                        Text("\(count) \(count == 1 ? "call" : "calls")").tag(count)
                    }
                }
                .accessibilityIdentifier("cloak.siwa.approve.maxCalls")

                Picker("Expires in", selection: $draft.ttlMinutes) {
                    ForEach(SiwaGrantDraft.durationOptions, id: \.minutes) { opt in
                        Text(opt.label).tag(opt.minutes)
                    }
                }
                .accessibilityIdentifier("cloak.siwa.approve.ttl")
            }
            TextField("Optional task note (e.g., Review Techtree orders)", text: $draft.taskLabel)
                .textFieldStyle(.roundedBorder)
                .accessibilityIdentifier("cloak.siwa.approve.task")
            KeyValueRow("Target origin", value: defaultOrigin, monospaced: true)
        }
    }

    private func productSection(_ title: String, actions: [SiwaServiceActionInfoDTO]) -> some View {
        SectionGroup(title) {
            VStack(alignment: .leading, spacing: 6) {
                ForEach(actions) { item in
                    let isSelected = draft.selectedActionCodes.contains(item.code)
                    Button {
                        draft.toggle(item.code)
                        problem = nil
                    } label: {
                        HStack(alignment: .top, spacing: 10) {
                            Image(systemName: isSelected ? "checkmark.square.fill" : "square")
                                .foregroundStyle(isSelected ? Color.accentColor : .secondary)
                                .font(.callout)
                                .padding(.top, 2)
                            VStack(alignment: .leading, spacing: 2) {
                                HStack(spacing: 6) {
                                    Text(item.title).font(.callout.weight(.medium)).foregroundStyle(.primary)
                                    if item.consequential {
                                        StatusPill("Consequential write", .attention, symbol: "exclamationmark.shield")
                                    } else {
                                        StatusPill("Read", .off)
                                    }
                                }
                                Text(item.summary)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .fixedSize(horizontal: false, vertical: true)
                                Text("\(item.method) \(item.path)")
                                    .font(.system(.caption2, design: .monospaced))
                                    .foregroundStyle(.tertiary)
                            }
                            Spacer(minLength: 4)
                        }
                        .padding(10)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .contentShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                        .background(
                            isSelected ? Color.accentColor.opacity(0.08) : Color.clear,
                            in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: 8, style: .continuous)
                                .strokeBorder(isSelected ? Color.accentColor.opacity(0.35) : Color.secondary.opacity(0.18))
                        )
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("cloak.siwa.approve.action.\(item.code)")
                }
            }
        }
    }

    private func approve() {
        guard canApprove else { return }
        let selected = draft.selectedActions(from: catalog)
        let actionCodes = selected.map(\.code)
        let needsBio = hasConsequential
        let bioReason = draft.biometricReason(agentName: agent.name, catalog: catalog)
        let maxCalls = UInt32(draft.maxCalls)
        let ttlMinutes = UInt64(draft.ttlMinutes)
        let note = draft.taskLabel.trimmingCharacters(in: .whitespacesAndNewlines)

        busy = true
        problem = nil
        Task {
            defer { busy = false }
            if needsBio {
                do {
                    try await OwnerAuth.authenticateForSigning(reason: bioReason, bypassGrace: true)
                } catch {
                    problem = "Touch ID / device authentication cancelled — access grant was not created."
                    return
                }
            }
            do {
                let created = try await SiwaIdentityBridge.createGrant(
                    dataDir: dataDir,
                    agentId: agent.agentId,
                    actions: actionCodes,
                    maxCalls: maxCalls,
                    ttlMinutes: ttlMinutes,
                    taskLabel: note.isEmpty ? nil : note,
                    origin: defaultOrigin
                )
                onApproved(created)
            } catch {
                problem = error.localizedDescription
            }
        }
    }
}
