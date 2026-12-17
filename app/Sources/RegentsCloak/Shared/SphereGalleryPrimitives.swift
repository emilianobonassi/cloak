import CloakChat
import CloakControl
import CloakDoor
import CloakFFI
import Observation
import SwiftUI

extension AppPostureSupport {
    func badge(for profile: SecurityProfile, offline: Bool) -> (title: String, tone: Tone)? {
        switch self {
        case .localFirst:
            return ("Local-ready", .ready)
        case .torSupported:
            if offline || profile == .localOnly { return ("Needs network", .attention) }
            return profile == .anonCloud ? ("Tor", .ready) : nil
        case .privateCloudOnly:
            if offline || profile != .privateCloud { return ("All modes", .attention) }
            return nil
        }
    }

    func isRunnable(in profile: SecurityProfile, offline: Bool) -> Bool {
        isRunnable(profileRaw: profile.rawValue, offline: offline)
    }
}

struct SphereGallerySearchBar: View {
    let placeholder: String
    @Binding var text: String
    var width: CGFloat = 156

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: "magnifyingglass").font(.caption).foregroundStyle(.secondary).accessibilityHidden(true)
            TextField(placeholder, text: $text).textFieldStyle(.plain).font(.callout).frame(minWidth: 110, idealWidth: width, maxWidth: 220)
            if !text.isEmpty {
                Button { text = "" } label: {
                    Image(systemName: "xmark.circle.fill").font(.caption).foregroundStyle(.secondary)
                }.buttonStyle(.plain).accessibilityLabel("Clear filter")
            }
        }
        .padding(.horizontal, 9)
        .padding(.vertical, 5)
        .background(Color.primary.opacity(0.06), in: Capsule())
    }
}

struct SphereGalleryCard<Content: View, Website: View>: View {
    let title: String
    let pinned: Bool
    let onTogglePin: () -> Void
    var cornerRadius: CGFloat = 12
    var controlsAlignment: Alignment = .topTrailing
    var previewHovered = false
    @ViewBuilder let content: (_ active: Bool, _ controlsWidth: CGFloat) -> Content
    @ViewBuilder let website: () -> Website
    @ScaledMetric(relativeTo: .caption2) private var side: CGFloat = 22
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var isHovered = false
    @FocusState private var isFocused: Bool

    @ViewBuilder private var actions: some View {
        PinToggleButton(pinned: pinned, title: title, action: onTogglePin)
        website()
    }

    var body: some View {
        let active = isHovered || previewHovered || isFocused
        content(active, side * 2 + 5)
            .buttonStyle(.plain)
            .accessibilityActions { if !active { actions } }
            .overlay(alignment: controlsAlignment) {
                HStack(spacing: 5) { actions }
                    .fixedSize().padding(12)
                    .opacity(active ? 1 : 0).allowsHitTesting(active)
            }
            .overlay { if pinned { PinnedCornerNotch(cornerRadius: cornerRadius) } }
            .focused($isFocused)
            .onHover { isHovered = $0 }
            .onDisappear { isHovered = false }
            .animation(reduceMotion ? nil : .easeOut(duration: 0.14), value: active)
    }
}

private struct PinnedCornerNotch: View {
    let cornerRadius: CGFloat

    var body: some View {
        Path { $0.addLines([.zero, CGPoint(x: 11, y: 0), CGPoint(x: 11, y: 11)]) }
            .fill(Color.accentColor).frame(width: 11, height: 11)
            .flipsForRightToLeftLayoutDirection(true)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topTrailing)
            .clipShape(RoundedRectangle(cornerRadius: cornerRadius, style: .continuous))
            .allowsHitTesting(false).accessibilityHidden(true)
    }
}

struct ExternalLinkIconButton: View {
    let title: String
    let url: URL
    let action: () -> Void
    @ScaledMetric(relativeTo: .caption2) private var side: CGFloat = 22
    @State private var hovered = false

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 6, style: .continuous)
        Button(action: action) {
            Image(systemName: "arrow.up.right").flipsForRightToLeftLayoutDirection(true)
                .font(.caption2.weight(.semibold)).foregroundStyle(hovered ? Color.primary : Color.secondary)
                .frame(width: side, height: side)
                .background(Color.primary.opacity(hovered ? 0.11 : 0.055), in: shape)
                .contentShape(shape)
        }
        .buttonStyle(.plain).onHover { hovered = $0 }.onDisappear { hovered = false }
        .tip("Open \(url.host() ?? url.absoluteString) in default browser…")
        .accessibilityLabel("Open \(title) website")
    }
}

struct PinToggleButton: View {
    let pinned: Bool
    let title: String
    let action: () -> Void
    @ScaledMetric(relativeTo: .caption2) private var side: CGFloat = 22

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 6, style: .continuous)
        Button(action: action) {
            Image(systemName: pinned ? "pin.fill" : "pin")
                .font(.caption2.weight(.semibold))
                .foregroundStyle(pinned ? Color.accentColor : Color.secondary)
                .frame(width: side, height: side)
                .background(pinned ? Color.accentColor.opacity(0.14) : Color.primary.opacity(0.055), in: shape)
                .contentShape(shape)
        }
        .buttonStyle(.plain)
        .help(pinned ? "Unpin \(title)" : "Pin \(title) to sidebar")
        .accessibilityLabel(pinned ? "Unpin \(title)" : "Pin \(title)")
    }
}

// MARK: - Unified Cross-App Agent Proposals Queue (Aligned with Personal Agent Home)

@MainActor @Observable
final class UnifiedAgentProposalsStore {
    static let shared = UnifiedAgentProposalsStore()
    private(set) var snapshot: PendingProposalsSnapshotDTO = .empty
    private(set) var loading = false
    private var refreshGeneration: UInt64 = 0
    private var pendingRefreshSettings: AppSettings?

