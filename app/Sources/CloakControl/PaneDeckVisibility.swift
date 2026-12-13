import Foundation

/// Tracks active visibility across `AppKitPaneDeck` tabs and propagates parent visibility changes
/// across arbitrarily nested decks without firing duplicate transitions.
public struct PaneDeckVisibilityRouter<Key: Hashable> {
    public struct Transition: Equatable {
        public let key: Key
        public let isActive: Bool
        public init(key: Key, isActive: Bool) { self.key = key; self.isActive = isActive }
    }

    public private(set) var activeKey: Key?
    public private(set) var visibility: [Key: Bool] = [:]

    public init() {}

    public func isActive(_ key: Key) -> Bool { visibility[key] ?? false }

    public mutating func sync(selection: Key, parentActive: Bool) -> [Transition] {
        var transitions: [Transition] = []
        if activeKey != selection {
            if let previous = activeKey {
                let wasActive = visibility[previous] ?? false
                visibility[previous] = false
                if wasActive { transitions.append(.init(key: previous, isActive: false)) }
            }
            visibility[selection] = parentActive
            activeKey = selection
            if parentActive { transitions.append(.init(key: selection, isActive: true)) }
        } else {
            let wasActive = visibility[selection] ?? false
            visibility[selection] = parentActive
            if wasActive != parentActive {
                transitions.append(.init(key: selection, isActive: parentActive))
            }
        }
        return transitions
    }

    public mutating func setParentActive(_ parentActive: Bool) -> Transition? {
        guard let key = activeKey else { return nil }
        let wasActive = visibility[key] ?? false
        visibility[key] = parentActive
        return wasActive == parentActive ? nil : .init(key: key, isActive: parentActive)
    }

    public mutating func teardown() -> Transition? {
        defer { activeKey = nil; visibility.removeAll() }
        guard let key = activeKey, visibility[key] == true else { return nil }
        return .init(key: key, isActive: false)
    }
}

extension PaneDeckVisibilityRouter: Sendable where Key: Sendable {}
extension PaneDeckVisibilityRouter.Transition: Sendable where Key: Sendable {}
