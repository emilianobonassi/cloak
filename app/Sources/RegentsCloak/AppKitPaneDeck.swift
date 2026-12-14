import AppKit
import CloakControl
import Observation
import SwiftUI

extension EnvironmentValues {
    /// True while a pane hosted inside `AppKitPaneDeck` (and all enclosing decks) is active and visible.
    @Entry var cloakPaneActive: Bool = true
}

@MainActor @Observable
private final class PaneVisibilityState {
    var isActive: Bool
    init(isActive: Bool) { self.isActive = isActive }
}

private struct PaneVisibilityHost: View {
    let visibility: PaneVisibilityState
    let content: AnyView

    var body: some View {
        content
            .textSelection(.enabled)
            .disclosureGroupStyle(CloakDisclosureGroupStyle())
            .frame(minWidth: 0, maxWidth: .infinity, minHeight: 0, maxHeight: .infinity, alignment: .topLeading)
            .environment(\.cloakPaneActive, visibility.isActive)
    }
}

@MainActor
private protocol PaneDeckVisibilityReceiver: AnyObject {
    func receiveParentActive(_ active: Bool)
}

/// Native AppKit container that lazily creates one `NSHostingView` per visited pane
/// and switches via `NSView.isHidden` for instant (< 5ms) warm switches while refreshing
/// active pane captures and propagating visibility transitions through nested decks.
struct AppKitPaneDeck<Key: Hashable>: NSViewRepresentable {
    let selection: Key
    var onVisibilityChange: ((Key, Bool) -> Void)? = nil
    let makeContent: (Key) -> AnyView
    @Environment(\.cloakPaneActive) private var parentActive

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeNSView(context: Context) -> DeckContainerView {
        let container = DeckContainerView()
        container.clipsToBounds = true
        let coordinator = context.coordinator
        container.onParentActiveChange = { [weak coordinator] active in
            coordinator?.setParentActive(active)
        }
        coordinator.sync(in: container, selection: selection, parentActive: parentActive, onVisibilityChange: onVisibilityChange, makeContent: makeContent)
        return container
    }

    func updateNSView(_ container: DeckContainerView, context: Context) {
        context.coordinator.sync(in: container, selection: selection, parentActive: parentActive, onVisibilityChange: onVisibilityChange, makeContent: makeContent)
    }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView: DeckContainerView, context: Context) -> CGSize? {
        proposal.replacingUnspecifiedDimensions(by: CGSize(width: 640, height: 480))
    }

    static func dismantleNSView(_ container: DeckContainerView, coordinator: Coordinator) {
        container.onParentActiveChange = nil
        coordinator.teardown()
    }

    final class DeckContainerView: NSView, PaneDeckVisibilityReceiver {
        var onParentActiveChange: (@MainActor (Bool) -> Void)?
        override var isFlipped: Bool { true }
        func receiveParentActive(_ active: Bool) { onParentActiveChange?(active) }
    }

    @MainActor
    final class Coordinator {
        private var hosts: [Key: NSHostingView<PaneVisibilityHost>] = [:]
        private var visibilities: [Key: PaneVisibilityState] = [:]
        private var router = PaneDeckVisibilityRouter<Key>()
        private var visibilityCallback: ((Key, Bool) -> Void)?

        func sync(in container: NSView, selection: Key, parentActive: Bool, onVisibilityChange: ((Key, Bool) -> Void)?, makeContent: (Key) -> AnyView) {
            visibilityCallback = onVisibilityChange
            let visibility = visibilities[selection] ?? {
                let created = PaneVisibilityState(isActive: parentActive)
                visibilities[selection] = created
                return created
            }()
            let wrapped = PaneVisibilityHost(visibility: visibility, content: makeContent(selection))
            let host: NSHostingView<PaneVisibilityHost>
            if let existing = hosts[selection] {
                existing.rootView = wrapped
                host = existing
            } else {
                let created = NSHostingView(rootView: wrapped)
                created.sizingOptions = []
                created.translatesAutoresizingMaskIntoConstraints = false
                container.addSubview(created)
                NSLayoutConstraint.activate([
                    created.leadingAnchor.constraint(equalTo: container.leadingAnchor),
                    created.trailingAnchor.constraint(equalTo: container.trailingAnchor),
                    created.topAnchor.constraint(equalTo: container.topAnchor),
                    created.bottomAnchor.constraint(equalTo: container.bottomAnchor),
                ])
                hosts[selection] = created
                host = created
            }
            let previousKey = router.activeKey
            let transitions = router.sync(selection: selection, parentActive: parentActive)
            for transition in transitions where !transition.isActive {
                apply(transition)
            }
            if previousKey != selection {
                if let previousKey, let oldHost = hosts[previousKey] {
                    oldHost.isHidden = true
                }
                host.isHidden = false
                container.needsLayout = true
            }
            for transition in transitions where transition.isActive {
                apply(transition)
            }
        }

        func setParentActive(_ parentActive: Bool) {
            if let transition = router.setParentActive(parentActive) {
                apply(transition)
            }
        }

        private func apply(_ transition: PaneDeckVisibilityRouter<Key>.Transition) {
            if !transition.isActive, let host = hosts[transition.key],
               let responder = host.window?.firstResponder as? NSView, responder.isDescendant(of: host) {
                host.window?.makeFirstResponder(nil)
            }
            visibilities[transition.key]?.isActive = transition.isActive
            if let host = hosts[transition.key] {
                Self.propagatePaneActive(in: host, active: transition.isActive)
            }
            visibilityCallback?(transition.key, transition.isActive)
        }

        private static func propagatePaneActive(in view: NSView, active: Bool) {
            for subview in view.subviews {
                if let deck = subview as? any PaneDeckVisibilityReceiver {
                    deck.receiveParentActive(active)
                } else {
                    propagatePaneActive(in: subview, active: active)
                }
            }
        }

        func teardown() {
            if let transition = router.teardown() {
                apply(transition)
            }
            hosts.removeAll()
            visibilities.removeAll()
        }
    }
}
