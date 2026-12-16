import AppKit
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
    let activeResearchPreview: BioResearchPreviewResponseDTO?
    let openNotebook: @MainActor (String) -> Void
    let openDraft: ((String) -> Void)?
    let onExternalURL: (URL) -> Void

    @State private var showUnverifiedSynthesis = true
    @State private var showNoteComposer = false
    @State private var evidenceFilter = "all"
    @State private var evidenceQuery = ""
    @State private var selectedNodeID: String?
    @ScaledMetric(relativeTo: .body) private var graphHeight: CGFloat = 230

    private var graphNodes: [EvidenceGraphNode] {
        var nodes: [EvidenceGraphNode] = []
        let cached = activeSnap?.cachedResearch ?? []
        let openlabs = activeSnap?.openlabs ?? []
        for item in cached.prefix(6) {
            let cleanAuthor = ScienceUI.singleLine(item.authorIdentity, "")
            let cleanReview = ScienceUI.singleLine(item.peerReviewStatus, "")
            let sub = ScienceUI.joinedNonEmpty([
                cleanAuthor.isEmpty ? "" : "Source: \(cleanAuthor)",
                cleanReview,
            ])
            nodes.append(EvidenceGraphNode(
                id: "res:\(item.researchId)",
                label: ScienceUI.singleLine(item.question, item.researchId),
                subtitle: sub,
                evidenceState: item.peerReviewStatus.lowercased().contains("verified") ? "liveVerified" : "documented",
                citations: item.citations,
                browserURL: nil,
                isHub: true
            ))
        }
        for proj in openlabs.prefix(10) {
            nodes.append(EvidenceGraphNode(
                id: "ol:\(proj.projectId)",
                label: ScienceUI.singleLine(proj.title, proj.projectId),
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
            if let prev = activeResearchPreview {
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
        let gateAllowed = activeSnap?.networkGate.allowed == true
        let gateReason = activeSnap?.networkGate.reason.map { ScienceUI.nonEmpty($0, "") } ?? ""
        let canSaveNote = !store.researchQuestion.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            || !store.noteSynthesisDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        let queryPicker = Picker("Query Kind", selection: $store.researchQueryKind) {
            Text("Papers").tag("papers")
            Text("Patents").tag("patents")
            Text("Clinical Trials").tag("clinicalTrials")
            Text("Public Database").tag("publicDatabase")
            Text("Evidence Synthesis").tag("evidenceSynthesis")
        }.labelsHidden().controlSize(.small).frame(maxWidth: 170)
        let queryField = TextField("Ask a question about papers, patents, or clinical trials…", text: $store.researchQuestion)
            .textFieldStyle(.roundedBorder).onSubmit {
                if gateAllowed { Task { await store.previewLiteratureResearch() } }
            }
        let previewBtn = Button("Preview") { Task { await store.previewLiteratureResearch() } }
            .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
            .disabled(!gateAllowed || store.researchQuestion.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || store.isBusy)
            .help(
                gateAllowed
                    ? "Preview the exact outgoing literature query on this Mac."
                    : "Remote BIOS query preview is paused under \(store.globalNetworkSummary). "
                        + "Switch in Settings → General → Security."
            )
        let saveToggle = Button(showNoteComposer ? "Cancel" : "Add Note") { showNoteComposer.toggle() }
            .buttonStyle(.cloakPush).controlSize(.small).fixedSize()
        return VStack(alignment: .leading, spacing: 8) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                Text("Literature & Evidence").font(.headline).accessibilityAddTraits(.isHeader)
            } trailing: {
                Toggle("Show AI drafts", isOn: $showUnverifiedSynthesis).toggleStyle(.switch).controlSize(.mini)
            }
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) { queryPicker; queryField.frame(minWidth: 200); previewBtn; saveToggle }
                VStack(alignment: .leading, spacing: 8) {
                    queryField
                    AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) { queryPicker } trailing: {
                        HStack(spacing: 6) { previewBtn; saveToggle }
                    }
                }
            }
            if !gateAllowed {
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                    HStack(alignment: .top, spacing: 6) {
                        Image(systemName: "lock.shield").font(.caption).foregroundStyle(.orange)
                        ScienceUI.wrappedNote(
                            gateReason.isEmpty
                                ? "Remote query preview is paused (\(store.globalNetworkSummary)). "
                                    + "Add Note and local templates work offline with no account or wallet."
                                : "\(gateReason) Add Note and local templates still work offline.",
                            color: .orange
                        )
                    }
                } trailing: {
                    AppleBlueLink(title: "Security Settings…") {
                        AppDelegate.current?.showSettings(on: .general)
                    }
                    .font(.caption)
                }
                .padding(.top, 2)
            }
            if showNoteComposer {
                VStack(alignment: .leading, spacing: 6) {
                    TextField("Local synthesis notes or findings (saved privately on this Mac)…", text: $store.noteSynthesisDraft)
                        .textFieldStyle(.roundedBorder).font(.caption)
                    AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                        TextField("Citations (comma-separated DOIs, PMIDs, or URLs)", text: $store.noteCitationsDraft)
                            .textFieldStyle(.roundedBorder).font(.caption)
                    } trailing: {
                        Button("Save to Local Notebook") { Task { await store.saveLocalResearchNote() } }
                            .buttonStyle(.cloakProminent).controlSize(.small).fixedSize()
                            .disabled(!canSaveNote || store.isBusy)
                    }
                    if !canSaveNote {
                        ScienceUI.wrappedNote("Type a question above or enter a local note to save privately on this Mac.")
                    }
                }
                .padding(8)
                .background(Color.primary.opacity(0.025), in: RoundedRectangle(cornerRadius: 7))
            }
            ScienceUI.wrappedNote("Search published papers, patents, and clinical trials.")
        }
        .bioCard(pad: 14, radius: 10, fill: 0.035)
        .cloakAgentDetails(
            CloakAgentDetailSpec(
                elementID: "bio.research.workbench",
                tier: .group,
                title: "Literature & Evidence Workbench",
                summary: "Local-first research notebook and disclosure preview for literature, patents, clinical trials, and public databases.",
                fields: [
                    CloakAgentField("Query Kind", store.researchQueryKind),
                    CloakAgentField("Safety Boundary", "LiteratureEvidenceOnly (binder design, wet-lab & pathogen queries blocked automatically)"),
                    CloakAgentField("Correctness Label", "Not Evaluated by Cloak"),
                ],
                mcpTools: ["cloak_bio_search_research", "cloak_bio_research", "cloak_bio_get_research_result"]
            ),
            settings: store.settings
        )
    }

    private func disclosurePreviewCard(_ prev: BioResearchPreviewResponseDTO) -> some View {
        AppleSettingsGroup {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 8) {
                    Text("Review What Will Be Shared").font(.callout.weight(.semibold))
                    Spacer(minLength: 8)
                    Text(prev.disclosurePreview.reversible ? "Local preview" : "Cannot be undone once sent")
                        .font(.caption)
                        .foregroundStyle(prev.disclosurePreview.reversible ? .secondary : Color.orange)
                }
                ScrollView(.vertical) {
                    Text(verbatim: prev.disclosurePreview.exactPreview).font(.caption.monospaced()).padding(8)
                        .frame(maxWidth: .infinity, alignment: .leading).fixedSize(horizontal: false, vertical: true)
                }
                .frame(maxHeight: 180).environment(\.layoutDirection, .leftToRight)
                .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 6))
                ScienceUI.wrappedNote(prev.note)
            }
            .padding(14)
        }
        .help("SHA-256: \(prev.disclosurePreview.payloadSha256)")
    }

    private var evidenceCardsPane: some View {
        let allItems = activeSnap?.cachedResearch ?? []
        let allProjects = activeSnap?.openlabs ?? []
        let items = allItems.filter {
            ScienceUI.filterMatches(evidenceQuery, in: [$0.question, $0.synthesisMarkdown, $0.authorIdentity])
        }
        let projects = allProjects.filter {
            ScienceUI.filterMatches(evidenceQuery, in: [$0.title, $0.hypothesisSummary, $0.projectId])
        }
        return VStack(alignment: .leading, spacing: 10) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                Text("Saved Research").font(.subheadline.weight(.semibold))
            } trailing: {
                Text(verbatim: "\(ScienceUI.plural(items.count, "note", "notes")) · \(ScienceUI.plural(projects.count, "study", "studies"))")
                    .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
            }
            if allItems.count + allProjects.count > 4 {
                TextField("Filter research notes & studies…", text: $evidenceQuery)
                    .textFieldStyle(.roundedBorder)
                    .font(.caption)
            }
            if items.isEmpty && projects.isEmpty {
                ScienceUI.wrappedNote(
                    allItems.isEmpty && allProjects.isEmpty
                        ? "No cached syntheses or OpenLabs studies loaded yet."
                        : "No research notes or studies match '\(evidenceQuery)'."
                )
            } else {
                LazyVStack(alignment: .leading, spacing: 10) {
                    ForEach(items) { item in
                        let isUserAuthored = item.authorIdentity.localizedCaseInsensitiveContains("Cloak User")
                        let canDelete = !item.researchId.hasPrefix("bio-res-sample-")
                        EvidenceClaimCard(
                            title: ScienceUI.nonEmpty(item.question, "Untitled Query"),
                            synthesis: (showUnverifiedSynthesis || isUserAuthored) ? item.synthesisMarkdown : nil,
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
                            },
                            onCopyBibTeX: {
                                let bib = ScienceUI.bibtexEntry(
                                    id: item.researchId, title: item.question,
                                    author: item.authorIdentity, citations: item.citations
                                )
                                Clipboard.copy(bib)
                                store.noticeText = "Copied BibTeX citation for \(item.researchId)."
                            },
                            onSendToChat: openDraft.map { send in
                                {
                                    let cites = item.citations.isEmpty
                                        ? ""
                                        : "\n\nSources:\n- " + item.citations.joined(separator: "\n- ")
                                    let hdr = "Literature Synthesis (\(item.peerReviewStatus) · "
                                        + "Correctness: \(item.correctnessAssessment))"
                                    send("\(hdr)\nQuestion: \(item.question)\n\n\(item.synthesisMarkdown)\(cites)")
                                }
                            },
                            onDelete: canDelete ? { Task { await store.deleteLocalResearchNote(id: item.researchId) } } : nil
                        )
                    }
                    ForEach(projects) { proj in
                        EvidenceStudyCard(
                            project: proj,
                            settings: store.settings,
                            isSelected: selectedNode?.id == "ol:\(proj.projectId)",
                            onSelect: { selectedNodeID = "ol:\(proj.projectId)" },
                            onOpenNotebook: {
                                Task { await store.analyzeOpenLabsProject(proj, onOpenNotebook: openNotebook) }
                            },
                            onExternalURL: onExternalURL
                        )
                    }
                }
            }
        }
    }

    private var citationGraphPane: some View {
        let nodes = graphNodes
        return VStack(alignment: .leading, spacing: 10) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6) {
                Text("Evidence Map").font(.subheadline.weight(.semibold))
            } trailing: {
                Picker("Filter", selection: $evidenceFilter) {
                    Text("All").tag("all")
                    Text("Live").tag("liveVerified")
                    Text("Observed").tag("sourceObserved")
                    Text("Documented").tag("documented")
                }.labelsHidden().controlSize(.mini).frame(maxWidth: 140)
            }
            ZStack {
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .fill(Color.primary.opacity(0.025))
                    .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.75))
                if nodes.isEmpty {
                    ScienceUI.wrappedNote("No nodes match this evidence filter.")
                } else {
                    GeometryReader { geo in
                        if geo.size.width < 480 || nodes.count > 8 {
                            ScrollView(.vertical) {
                                LazyVStack(alignment: .leading, spacing: 4) {
                                    ForEach(nodes) { node in
                                        let isSel = selectedNode?.id == node.id
                                        Button { selectedNodeID = node.id } label: {
                                            HStack(spacing: 6) {
                                                Circle().fill(isSel ? Color.accentColor : (node.isHub ? Color.primary.opacity(0.75) : Color.secondary.opacity(0.45))).frame(width: 8, height: 8)
                                                Text(verbatim: node.label).font(.caption.weight(isSel ? .semibold : .regular)).lineLimit(1).truncationMode(.tail)
                                                    .foregroundStyle(isSel ? .primary : .secondary).frame(maxWidth: .infinity, alignment: .leading)
                                            }.padding(.horizontal, 8).padding(.vertical, 5)
                                                .background(isSel ? Color.accentColor.opacity(0.12) : Color.clear, in: RoundedRectangle(cornerRadius: 6))
                                        }.buttonStyle(.plain).help(node.label).accessibilityLabel("Evidence node \(node.label)")
                                    }
                                }.padding(6)
                            }
                        } else {
                            let positions = Self.layoutPositions(count: nodes.count, in: geo.size)
                            Canvas { ctx, _ in
                                guard let center = positions.first else { return }
                                for i in 1..<positions.count {
                                    var p = Path(); p.move(to: center)
                                    p.addQuadCurve(to: positions[i], control: CGPoint(x: (center.x + positions[i].x) * 0.5, y: (center.y + positions[i].y) * 0.5 - 12))
                                    ctx.stroke(p, with: .color(Color.primary.opacity(0.16)), lineWidth: 1.2)
                                }
                            }
                            ForEach(Array(nodes.enumerated()), id: \.element.id) { idx, node in
                                let isSel = selectedNode?.id == node.id
                                Button { selectedNodeID = node.id } label: {
                                    VStack(spacing: 2) {
                                        Circle().fill(isSel ? Color.accentColor : (node.isHub ? Color.primary.opacity(0.75) : Color.secondary.opacity(0.45)))
                                            .frame(width: node.isHub ? 18 : 13, height: node.isHub ? 18 : 13)
                                            .overlay(Circle().strokeBorder(Color.accentColor.opacity(isSel ? 0.5 : 0), lineWidth: 3).frame(width: 24, height: 24))
                                        Text(verbatim: node.label).font(.caption2.weight(isSel ? .semibold : .regular))
                                            .lineLimit(1).truncationMode(.tail).frame(maxWidth: 96).foregroundStyle(isSel ? .primary : .secondary)
                                    }
                                }.buttonStyle(.plain).position(positions[idx]).help(node.label).accessibilityLabel("Evidence node \(node.label)")
                            }
                        }
                    }
                }
            }
            .frame(height: graphHeight).clipped()

            if let node = selectedNode {
                let sub = ScienceUI.nonEmpty(node.subtitle, "")
                VStack(alignment: .leading, spacing: 6) {
                    Text(verbatim: node.label).font(.callout.weight(.semibold)).lineLimit(2).help(node.label)
                    if !sub.isEmpty { ScienceUI.wrappedNote(sub, lineLimit: 4).help(sub) }
                    TMFlowLayout(spacing: 4) {
                        ForEach(Array(node.citations.prefix(4).enumerated()), id: \.offset) { _, cite in
                            let cleanCite = ScienceUI.singleLine(cite, "Reference")
                            Text(verbatim: cleanCite)
                                .font(.caption2.monospaced())
                                .padding(.horizontal, 6).padding(.vertical, 2)
                                .background(Color.primary.opacity(0.05), in: RoundedRectangle(cornerRadius: 4))
                                .lineLimit(1).truncationMode(.middle)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .environment(\.layoutDirection, .leftToRight).help(cleanCite)
                        }
                        if node.citations.count > 4 {
                            Text(verbatim: "+ \((node.citations.count - 4).formatted()) more")
                                .font(.caption2).foregroundStyle(.secondary).monospacedDigit()
                        }
                    }
                    TMFlowLayout(spacing: 6) {
                        Button("Open Notebook") {
                            Task {
                                await store.analyzeInNotebook(
                                    title: node.label, summary: node.subtitle,
                                    citations: node.citations, onOpenNotebook: openNotebook
                                )
                            }
                        }.buttonStyle(.cloakProminent).controlSize(.small)
                        Button("Copy BibTeX") {
                            let bib = ScienceUI.bibtexEntry(id: node.id, title: node.label, author: "Cloak Literature Evidence", citations: node.citations)
                            Clipboard.copy(bib)
                            store.noticeText = "Copied BibTeX citation."
                        }.buttonStyle(.cloakPush).controlSize(.small)
                        if let url = node.browserURL {
                            ScienceUI.externalLinkButton("Source", url: url, onExternalURL: onExternalURL)
                        }
                    }
                }
                .padding(.top, 4)
            }
        }
        .bioCard(pad: 14, radius: 10, fill: 0.03)
    }

    private static func layoutPositions(count: Int, in size: CGSize) -> [CGPoint] {
        guard count > 0 else { return [] }
        let cx = size.width * 0.5, cy = size.height * 0.5
        if count == 1 { return [CGPoint(x: cx, y: cy)] }
        let rx = max(24, min(size.width * 0.34, size.width * 0.5 - 56))
        let ry = max(24, min(size.height * 0.34, size.height * 0.5 - 28))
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
    let onCopyBibTeX: () -> Void
    let onSendToChat: (() -> Void)?
    let onDelete: (() -> Void)?
    @State private var isHovered = false

    var body: some View {
        let cleanTitle = ScienceUI.singleLine(title, "Untitled Query")
        let metaLine = ScienceUI.joinedNonEmpty([
            ScienceUI.singleLine(provenance, "").isEmpty ? "" : "Source: \(ScienceUI.singleLine(provenance, ""))",
            ScienceUI.singleLine(peerReview, ""),
            ScienceUI.singleLine(correctness, "").isEmpty ? "" : "Correctness: \(ScienceUI.singleLine(correctness, ""))",
        ])
        VStack(alignment: .leading, spacing: 6) {
            AdaptiveSplitRow(alignment: .top, spacing: 8, verticalSpacing: 4) {
                Text(verbatim: cleanTitle).font(.callout.weight(.semibold)).lineLimit(2).truncationMode(.tail)
                    .frame(minWidth: 0, alignment: .leading).help(cleanTitle)
            } trailing: {
                Text(verbatim: ScienceUI.compactPlural(citations.count, "source", "sources"))
                    .font(.caption2).foregroundStyle(.secondary).monospacedDigit().fixedSize()
                    .help(ScienceUI.plural(citations.count, "source", "sources"))
            }
            if let synthesis {
                let cleanSynth = ScienceUI.nonEmpty(synthesis, "")
                if !cleanSynth.isEmpty { ScienceUI.wrappedNote(cleanSynth, color: .primary, lineLimit: 5).help(cleanSynth) }
            } else {
                ScienceUI.wrappedNote("AI draft hidden — displaying verified citation provenance only.")
            }
            if !metaLine.isEmpty {
                Text(verbatim: metaLine)
                    .font(.caption2).foregroundStyle(.secondary).lineLimit(2).help(metaLine)
            }
            TMFlowLayout(spacing: 6) {
                Button("Open Notebook", action: onOpenNotebook).buttonStyle(.cloakProminent).controlSize(.mini)
                Button("Inspect", action: onSelect).buttonStyle(.cloakPush).controlSize(.mini)
                Button("Copy BibTeX", action: onCopyBibTeX).buttonStyle(.cloakPush).controlSize(.mini)
                if let onSendToChat {
                    Button("Discuss in Chat", action: onSendToChat).buttonStyle(.cloakPush).controlSize(.mini)
                }
                if let onDelete {
                    Button("Delete", action: onDelete).buttonStyle(.cloakPush).controlSize(.mini)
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

private struct EvidenceStudyCard: View {
    let project: OpenLabsProjectDTO
    let settings: AppSettings
    let isSelected: Bool
    let onSelect: () -> Void
    let onOpenNotebook: () -> Void
    let onExternalURL: (URL) -> Void
    @State private var isHovered = false

    var body: some View {
        let title = ScienceUI.singleLine(project.title, "Untitled Project")
        let summary = ScienceUI.nonEmpty(project.hypothesisSummary, "")
        let ev = ScienceUI.evidenceStatus(project.evidenceState)
        let citeCount = Int(project.citationCount)
        VStack(alignment: .leading, spacing: 6) {
            AdaptiveSplitRow(alignment: .top, spacing: 8, verticalSpacing: 4) {
                Text(verbatim: title).font(.callout.weight(.semibold)).lineLimit(2).truncationMode(.tail).help(title)
            } trailing: {
                Text(verbatim: ScienceUI.compactPlural(citeCount, "citation", "citations"))
                    .font(.caption).foregroundStyle(.secondary).monospacedDigit().fixedSize()
                    .help(ScienceUI.plural(citeCount, "citation", "citations"))
            }
            if !summary.isEmpty { ScienceUI.wrappedNote(summary, lineLimit: 3).help(summary) }
            TMFlowLayout(spacing: 8) {
                Button("Open Notebook", action: onOpenNotebook).buttonStyle(.cloakPush).controlSize(.mini)
                Button("Inspect", action: onSelect).buttonStyle(.cloakPush).controlSize(.mini)
                if let url = URL(string: project.browserUrl), url.scheme == "https" {
                    AppleBlueLink(title: "Source", external: true) { onExternalURL(url) }
                        .font(.caption)
                }
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background((isSelected ? Color.accentColor.opacity(0.08) : Color.primary.opacity(isHovered ? 0.05 : 0.035)), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).strokeBorder(isSelected ? Color.accentColor.opacity(0.45) : Color.primary.opacity(0.08), lineWidth: 0.75))
        .onHover { isHovered = $0 }
        .cloakAgentDetails(
            CloakAgentDetailSpec(
                elementID: "bio.research.study.\(project.projectId)",
                tier: .row,
                title: title,
                summary: "OpenLabs evidence study entry.",
                fields: [
                    CloakAgentField("Project ID", project.projectId, monospaced: true),
                    CloakAgentField("Evidence Grade", ev.title),
                    CloakAgentField("Citations", "\(project.citationCount)"),
                ],
                mcpTools: ["cloak_bio_get_project", "cloak_notebook_create"]
            ),
            settings: settings
        )
    }
}
