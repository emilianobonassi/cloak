import CloakControl
import SwiftUI

struct UnifiedDiffLine: Identifiable, Sendable {
    enum Kind: Sendable { case context, added, removed }
    let id: Int
    let kind: Kind
    let text: String
}

enum NotebookLineDiff {
    static func compute(old: String, new: String, maxLines: Int = 60) -> [UnifiedDiffLine] {
        let oldLines = old.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
        let newLines = new.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
        var prefix = 0
        while prefix < oldLines.count && prefix < newLines.count && oldLines[prefix] == newLines[prefix] {
            prefix += 1
        }
        var suffix = 0
        while suffix < (oldLines.count - prefix) && suffix < (newLines.count - prefix)
                && oldLines[oldLines.count - 1 - suffix] == newLines[newLines.count - 1 - suffix] {
            suffix += 1
        }
        var out: [UnifiedDiffLine] = []
        var nextID = 0
        let ctxStart = max(0, prefix - 2)
        for i in ctxStart..<prefix {
            out.append(UnifiedDiffLine(id: nextID, kind: .context, text: oldLines[i]))
            nextID += 1
        }
        for i in prefix..<(oldLines.count - suffix) {
            out.append(UnifiedDiffLine(id: nextID, kind: .removed, text: oldLines[i]))
            nextID += 1
        }
        for i in prefix..<(newLines.count - suffix) {
            out.append(UnifiedDiffLine(id: nextID, kind: .added, text: newLines[i]))
            nextID += 1
        }
        let tailEnd = min(newLines.count, newLines.count - suffix + 2)
        for i in (newLines.count - suffix)..<tailEnd {
            out.append(UnifiedDiffLine(id: nextID, kind: .context, text: newLines[i]))
            nextID += 1
        }
        return Array(out.prefix(maxLines))
    }
}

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
        NotebookLineDiff.compute(old: existingCode, new: proposal.proposedCode)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .top, spacing: 8) {
                VStack(alignment: .leading, spacing: 3) {
                    TMFlowLayout(spacing: 6) {
                        StatusPill("Agent Diff · \(ScienceUI.nonEmpty(proposal.proposedBy, "Agent"))", .working, symbol: "sparkles")
                        StatusPill(proposal.cellId, .off)
                        StatusPill("\(networkLabel) · \(ScienceUI.plural(fileGrantsCount, "grant", "grants")) · No Wallet", .ready, symbol: "lock.shield")
                    }
                    ScienceUI.wrappedNote(ScienceUI.nonEmpty(proposal.rationale, "Proposed cell update awaiting human review."), color: .primary)
                }
                Spacer(minLength: 8)
                HStack(spacing: 6) {
                    Button("Dismiss", action: onDismiss)
                        .buttonStyle(.cloakPush).controlSize(.small).disabled(isBusy)
                    Button("Approve & Commit", action: onCommit)
                        .buttonStyle(.cloakProminent).controlSize(.small).disabled(isBusy)
                }.fixedSize()
            }

            VStack(alignment: .leading, spacing: 0) {
                ForEach(diffLines) { line in
                    HStack(spacing: 6) {
                        Text(verbatim: line.kind == .added ? "+" : (line.kind == .removed ? "−" : " "))
                            .font(.system(.caption2, design: .monospaced).weight(.semibold))
                            .foregroundStyle(line.kind == .added ? .green : (line.kind == .removed ? .red : .secondary))
                            .frame(width: 12, alignment: .center)
                        Text(verbatim: line.text)
                            .font(.system(.caption2, design: .monospaced))
                            .foregroundStyle(.primary)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .padding(.horizontal, 8).padding(.vertical, 2)
                    .background(
                        line.kind == .added ? Color.green.opacity(0.11)
                            : (line.kind == .removed ? Color.red.opacity(0.10) : Color.clear)
                    )
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: 6, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 6, style: .continuous).strokeBorder(Color.primary.opacity(0.1), lineWidth: 0.75))
        }
        .padding(10)
        .background(Color.accentColor.opacity(0.05), in: RoundedRectangle(cornerRadius: 9, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 9, style: .continuous).strokeBorder(Color.accentColor.opacity(0.28), lineWidth: 0.75))
        .accessibilityIdentifier("cloak.notebooks.agentDiffCard")
    }
}
