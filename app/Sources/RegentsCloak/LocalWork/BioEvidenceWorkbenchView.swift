import CloakControl
import SwiftUI

struct EvidenceGraphNode: Identifiable, Equatable {
    let id: String
    let label: String
    let subtitle: String
    let evidenceState: String
    let citations: [String]
    let browserURL: URL?
    let isHub: Bool
}

/// Upgrade #3: Split-Pane Literature Workbench + Interactive Citation & Evidence Graph.
struct BioEvidenceWorkbenchView: View {
    @Bindable var store: BioStore
    let activeSnap: ScienceWorkspaceSnapshotDTO?
    let openNotebook: @MainActor (String) -> Void
    let onExternalURL: (URL) -> Void

    @State private var showUnverifiedSynthesis = true
    @State private var evidenceFilter = "all"
    @State private var selectedNodeID: String?

    private var graphNodes: [EvidenceGraphNode] {
        var nodes: [EvidenceGraphNode] = []
        let cached = activeSnap?.cachedResearch ?? []
        let openlabs = activeSnap?.openlabs ?? []
        for item in cached.prefix(6) {
            nodes.append(EvidenceGraphNode(
                id: "res:\(item.researchId)",
                label: ScienceUI.nonEmpty(item.question, item.researchId),
                subtitle: "Provenance: \(item.authorIdentity) · Peer Review: \(item.peerReviewStatus)",
                evidenceState: item.peerReviewStatus.lowercased().contains("verified") ? "liveVerified" : "documented",
                citations: item.citations,
                browserURL: nil,
                isHub: true
            ))
        }
        for proj in openlabs.prefix(10) {
            nodes.append(EvidenceGraphNode(
                id: "ol:\(proj.projectId)",
                label: ScienceUI.nonEmpty(proj.title, proj.projectId),
                subtitle: proj.hypothesisSummary,
                evidenceState: proj.evidenceState,
                citations: ["OpenLabs: \(proj.projectId) (\(proj.browserUrl))"],
                browserURL: URL(string: proj.browserUrl).flatMap { $0.scheme == "https" ? $0 : nil },
                isHub: false
            ))
        }
        if evidenceFilter == "all" { return nodes }
        return nodes.filter { $0.evidenceState == evidenceFilter }
    }

