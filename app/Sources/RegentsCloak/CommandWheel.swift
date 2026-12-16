import AppKit
import Carbon.HIToolbox
import CloakChat
import Observation
import SwiftUI

/// Anywhere-on-macOS 6-sector 2-ring Radial Command Wheel (`⌥⇧Space` hold-flick or tap sticky mode,
/// or right-click on Cloak's menu bar icon). Built for Cloak's Apps system (Ask, Local, Cloud,
/// Private, Work, and Regents) and respects `reduceMotion` and `reduceTransparency`.
@MainActor
final class CommandWheelController {
    private let snapshotProvider: @MainActor () -> CommandWheelSnapshot
    private let onAction: @MainActor (CommandWheelActionID) -> Void
    private let model = WheelSessionState()
    private let hotKey = CommandWheelHotKey()
    private var madePanel: CommandWheelPanel?
    private var madeHosting: NSHostingController<CommandWheelView>?
    private var monitors: [Any] = []
    private var isOpen = false
    private var openedAt: ContinuousClock.Instant?
    private var openedByHotKeyHold = false

    init(
        snapshot: @escaping @MainActor () -> CommandWheelSnapshot,
        onAction: @escaping @MainActor (CommandWheelActionID) -> Void
    ) {
        self.snapshotProvider = snapshot
        self.onAction = onAction
        hotKey.pressed = { [weak self] in self?.handleHotKeyPressed() }
        hotKey.released = { [weak self] in self?.handleHotKeyReleased() }
        _ = hotKey.registerDefault()
    }

    var isVisible: Bool { isOpen }

    func presentAtCursor(holdMode: Bool = false) {
        if isOpen {
            dismiss()
            return
        }
        present(at: NSEvent.mouseLocation, holdMode: holdMode)
    }

    func present(at screenCursor: NSPoint, holdMode: Bool = false) {
        let (panel, _) = ensurePanel()
        model.snapshot = snapshotProvider()
        model.hit = .center
        model.lockedSector = nil
        model.keyboardDriven = false
        openedByHotKeyHold = holdMode
        openedAt = .now
        isOpen = true

        let size = NSSize(width: CommandWheelGeometry.panelDiameter, height: CommandWheelGeometry.panelDiameter)
        let screen = NSScreen.screens.first { $0.frame.contains(screenCursor) } ?? NSScreen.main
        let origin = CommandWheelGeometry.clampedPanelOrigin(
            cursor: screenCursor,
            panelSize: size,
            visibleFrame: screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        )
        panel.setFrame(NSRect(origin: origin, size: size), display: true)
        panel.orderFrontRegardless()
        panel.makeKey()
        installMonitors()
        updateHitFromScreenPoint(NSEvent.mouseLocation)
    }

    func dismiss() {
        guard isOpen else { return }
        isOpen = false
        openedByHotKeyHold = false
        openedAt = nil
        removeMonitors()
        madePanel?.orderOut(nil)
        model.hit = .center
        model.lockedSector = nil
        model.keyboardDriven = false
    }

    private func handleHotKeyPressed() {
        if isOpen {
            dismiss()
        } else {
            present(at: NSEvent.mouseLocation, holdMode: true)
        }
    }

    private func handleHotKeyReleased() {
        guard isOpen, openedByHotKeyHold else { return }
        if case .center = model.hit, let openedAt, openedAt.duration(to: .now) < .milliseconds(220) {
            openedByHotKeyHold = false
            return
        }
        commitCurrentSelectionOrDismiss()
    }

    private func commitCurrentSelectionOrDismiss() {
        switch model.hit {
        case .ring2(let sector, let idx):
            if let item = model.snapshot.item(for: sector, sliceIndex: idx), item.isEnabled {
                let id = item.id
                dismiss()
                onAction(id)
                return
            }
            dismiss()
        case .ring1(let sector):
            if openedByHotKeyHold {
                dismiss()
                return
            }
            if let state = model.snapshot.sectors[sector],
               let item = model.snapshot.findItem(state.primaryAction),
               item.isEnabled {
                let id = item.id
                dismiss()
                onAction(id)
                return
            }
            dismiss()
        case .center:
            dismiss()
        }
    }