    private struct Params: Encodable, Sendable {
        let dataDir: String
        let securityProfile: String
        let offlineSessionEnforced: Bool
    }

    var totalNeedingAttention: Int { snapshot.pendingCount + snapshot.staleCount }
    func count(forDomain domainId: String) -> Int { snapshot.countsByDomain[domainId] ?? 0 }

    func refresh(settings: AppSettings) async {
        if loading {
            pendingRefreshSettings = settings
            return
        }
        loading = true
        defer { loading = false }
        var nextSettings: AppSettings? = settings
        while let current = nextSettings {
            pendingRefreshSettings = nil
            refreshGeneration &+= 1
            let generation = refreshGeneration
            let params = Params(
                dataDir: Launch.layout.support.path,
                securityProfile: current.effectiveSecurityProfile.rawValue,
                offlineSessionEnforced: current.offlineSessionEnforced
            )
            if let result: PendingProposalsSnapshotDTO = try? await CloakFFI.invokeDetached("app_platform.pending_proposals", params: params),
               generation == refreshGeneration {
                snapshot = result
            }
            nextSettings = pendingRefreshSettings
        }
    }

    func openProposal(
        _ item: PendingProposalItemDTO,
        selection: MainWindowSelection,
        settings: AppSettings = .standard,
        localSelection: LocalWorkspaceView.Selection? = nil
    ) {
        let back = CloakReturnLink(sphere: .connectedApps, label: "Connected Apps")
        func ensureVisible(_ sphere: CloakSphere) {
            if !settings.isSphereVisible(sphere) { settings.setSphereVisible(sphere, visible: true) }
        }
        switch item.sphere {
        case "localWork":
            ensureVisible(.localWork)
            let matched = LocalWorkTab.allCases.first {
                $0.rawValue.lowercased() == item.tabId.lowercased() || String(describing: $0) == item.tabId
            }
            selection.localWorkTab = matched ?? .overview
            selection.navigate(to: .localWork, returnTo: back)
        case "local":
            ensureVisible(.local)
            if item.tabId == "notebooks" {
                localSelection?.selectedNotebookID = item.targetId
                AppDelegate.current?.showLocalWorkspace(page: .notebooks, returnTo: back)
            } else {
                AppDelegate.current?.openLocalModels(returnTo: back)
            }
        case "regents":
            ensureVisible(.regents)
            selection.navigate(to: .regents, returnTo: back)
        default:
            ensureVisible(.connectedApps)
            if item.tabId == "agentHome" || item.domainId == "agent_home" {
                selection.selectedAgentHomeProposalID = item.targetId ?? item.id
                selection.connectedAppsTab = .agentHome
            } else {
                selection.connectedAppsTab = .permissions
            }
            selection.navigate(to: .connectedApps)
        }
    }
}

struct UnifiedAgentProposalsSection: View {
    let settings: AppSettings
    let selection: MainWindowSelection
    @State private var store = UnifiedAgentProposalsStore.shared
    @State private var showAll = false

    var body: some View {
        let items = store.snapshot.items
        if !items.isEmpty {
            let visibleItems = showAll ? items : Array(items.prefix(20))
            Section {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(visibleItems) { item in
                        AdaptiveSplitRow(trailingWrap: .trailing) {
                            VStack(alignment: .leading, spacing: 4) {
                                TMFlowLayout(spacing: 6) {
                                    Text(verbatim: item.title).font(.callout.weight(.semibold)).lineLimit(2).fixedSize(horizontal: false, vertical: true)
                                    CalmStatusLabel(item.domainTitle, .off, sep: true)
                                    CalmStatusLabel(item.status == "stale" ? "Stale" : "Needs approval", item.status == "stale" ? .blocked : .attention, sep: true)
                                }
                                Text(verbatim: item.exactEffect)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .fixedSize(horizontal: false, vertical: true)
                                TMFlowLayout(spacing: 8) {
                                    Text(verbatim: "Proposed by \(item.proposedBy)")
                                        .font(.caption2)
                                        .foregroundStyle(.tertiary)
                                    if let reason = item.staleReason {
                                        Text(verbatim: reason)
                                            .font(.caption2)
                                            .foregroundStyle(.orange)
                                            .fixedSize(horizontal: false, vertical: true)
                                    }
                                }
                            }
                        } trailing: {
                            Button("Review") {
                                store.openProposal(
                                    item,
                                    selection: selection,
                                    settings: settings,
                                    localSelection: AppDelegate.current?.localWorkspaceSelection
                                )
                            }
                            .buttonStyle(.cloakProminent)
                            .controlSize(.small)
                            .fixedSize()
                        }
                        .padding(10)
                        .cloakSurfaceCard(cornerRadius: 9)
                    }
                    if items.count > 20 {
                        HStack {
                            Text(verbatim: showAll ? "Showing all \(items.count) proposals" : "Showing 20 of \(items.count) proposals")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                            Spacer()
                            Button(showAll ? "Show fewer" : "Show all \(items.count)") {
                                showAll.toggle()
                            }
                            .buttonStyle(.borderless)
                            .font(.caption)
                        }
                    }
                }
            } header: {
                HStack(spacing: 8) {
                    Text("Pending Agent Proposals")
                    CalmStatusLabel("\(items.count)", store.snapshot.staleCount > 0 ? .blocked : .attention)
                    Spacer()
                    Button("Refresh") { Task { await store.refresh(settings: settings) } }.buttonStyle(.borderless).font(.caption)
                }
            } footer: {
                Text("Cross-app proposals queued by connected agents across Work, Notebooks, and Local AI. Nothing executes without your approval.")
            }
            .onReturn { Task { await store.refresh(settings: settings) } }
        }
    }
}