    private var selectedNode: EvidenceGraphNode? {
        graphNodes.first(where: { $0.id == selectedNodeID }) ?? graphNodes.first
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            queryWorkbenchBar
            if let prev = store.researchPreview {
                disclosurePreviewCard(prev)
            }
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .top, spacing: 14) {
                    evidenceCardsPane.frame(minWidth: 320, maxWidth: .infinity)
                    citationGraphPane.frame(width: 340)
                }
                VStack(alignment: .leading, spacing: 12) {
                    evidenceCardsPane
                    citationGraphPane
                }
            }
        }
    }

    private var queryWorkbenchBar: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Text("Literature & Evidence Workbench").font(.headline).accessibilityAddTraits(.isHeader)
                Spacer()
                Toggle("Show unverified synthesis", isOn: $showUnverifiedSynthesis)
                    .toggleStyle(.switch).controlSize(.mini)
            }
            TMFlowLayout(spacing: 8) {
                Picker("Query Kind", selection: $store.researchQueryKind) {
                    Text("Papers").tag("papers")
                    Text("Patents").tag("patents")
                    Text("Clinical Trials").tag("clinicalTrials")
                    Text("Public Database").tag("publicDatabase")
                    Text("Evidence Synthesis").tag("evidenceSynthesis")
                }.labelsHidden().controlSize(.small).fixedSize()
                TextField("Ask a literature, patent, or clinical-trial evidence question…", text: $store.researchQuestion)
                    .textFieldStyle(.roundedBorder).frame(minWidth: 220, maxWidth: .infinity)
                    .onSubmit { Task { await store.previewLiteratureResearch() } }
                Button("Disclosure Preview") { Task { await store.previewLiteratureResearch() } }
                    .buttonStyle(.cloakProminent).controlSize(.small)
                    .disabled(store.researchQuestion.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || store.isBusy)
            }
            ScienceUI.wrappedNote("Literature & benign evidence synthesis only. Binder design, sequence optimization, wet-lab protocols, and pathogen engineering are permanently blocked.")
        }
        .padding(14)
        .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75))
    }

    private func disclosurePreviewCard(_ prev: BioResearchPreviewResponseDTO) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            TMFlowLayout(spacing: 6) {
                StatusPill(prev.mode, .ready, symbol: "checkmark.shield")
                StatusPill("SHA-256 \(prev.disclosurePreview.payloadSha256.prefix(12))…", .working)
                StatusPill(prev.disclosurePreview.reversible ? "Reversible" : "Non-reversible if dispatched", .attention)
            }
            Text(verbatim: prev.disclosurePreview.exactPreview)
                .font(.caption.monospaced()).padding(8)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 6))
            ScienceUI.wrappedNote(prev.note)
        }
        .padding(12)
        .background(Color.accentColor.opacity(0.05), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.accentColor.opacity(0.2), lineWidth: 0.75))
    }

    private var evidenceCardsPane: some View {
        let items = activeSnap?.cachedResearch ?? []
        let projects = activeSnap?.openlabs ?? []
        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("Structured Claims & Citations").font(.subheadline.weight(.semibold))
                Spacer()
                Text(verbatim: "\(ScienceUI.plural(items.count, "synthesis", "syntheses")) · \(ScienceUI.plural(projects.count, "study", "studies"))")
                    .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
            }
            if items.isEmpty && projects.isEmpty {
                ScienceUI.wrappedNote("No cached syntheses or OpenLabs studies loaded yet.")
            } else {
                ForEach(items.prefix(12)) { item in
                    EvidenceClaimCard(
                        title: ScienceUI.nonEmpty(item.question, "Untitled Query"),
                        synthesis: showUnverifiedSynthesis ? item.synthesisMarkdown : nil,
                        provenance: item.authorIdentity,
                        peerReview: item.peerReviewStatus,
                        correctness: item.correctnessAssessment,
                        citations: item.citations,
                        isSelected: selectedNode?.id == "res:\(item.researchId)",
                        onSelect: { selectedNodeID = "res:\(item.researchId)" },
                        onOpenNotebook: {
                            Task {
                                await store.analyzeInNotebook(
                                    title: "Research: \(item.researchId)",
                                    summary: "\(item.question)\n\n\(item.synthesisMarkdown)",
                                    citations: item.citations,
                                    onOpenNotebook: openNotebook
                                )
                            }
                        }
                    )
                }
                ForEach(projects.prefix(12)) { proj in
                    EvidenceStudyCard(
                        project: proj,
                        isSelected: selectedNode?.id == "ol:\(proj.projectId)",
                        onSelect: { selectedNodeID = "ol:\(proj.projectId)" },
                        onOpenNotebook: {
                            Task {
                                await store.analyzeInNotebook(
                                    title: ScienceUI.nonEmpty(proj.title, "Bio Analysis"),
                                    summary: proj.hypothesisSummary,
                                    citations: ["OpenLabs: \(proj.projectId) (\(proj.browserUrl))"],
                                    onOpenNotebook: openNotebook
                                )
                            }
                        },
                        onExternalURL: onExternalURL
                    )
                }
            }
        }
    }

    private var citationGraphPane: some View {
        let nodes = graphNodes
        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("Citation & Evidence Graph").font(.subheadline.weight(.semibold))
                Spacer()
                Picker("Filter", selection: $evidenceFilter) {
                    Text("All").tag("all")
                    Text("Live").tag("liveVerified")
                    Text("Observed").tag("sourceObserved")
                    Text("Documented").tag("documented")
                }.labelsHidden().controlSize(.mini).fixedSize()
            }
            ZStack {
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .fill(Color.primary.opacity(0.025))
                    .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75))
                if nodes.isEmpty {
                    ScienceUI.wrappedNote("No nodes match this evidence filter.")
                } else {
                    GeometryReader { geo in
                        let positions = Self.layoutPositions(count: nodes.count, in: geo.size)
                        Canvas { ctx, _ in
                            guard let center = positions.first else { return }
                            for i in 1..<positions.count {
                                var p = Path()
                                p.move(to: center)
                                let mid = CGPoint(x: (center.x + positions[i].x) * 0.5, y: (center.y + positions[i].y) * 0.5 - 12)
                                p.addQuadCurve(to: positions[i], control: mid)
                                ctx.stroke(p, with: .color(Color.primary.opacity(0.16)), lineWidth: 1.2)
                            }
                        }
                        ForEach(Array(nodes.enumerated()), id: \.element.id) { idx, node in
                            let pos = positions[idx]
                            let isSel = selectedNode?.id == node.id
                            Button { selectedNodeID = node.id } label: {
                                VStack(spacing: 2) {
                                    Circle()
                                        .fill(isSel ? Color.accentColor : (node.isHub ? Color.primary.opacity(0.75) : Color.secondary.opacity(0.45)))
                                        .frame(width: node.isHub ? 18 : 13, height: node.isHub ? 18 : 13)
                                        .overlay(Circle().strokeBorder(Color.accentColor.opacity(isSel ? 0.5 : 0), lineWidth: 3).frame(width: 24, height: 24))
                                    Text(verbatim: String(node.label.prefix(16)))
                                        .font(.system(size: 9.5, weight: isSel ? .semibold : .regular))
                                        .lineLimit(1)
                                        .foregroundStyle(isSel ? .primary : .secondary)
                                }
                            }
                            .buttonStyle(.plain)
                            .position(pos)
                            .help(node.label)
                            .accessibilityLabel("Evidence node \(node.label)")
                        }
                    }
                }
            }
            .frame(height: 230)

            if let node = selectedNode {
                VStack(alignment: .leading, spacing: 6) {
                    Text(verbatim: node.label).font(.callout.weight(.semibold)).lineLimit(2)
                    ScienceUI.wrappedNote(node.subtitle, lineLimit: 4)
                    TMFlowLayout(spacing: 4) {
                        ForEach(node.citations.prefix(4), id: \.self) { cite in
                            Text(verbatim: cite)
                                .font(.caption2.monospaced())
                                .padding(.horizontal, 6).padding(.vertical, 2)
                                .background(Color.primary.opacity(0.05), in: RoundedRectangle(cornerRadius: 4))
                                .lineLimit(1).truncationMode(.middle)
                        }
                    }
                    TMFlowLayout(spacing: 6) {
                        Button("Send Node to marimo") {
                            Task {
                                await store.analyzeInNotebook(
                                    title: node.label, summary: node.subtitle,
                                    citations: node.citations, onOpenNotebook: openNotebook
                                )
                            }
                        }.buttonStyle(.cloakProminent).controlSize(.small)
                        if let url = node.browserURL {
                            Button("Open Source") { onExternalURL(url) }
                                .buttonStyle(.cloakPush).controlSize(.small)
                        }
                    }
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
            }
        }
        .padding(12)
        .background(Color.primary.opacity(0.02), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75))
    }

    private static func layoutPositions(count: Int, in size: CGSize) -> [CGPoint] {
        guard count > 0 else { return [] }
        let cx = size.width * 0.5, cy = size.height * 0.5
        if count == 1 { return [CGPoint(x: cx, y: cy)] }
        let rx = max(36, size.width * 0.34), ry = max(36, size.height * 0.34)
        var out = [CGPoint(x: cx, y: cy)]
        for i in 1..<count {
            let angle = (Double(i - 1) / Double(count - 1)) * (.pi * 2.0) - .pi / 2.0
            out.append(CGPoint(x: cx + cos(angle) * rx, y: cy + sin(angle) * ry))
        }
        return out
    }
}