    private func triggerDirect(_ actionID: CommandWheelActionID) {
        guard let item = model.snapshot.findItem(actionID), item.isEnabled else {
            NSSound.beep()
            return
        }
        NSHapticFeedbackManager.defaultPerformer.perform(.generic, performanceTime: .now)
        dismiss()
        onAction(actionID)
    }

    private func ensurePanel() -> (CommandWheelPanel, NSHostingController<CommandWheelView>) {
        if let madePanel, let madeHosting {
            return (madePanel, madeHosting)
        }
        let panel = CommandWheelPanel()
        let hosting = NSHostingController(rootView: CommandWheelView(
            state: model,
            onTapSector: { [weak self] in self?.handleSectorTap($0) },
            onTriggerAction: { [weak self] in self?.triggerDirect($0) },
            onCancel: { [weak self] in self?.dismiss() }
        ))
        hosting.view.wantsLayer = true
        hosting.view.layer?.backgroundColor = NSColor.clear.cgColor
        panel.contentView = hosting.view
        panel.onEscape = { [weak self] in self?.dismiss() }
        panel.onResignKey = { [weak self] in
            guard let self, self.isOpen, !self.openedByHotKeyHold else { return }
            if let openedAt = self.openedAt, openedAt.duration(to: .now) < .milliseconds(200) { return }
            self.dismiss()
        }
        madePanel = panel
        madeHosting = hosting
        return (panel, hosting)
    }

    private func handleSectorTap(_ sector: CommandWheelSector) {
        if model.lockedSector == sector,
           let state = model.snapshot.sectors[sector],
           let item = model.snapshot.findItem(state.primaryAction),
           item.isEnabled {
            triggerDirect(item.id)
            return
        }
        selectSectorKeyboard(sector, viaKeyboard: false)
    }

    private func selectSectorKeyboard(_ sector: CommandWheelSector, viaKeyboard: Bool = true) {
        let previous = model.hit
        model.keyboardDriven = viaKeyboard
        model.lockedSector = sector
        model.hit = .ring1(sector)
        if previous != model.hit {
            NSHapticFeedbackManager.defaultPerformer.perform(.alignment, performanceTime: .now)
        }
    }

    private func stepRing2(by delta: Int) {
        let sector = model.lockedSector ?? .ask
        let count = model.snapshot.sliceCount(for: sector)
        guard count > 0 else { return }
        model.keyboardDriven = true
        model.lockedSector = sector
        let nextIndex: Int
        if case .ring2(let currentSector, let currentIdx) = model.hit, currentSector == sector {
            nextIndex = ((currentIdx + delta) % count + count) % count
        } else {
            nextIndex = delta >= 0 ? 0 : (count - 1)
        }
        model.hit = .ring2(sector, nextIndex)
        NSHapticFeedbackManager.defaultPerformer.perform(.alignment, performanceTime: .now)
    }

    private func updateHitFromScreenPoint(_ screenPoint: NSPoint) {
        guard isOpen, let frame = madePanel?.frame else { return }
        let next = CommandWheelGeometry.hitTest(
            offset: CGVector(dx: screenPoint.x - frame.midX, dy: frame.midY - screenPoint.y),
            activeSector: model.lockedSector,
            sliceCount: { [snapshot = model.snapshot] in snapshot.sliceCount(for: $0) }
        )
        guard next != model.hit else { return }
        let crossed = next.activeSector != model.hit.activeSector || next.ring2SliceIndex != model.hit.ring2SliceIndex
        model.keyboardDriven = false
        model.hit = next
        model.lockedSector = next.activeSector
        if crossed && next != .center {
            NSHapticFeedbackManager.defaultPerformer.perform(.alignment, performanceTime: .now)
        }
    }

