import CloakChat
import CloakControl
import SwiftUI

/// Upgrade #5: Cursor-style Inline Agent Diff Gutter inside marimo Notebooks.
struct NotebookCellDiffCard: View {
    let proposal: ProposedCellEditDTO
    let existingCode: String
    let networkLabel: String
    let fileGrantsCount: Int
    let isBusy: Bool
    let onCommit: () -> Void
    let onDismiss: () -> Void

    private var diffLines: [UnifiedDiffLine] {
        UnifiedLineDiff.compute(old: existingCode, new: proposal.proposedCode)
    }

    var body: some View {
        let author = ScienceUI.singleLine(proposal.proposedBy, "Agent")
        let cellLabel = ScienceUI.singleLine(proposal.cellId, "cell")
        let rationale = ScienceUI.nonEmpty(proposal.rationale, "Suggested cell update awaiting your approval.")
        let meta = ScienceUI.joinedNonEmpty([
            "Suggested by \(author)",
            cellLabel,
            networkLabel,
            ScienceUI.plural(fileGrantsCount, "file grant", "file grants"),
            "No wallet access",
        ])
        VStack(alignment: .leading, spacing: 8) {
            AdaptiveSplitRow(alignment: .top, spacing: 10, verticalSpacing: 6) {
                VStack(alignment: .leading, spacing: 3) {
                    Text(verbatim: meta)
                        .font(.caption.weight(.medium))
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                        .truncationMode(.middle)
                        .help(meta)
                    ScienceUI.wrappedNote(rationale, color: .primary, lineLimit: 3).help(rationale)
                }
                .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
            } trailing: {
                HStack(spacing: 6) {
                    Button("Dismiss", action: onDismiss)
                        .buttonStyle(.cloakPush).controlSize(.small).fixedSize().disabled(isBusy)
                    Button("Approve & Apply", action: onCommit)
                        .buttonStyle(.cloakProminent).controlSize(.small).fixedSize().disabled(isBusy)
                }
            }

            ScrollView([.horizontal, .vertical]) {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(diffLines) { line in
                        HStack(spacing: 6) {
                            Text(verbatim: line.kind == .added ? "+" : (line.kind == .removed ? "−" : (line.kind == .truncated ? "…" : " ")))
                                .font(.system(.caption2, design: .monospaced).weight(.semibold))
                                .foregroundStyle(line.kind == .added ? .green : (line.kind == .removed ? .red : .secondary))
                                .frame(width: 12, alignment: .center)
                            Text(verbatim: line.text)
                                .font(line.kind == .truncated ? .caption2.italic() : .system(.caption2, design: .monospaced))
                                .foregroundStyle(line.kind == .truncated ? .secondary : .primary)
                                .fixedSize(horizontal: true, vertical: false)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 8).padding(.vertical, 2)
                        .background(
                            line.kind == .added ? Color.green.opacity(0.11)
                                : (line.kind == .removed ? Color.red.opacity(0.10) : Color.clear)
                        )
                    }
                }
            }
            .frame(maxHeight: 160)
            .environment(\.layoutDirection, .leftToRight)
            .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).strokeBorder(Color.primary.opacity(0.1), lineWidth: 0.75))
        }
        .padding(12)
        .background(Color.primary.opacity(0.035), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.accentColor.opacity(0.32), lineWidth: 0.75))
        .accessibilityIdentifier("cloak.notebooks.agentDiffCard")
    }
}