private struct EvidenceClaimCard: View {
    let title: String
    let synthesis: String?
    let provenance: String
    let peerReview: String
    let correctness: String
    let citations: [String]
    let isSelected: Bool
    let onSelect: () -> Void
    let onOpenNotebook: () -> Void
    @State private var isHovered = false

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .top) {
                Text(verbatim: title).font(.callout.weight(.semibold)).lineLimit(2)
                Spacer()
                Text(verbatim: ScienceUI.plural(citations.count, "source", "sources"))
                    .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
            }
            if let synthesis {
                ScienceUI.wrappedNote(synthesis, color: .primary, lineLimit: 5)
            } else {
                ScienceUI.wrappedNote("Unverified synthesis hidden — displaying verified citation provenance only.")
            }
            Text(verbatim: "Provenance: \(provenance) · Peer review: \(peerReview) · Correctness: \(correctness)")
                .font(.caption2).foregroundStyle(.secondary)
            TMFlowLayout(spacing: 6) {
                Button("Inspect in Graph", action: onSelect).buttonStyle(.cloakPush).controlSize(.mini)
                Button("Open in marimo", action: onOpenNotebook).buttonStyle(.cloakProminent).controlSize(.mini)
            }
        }
        .padding(11)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background((isSelected ? Color.accentColor.opacity(0.07) : Color.primary.opacity(isHovered ? 0.045 : 0.025)), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(isSelected ? Color.accentColor.opacity(0.45) : Color.primary.opacity(0.08), lineWidth: 0.75))
        .onHover { isHovered = $0 }
    }
}

private struct EvidenceStudyCard: View {
    let project: OpenLabsProjectDTO
    let isSelected: Bool
    let onSelect: () -> Void
    let onOpenNotebook: () -> Void
    let onExternalURL: (URL) -> Void
    @State private var isHovered = false

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            TMFlowLayout(spacing: 6) {
                Text(verbatim: ScienceUI.nonEmpty(project.title, "Untitled Project")).font(.callout.weight(.semibold))
                StatusPill(project.evidenceState == "liveVerified" ? "Live-verified" : (project.evidenceState == "sourceObserved" ? "Source-observed" : "Documented"), project.evidenceState == "liveVerified" ? .ready : .off)
                Text(verbatim: ScienceUI.plural(Int(project.citationCount), "citation", "citations"))
                    .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
            }
            ScienceUI.wrappedNote(project.hypothesisSummary, lineLimit: 4)
            TMFlowLayout(spacing: 6) {
                Button("Inspect in Graph", action: onSelect).buttonStyle(.cloakPush).controlSize(.mini)
                Button("Open in marimo", action: onOpenNotebook).buttonStyle(.cloakProminent).controlSize(.mini)
                if let url = URL(string: project.browserUrl), url.scheme == "https" {
                    Button("Source") { onExternalURL(url) }.buttonStyle(.cloakPush).controlSize(.mini)
                }
            }
        }
        .padding(11)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background((isSelected ? Color.accentColor.opacity(0.07) : Color.primary.opacity(isHovered ? 0.045 : 0.025)), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(isSelected ? Color.accentColor.opacity(0.45) : Color.primary.opacity(0.08), lineWidth: 0.75))
        .onHover { isHovered = $0 }
    }
}