    private func installMonitors() {
        removeMonitors()
        let moveMask: NSEvent.EventTypeMask = [.mouseMoved, .leftMouseDragged, .rightMouseDragged]
        monitors = [
            NSEvent.addLocalMonitorForEvents(matching: moveMask) { [weak self] event in
                self?.updateHitFromScreenPoint(NSEvent.mouseLocation)
                return event
            },
            NSEvent.addGlobalMonitorForEvents(matching: moveMask) { [weak self] _ in
                MainActor.assumeIsolated {
                    self?.updateHitFromScreenPoint(NSEvent.mouseLocation)
                }
            },
            NSEvent.addLocalMonitorForEvents(matching: [.leftMouseUp, .rightMouseUp]) { [weak self] event in
                guard let self, self.isOpen else { return event }
                if let openedAt = self.openedAt, openedAt.duration(to: .now) < .milliseconds(160) {
                    return event
                }
                let previouslyLocked = self.model.lockedSector
                self.updateHitFromScreenPoint(NSEvent.mouseLocation)
                switch self.model.hit {
                case .ring2:
                    self.commitCurrentSelectionOrDismiss()
                case .center:
                    self.dismiss()
                case .ring1(let sector):
                    if previouslyLocked == sector {
                        self.handleSectorTap(sector)
                    } else {
                        self.model.lockedSector = sector
                    }
                }
                return nil
            },
            NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown]) { [weak self] _ in
                MainActor.assumeIsolated {
                    guard let self, self.isOpen else { return }
                    if let panel = self.madePanel, panel.frame.contains(NSEvent.mouseLocation) { return }
                    self.dismiss()
                }
            },
            NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
                guard let self, self.isOpen else { return event }
                return self.handleKeyDown(event)
            },
        ].compactMap(\.self)
    }

    private func handleKeyDown(_ event: NSEvent) -> NSEvent? {
        switch event.keyCode {
        case 53: // Esc
            dismiss()
            return nil
        case 36, 76, 49: // Return, Enter, Space
            commitCurrentSelectionOrDismiss()
            return nil
        case 51: // Delete / Backspace -> step back from Ring 2 to Ring 1
            if case .ring2(let sector, _) = model.hit {
                model.hit = .ring1(sector)
                return nil
            }
            if model.lockedSector != nil {
                model.lockedSector = nil
                model.hit = .center
                return nil
            }
            dismiss()
            return nil
        case 48: // Tab / Shift-Tab cycles the 6 sectors
            let delta = event.modifierFlags.contains(.shift) ? -1 : 1
            let next = (model.lockedSector ?? .regents).stepped(by: delta)
            selectSectorKeyboard(next)
            return nil
        case 124: // Right Arrow -> clockwise sector
            let next = (model.lockedSector ?? .regents).stepped(by: 1)
            selectSectorKeyboard(next)
            return nil
        case 123: // Left Arrow -> counter-clockwise sector
            let next = (model.lockedSector ?? .local).stepped(by: -1)
            selectSectorKeyboard(next)
            return nil
        case 125: // Down Arrow -> next Ring 2 item
            stepRing2(by: 1)
            return nil
        case 126: // Up Arrow -> previous Ring 2 item (or Ask when idle)
            if model.lockedSector == nil {
                selectSectorKeyboard(.ask)
            } else {
                stepRing2(by: -1)
            }
            return nil
        default:
            break
        }

        if let ch = event.charactersIgnoringModifiers?.lowercased() {
            if let matched = CommandWheelSector.allCases.first(where: { $0.keyboardMnemonic == ch }) {
                selectSectorKeyboard(matched)
                return nil
            }
            if let num = Int(ch) {
                if let sector = model.lockedSector {
                    if let item = model.snapshot.item(for: sector, sliceIndex: num - 1) {
                        triggerDirect(item.id)
                        return nil
                    }
                } else if (1...CommandWheelSector.allCases.count).contains(num) {
                    selectSectorKeyboard(CommandWheelSector.allCases[num - 1])
                    return nil
                }
            }
        }
        return event
    }

    private func removeMonitors() {
        monitors.forEach(NSEvent.removeMonitor)
        monitors.removeAll()
    }
}

@MainActor @Observable
private final class WheelSessionState {
    var snapshot: CommandWheelSnapshot = .build(.init(profile: .privateCloud, localReady: true, connectedAppsCount: 0, appsPaused: false))
    var hit: CommandWheelHit = .center
    var lockedSector: CommandWheelSector?
    var keyboardDriven = false
}

@MainActor
private final class CommandWheelHotKey {
    private let inner = CarbonHotKey(signature: OSType(0x434C_4B57), keyID: 2, trackRelease: true)
    var pressed: () -> Void { get { inner.pressed } set { inner.pressed = newValue } }
    var released: () -> Void { get { inner.released } set { inner.released = newValue } }
    func registerDefault() -> Bool { inner.register(keyCode: UInt32(kVK_Space), modifiers: UInt32(optionKey | shiftKey)) }
    func clear() { inner.clear() }
}

private final class CommandWheelPanel: NSPanel {
    var onResignKey: (() -> Void)?
    var onEscape: (() -> Void)?

    init() {
        let side = CommandWheelGeometry.panelDiameter
        super.init(
            contentRect: NSRect(x: 0, y: 0, width: side, height: side),
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: true
        )
        isFloatingPanel = true
        level = .popUpMenu
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient, .ignoresCycle]
        hidesOnDeactivate = false
        isReleasedWhenClosed = false
        isOpaque = false
        backgroundColor = .clear
        hasShadow = false
    }

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
    override func resignKey() { super.resignKey(); onResignKey?() }
    override func cancelOperation(_ sender: Any?) { onEscape?() }
}

private struct AnnularWedge: Shape {
    let innerRadius: CGFloat
    let outerRadius: CGFloat
    let startDegrees: Double
    let endDegrees: Double
    let gapDegrees: Double

    func path(in rect: CGRect) -> Path {
        let center = CGPoint(x: rect.midX, y: rect.midY)
        let lo = min(startDegrees, endDegrees) + gapDegrees / 2.0
        let hi = max(startDegrees, endDegrees) - gapDegrees / 2.0
        guard hi > lo else { return Path() }
        var p = Path()
        p.addArc(center: center, radius: outerRadius, startAngle: .degrees(lo), endAngle: .degrees(hi), clockwise: false)
        p.addArc(center: center, radius: innerRadius, startAngle: .degrees(hi), endAngle: .degrees(lo), clockwise: true)
        p.closeSubpath()
        return p
    }
}

private struct DialIndicatorArc: Shape {
    let radius: CGFloat
    let startDegrees: Double
    let endDegrees: Double

    func path(in rect: CGRect) -> Path {
        let center = CGPoint(x: rect.midX, y: rect.midY)
        var p = Path()
        p.addArc(center: center, radius: radius, startAngle: .degrees(startDegrees), endAngle: .degrees(endDegrees), clockwise: false)
        return p
    }
}

private struct CommandWheelView: View {
    @Bindable var state: WheelSessionState
    let onTapSector: (CommandWheelSector) -> Void
    let onTriggerAction: (CommandWheelActionID) -> Void
    let onCancel: () -> Void

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorScheme) private var colorScheme

    private func surface(_ nsColor: NSColor, darkOpacity: Double, lightOpacity: Double) -> Color {
        if reduceTransparency { return Color(nsColor: nsColor) }
        return colorScheme == .dark ? Color(nsColor: nsColor).opacity(darkOpacity) : Color.white.opacity(lightOpacity)
    }
    private var surfaceFill: Color { surface(.windowBackgroundColor, darkOpacity: 0.92, lightOpacity: 0.95) }
    private var elevatedSurfaceFill: Color { surface(.controlBackgroundColor, darkOpacity: 0.94, lightOpacity: 0.98) }
    private var dividerStroke: Color { colorScheme == .dark ? .white.opacity(0.13) : .black.opacity(0.09) }
    private var outerRimStroke: Color { colorScheme == .dark ? .white.opacity(0.18) : .black.opacity(0.12) }
    private var activeSector: CommandWheelSector? { state.lockedSector ?? state.hit.activeSector }

    private var hoveredRing2Item: CommandWheelItem? {
        guard case .ring2(let sector, let idx) = state.hit else { return nil }
        return state.snapshot.item(for: sector, sliceIndex: idx)
    }

    private func tintColor(_ tint: CommandWheelTint) -> Color {
        switch tint {
        case .none: .clear
        case .accent: .accentColor
        case .green: .green
        case .amber: .orange
        case .purple: .purple
        }
    }

    private func styledWedge<Label: View>(
        inner: CGFloat, outer: CGFloat, start: Double, end: Double, gap: Double,
        highlighted: Bool, fill: Color, stroke: Color, highlightStrokeOpacity: Double,
        fg: Color, accessibilityLabel: String, accessibilityHint: String,
        onTap: @escaping () -> Void, @ViewBuilder label: () -> Label
    ) -> some View {
        let wedge = AnnularWedge(
            innerRadius: inner, outerRadius: outer, startDegrees: start, endDegrees: end, gapDegrees: gap
        )
        let pos = CommandWheelGeometry.polarPoint(radius: (inner + outer) / 2.0, degrees: (start + end) / 2.0)
        return ZStack {
            wedge
                .fill(highlighted ? Color.accentColor : fill)
                .overlay(wedge.stroke(highlighted ? Color.white.opacity(highlightStrokeOpacity) : stroke, lineWidth: 1))
            label().foregroundStyle(fg).offset(x: pos.x, y: pos.y)
        }
        .contentShape(wedge)
        .onTapGesture(perform: onTap)
        .accessibilityAddTraits(.isButton)
        .accessibilityLabel(accessibilityLabel)
        .accessibilityHint(accessibilityHint)
    }

    var body: some View {
        let side = CommandWheelGeometry.panelDiameter
        ZStack {
            if let sector = activeSector {
                ring2Arc(for: sector)
                    .transition(reduceMotion ? .opacity : .scale(scale: 0.95).combined(with: .opacity))
            }
            ZStack {
                ForEach(CommandWheelSector.allCases) { ring1Wedge(for: $0) }
            }
            .shadow(color: .black.opacity(colorScheme == .dark ? 0.44 : 0.16), radius: 20, y: 7)
            centerHub
        }
        .frame(width: side, height: side)
        .animation(reduceMotion ? nil : Motion.quick, value: activeSector)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Cloak Command Wheel")
    }

    private func ring1Wedge(for sector: CommandWheelSector) -> some View {
        let range = sector.ring1RangeDegrees
        let highlighted = activeSector == sector
        let meta = state.snapshot.sectors[sector]
        let fg: Color = highlighted ? .white : (meta?.isHiddenInSidebar == true ? .secondary.opacity(0.50) : .primary.opacity(0.88))
        return styledWedge(
            inner: CommandWheelGeometry.ring1InnerRadius, outer: CommandWheelGeometry.ring1OuterRadius,
            start: range.start, end: range.end, gap: 1.8, highlighted: highlighted, fill: surfaceFill,
            stroke: dividerStroke, highlightStrokeOpacity: 0.25, fg: fg,
            accessibilityLabel: sector.title, accessibilityHint: meta?.subtitle ?? "",
            onTap: { onTapSector(sector) }
        ) {
            VStack(spacing: 4) {
                ZStack(alignment: .topTrailing) {
                    if sector.usesRegentsLogo {
                        RegentsMarkGlyph(width: 17).frame(height: 15)
                    } else {
                        Image(systemName: sector.symbol).font(.system(size: 15, weight: .semibold)).frame(height: 15)
                    }
                    if let meta, meta.badgeTint != .none {
                        Circle()
                            .fill(highlighted ? Color.white : tintColor(meta.badgeTint))
                            .frame(width: 5.5, height: 5.5)
                            .offset(x: 7, y: -3)
                    }
                }
                Text(sector.title).font(.system(size: 11, weight: .semibold)).lineLimit(1)
            }
        }
    }

    private func ring2Arc(for sector: CommandWheelSector) -> some View {
        let items = state.snapshot.items[sector] ?? []
        let slices = CommandWheelGeometry.ring2SliceAngles(for: sector, count: items.count)
        return ZStack {
            ForEach(Array(zip(items.indices, items)), id: \.1.id) { idx, item in
                let bounds = slices[idx]
                let activeFill = state.hit == .ring2(sector, idx) && item.isEnabled
                let fg: Color = activeFill ? .white : (!item.isEnabled ? .secondary.opacity(0.42) : .primary.opacity(0.90))
                styledWedge(
                    inner: CommandWheelGeometry.ring2InnerRadius, outer: CommandWheelGeometry.ring2OuterRadius,
                    start: bounds.start, end: bounds.end, gap: 1.4, highlighted: activeFill,
                    fill: elevatedSurfaceFill, stroke: outerRimStroke, highlightStrokeOpacity: 0.24, fg: fg,
                    accessibilityLabel: item.title, accessibilityHint: item.disabledReason ?? item.detail ?? "",
                    onTap: { onTriggerAction(item.id) }
                ) {
                    VStack(spacing: 4) {
                        ZStack(alignment: .topTrailing) {
                            Image(systemName: item.symbol).font(.system(size: 15, weight: .medium))
                            if item.isActive {
                                Circle()
                                    .fill(activeFill ? Color.white : Color.green)
                                    .frame(width: 5.5, height: 5.5)
                                    .offset(x: 6.5, y: -3)
                            }
                        }
                        Text(item.title)
                            .font(.system(size: 10.5, weight: .semibold))
                            .multilineTextAlignment(.center)
                            .lineLimit(2)
                            .fixedSize(horizontal: false, vertical: true)
                            .frame(maxWidth: 74)
                        if state.keyboardDriven {
                            Text("\(idx + 1)")
                                .font(.system(size: 9, weight: .medium, design: .monospaced))
                                .foregroundStyle(activeFill ? Color.white.opacity(0.80) : Color.secondary.opacity(0.70))
                        }
                    }
                }
            }
        }
        .shadow(color: .black.opacity(colorScheme == .dark ? 0.38 : 0.14), radius: 16, y: 6)
    }

    private var centerHub: some View {
        let radius = CommandWheelGeometry.hubRadius
        let sectorMeta = activeSector.flatMap { state.snapshot.sectors[$0] }
        let title: String
        let subtitle: String?
        let showPostureDot: Bool

        if let item = hoveredRing2Item {
            title = item.title
            subtitle = item.disabledReason ?? item.detail
            showPostureDot = false
        } else if let sector = activeSector {
            title = sector.title
            subtitle = sectorMeta?.subtitle
            showPostureDot = false
        } else {
            title = state.snapshot.hubTitle
            subtitle = state.snapshot.hubSubtitle.isEmpty ? nil : state.snapshot.hubSubtitle
            showPostureDot = true
        }

        return ZStack {
            Circle()
                .fill(elevatedSurfaceFill)
                .overlay(Circle().stroke(outerRimStroke, lineWidth: 1))
                .frame(width: radius * 2, height: radius * 2)
                .shadow(color: .black.opacity(colorScheme == .dark ? 0.34 : 0.12), radius: 10, y: 3)

            // Signature precision dial arc tracking the active sector around the hub rim.
            if let sector = activeSector {
                let range = sector.ring1RangeDegrees
                DialIndicatorArc(radius: radius - 1.5, startDegrees: range.start + 6, endDegrees: range.end - 6)
                    .stroke(Color.accentColor, style: StrokeStyle(lineWidth: 2.5, lineCap: .round))
                    .frame(width: radius * 2, height: radius * 2)
            }

            VStack(spacing: 3) {
                HStack(spacing: 4) {
                    if showPostureDot, state.snapshot.hubTint != .none {
                        Circle()
                            .fill(tintColor(state.snapshot.hubTint))
                            .frame(width: 6.5, height: 6.5)
                    }
                    Text(title)
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(.primary)
                        .lineLimit(2)
                        .multilineTextAlignment(.center)
                        .minimumScaleFactor(0.8)
                }
                if let subtitle, !subtitle.isEmpty {
                    Text(subtitle)
                        .font(.system(size: 9.5, weight: .medium))
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                        .multilineTextAlignment(.center)
                        .minimumScaleFactor(0.8)
                }
            }
            .padding(.horizontal, 10)
            .frame(width: radius * 1.92)
        }
        .contentShape(Circle())
        .onTapGesture { onCancel() }
        .accessibilityLabel("Cancel Command Wheel")
        .accessibilityValue(subtitle.map { "\(title), \($0)" } ?? title)
    }
}
