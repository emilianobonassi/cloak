import Observation
import SwiftUI

/// The app's two speeds. A press, hover or switch answers at `quick`;
/// anything that appears, leaves or changes size moves at `settle`.
enum Motion {
    static let quick = Animation.snappy(duration: 0.15)
    static let settle = Animation.smooth(duration: 0.25)
}

/// Destination cues fired by Command Wheel actions, Settings search hits, and deep-link buttons
/// so the resulting screen scrolls to the anchor and sweeps a calm 1-second lightwave onto the CTA.
enum ArrivalTarget: String, CaseIterable, Hashable, Sendable {
    case quickBarInput
    case localChatComposer
    case cloudChatComposer
    case voiceNoteRecord
    case activityTimeline
    case trustProofsVerify
    case connectedAppsPrimary
    case cloudAndFundsOverview
    case libraryAddOrSearch
    case settingsUpdates
    case settingsConnections
    case settingsTor
    case settingsFirewall
    case settingsDeviceLabel
    case settingsRemoteControl
    case settingsAppIcon
    case settingsRegentsAccount
    case settingsWalletBackups
    case settingsLaunchHistory
    case settingsVoice
    case settingsRemoteHosts
    case settingsOtherDevices
    case settingsAppearance
    case settingsInterfaceStyle
    case settingsSidebar
    case settingsPaneDensity
    case settingsThemes
    case settingsQuickBar
    case settingsNotifications
    case settingsStatusDownload
    case settingsCoverTraffic
    case settingsMemoryCache
    case settingsRestoreDefaults
    case settingsSessionLog
    case settingsFeedback
    case firewallRules
    case hermesRemoteMCP
    case advancedPort
}

/// Coordinates 1-time arrival lightwaves, anchored scrolling, and direct sheet launches across windows.
@MainActor
@Observable
final class ArrivalCueStore {
    static let shared = ArrivalCueStore()

    private(set) var activeTarget: ArrivalTarget?
    private(set) var activeToken: UInt64 = 0
    private(set) var activeFiredAt: Date = .distantPast
    private(set) var firewallTestToken: UInt64 = 0
    private(set) var firewallTestFiredAt: Date = .distantPast
    private var clearTask: Task<Void, Never>?

    func pulse(_ target: ArrivalTarget) {
        activeToken &+= 1
        activeTarget = target
        activeFiredAt = .now
        let token = activeToken
        clearTask?.cancel()
        clearTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(3.2))
            guard let self, self.activeToken == token else { return }
            self.activeTarget = nil
        }
    }

    func requestFirewallTest() {
        firewallTestToken &+= 1
        firewallTestFiredAt = .now
    }

    func isFresh(_ target: ArrivalTarget, maxAge: TimeInterval = 2.6) -> Bool {
        activeTarget == target && Date.now.timeIntervalSince(activeFiredAt) <= maxAge
    }

    func hasFreshFirewallTestRequest(since handledToken: UInt64, maxAge: TimeInterval = 2.5) -> Bool {
        firewallTestToken > handledToken && Date.now.timeIntervalSince(firewallTestFiredAt) <= maxAge
    }
}

/// Renders a slow 1-second luminous lightwave sweeping across the target button/control
/// and settling into a brief accent ring before fading out cleanly.
private struct ArrivalPulseModifier: ViewModifier {
    let target: ArrivalTarget
    let cornerRadius: CGFloat
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.cloakPaneActive) private var isPaneActive
    @State private var handledToken: UInt64 = 0
    @State private var waveProgress: CGFloat = -0.55
    @State private var waveOpacity: Double = 0
    @State private var ringIntensity: Double = 0
    @State private var pulseTask: Task<Void, Never>?

    func body(content: Content) -> some View {
        let store = ArrivalCueStore.shared
        let shape = RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
        content
            .overlay {
                ZStack {
                    if !reduceMotion && waveOpacity > 0.001 {
                        GeometryReader { geo in
                            let w = max(geo.size.width, 44)
                            let bandW = max(w * 0.72, 56)
                            LinearGradient(
                                stops: [
                                    .init(color: .clear, location: 0.0),
                                    .init(color: Color.accentColor.opacity(0.24), location: 0.25),
                                    .init(color: Color.white.opacity(0.62), location: 0.50),
                                    .init(color: Color.accentColor.opacity(0.32), location: 0.75),
                                    .init(color: .clear, location: 1.0),
                                ],
                                startPoint: .leading,
                                endPoint: .trailing
                            )
                            .frame(width: bandW, height: geo.size.height * 2.2)
                            .rotationEffect(.degrees(-16))
                            .offset(x: (w + bandW) * waveProgress - bandW * 0.5, y: -geo.size.height * 0.6)
                            .opacity(waveOpacity)
                        }
                        .clipShape(shape)
                    }
                    shape
                        .fill(Color.accentColor.opacity(0.11 * ringIntensity))
                    shape
                        .strokeBorder(Color.accentColor.opacity(0.92 * ringIntensity), lineWidth: 2)
                        .shadow(color: Color.accentColor.opacity(reduceMotion ? 0 : 0.45 * ringIntensity), radius: 8)
                }
                .allowsHitTesting(false)
            }
            .onAppear { triggerIfNeeded(store) }
            .onChange(of: store.activeToken) { _, _ in triggerIfNeeded(store) }
            .onChange(of: isPaneActive) { _, active in if active { triggerIfNeeded(store) } }
            .onDisappear { reset() }
    }

    private func reset() {
        pulseTask?.cancel(); pulseTask = nil
        waveProgress = -0.55; waveOpacity = 0; ringIntensity = 0
    }

    private func triggerIfNeeded(_ store: ArrivalCueStore) {
        guard isPaneActive, store.isFresh(target), store.activeToken != handledToken else { return }
        handledToken = store.activeToken
        pulseTask?.cancel()
        waveProgress = -0.55; waveOpacity = 0; ringIntensity = 0
        pulseTask = Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(150))
            guard !Task.isCancelled else { return }
            if reduceMotion {
                withAnimation(.easeOut(duration: 0.28)) { ringIntensity = 1 }
                try? await Task.sleep(for: .milliseconds(820))
                guard !Task.isCancelled else { return }
                withAnimation(.easeOut(duration: 0.5)) { ringIntensity = 0 }
                return
            }
            waveOpacity = 1
            withAnimation(.timingCurve(0.22, 0.08, 0.22, 1.0, duration: 1.0)) {
                waveProgress = 1.35
                ringIntensity = 1
            }
            try? await Task.sleep(for: .milliseconds(1000))
            guard !Task.isCancelled else { return }
            waveOpacity = 0
            try? await Task.sleep(for: .milliseconds(420))
            guard !Task.isCancelled else { return }
            withAnimation(.easeOut(duration: 0.55)) { ringIntensity = 0 }
        }
    }
}

/// Sweeps a gentle horizontal lightwave across a Settings row toward its trailing CTA button.
private struct ArrivalRowGuideModifier: ViewModifier {
    let target: ArrivalTarget
    let cornerRadius: CGFloat
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.cloakPaneActive) private var isPaneActive
    @State private var handledToken: UInt64 = 0
    @State private var progress: CGFloat = -0.35
    @State private var opacity: Double = 0
    @State private var task: Task<Void, Never>?

    func body(content: Content) -> some View {
        let store = ArrivalCueStore.shared
        let shape = RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
        content
            .overlay {
                if !reduceMotion && opacity > 0.001 {
                    GeometryReader { geo in
                        let w = max(geo.size.width, 120)
                        let bandW = max(w * 0.42, 90)
                        LinearGradient(
                            stops: [
                                .init(color: .clear, location: 0.0),
                                .init(color: Color.accentColor.opacity(0.14), location: 0.35),
                                .init(color: Color.accentColor.opacity(0.24), location: 0.65),
                                .init(color: .clear, location: 1.0),
                            ],
                            startPoint: .leading,
                            endPoint: .trailing
                        )
                        .frame(width: bandW, height: geo.size.height)
                        .offset(x: (w + bandW) * progress - bandW)
                        .opacity(opacity)
                    }
                    .clipShape(shape)
                    .allowsHitTesting(false)
                }
            }
            .onAppear { triggerIfNeeded(store) }
            .onChange(of: store.activeToken) { _, _ in triggerIfNeeded(store) }
            .onChange(of: isPaneActive) { _, active in if active { triggerIfNeeded(store) } }
            .onDisappear { task?.cancel(); opacity = 0; progress = -0.35 }
    }

    private func triggerIfNeeded(_ store: ArrivalCueStore) {
        guard !reduceMotion, isPaneActive, store.isFresh(target), store.activeToken != handledToken else { return }
        handledToken = store.activeToken
        task?.cancel()
        progress = -0.35; opacity = 0
        task = Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(90))
            guard !Task.isCancelled else { return }
            opacity = 1
            withAnimation(.easeInOut(duration: 0.78)) { progress = 1.15 }
            try? await Task.sleep(for: .milliseconds(640))
            guard !Task.isCancelled else { return }
            withAnimation(.easeOut(duration: 0.24)) { opacity = 0 }
        }
    }
}

/// Wraps a scrollable pane in `ScrollViewReader` so deep-linking to any matching `ArrivalTarget`
/// scrolls its anchored row cleanly to center before the 1-second lightwave plays.
private struct ArrivalScrollModifier: ViewModifier {
    let targets: Set<ArrivalTarget>
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.cloakPaneActive) private var isPaneActive
    @State private var handledToken: UInt64 = 0
    @State private var scrollTask: Task<Void, Never>?

    func body(content: Content) -> some View {
        let store = ArrivalCueStore.shared
        ScrollViewReader { proxy in
            content
                .onAppear { scrollIfNeeded(store, proxy: proxy) }
                .onChange(of: store.activeToken) { _, _ in scrollIfNeeded(store, proxy: proxy) }
                .onChange(of: isPaneActive) { _, active in if active { scrollIfNeeded(store, proxy: proxy) } }
                .onDisappear { scrollTask?.cancel(); scrollTask = nil }
        }
    }

    private func scrollIfNeeded(_ store: ArrivalCueStore, proxy: ScrollViewProxy) {
        guard isPaneActive, let target = store.activeTarget, targets.contains(target),
              store.isFresh(target), store.activeToken != handledToken else { return }
        handledToken = store.activeToken
        scrollTask?.cancel()
        scrollTask = Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(60))
            guard !Task.isCancelled else { return }
            withAnimation(reduceMotion ? nil : Motion.settle) {
                proxy.scrollTo(target, anchor: .center)
            }
        }
    }
}

extension View {
    func arrivalPulse(_ target: ArrivalTarget, cornerRadius: CGFloat = 10) -> some View {
        modifier(ArrivalPulseModifier(target: target, cornerRadius: cornerRadius))
    }

    func arrivalRowGuide(_ target: ArrivalTarget, cornerRadius: CGFloat = 8) -> some View {
        self.id(target).modifier(ArrivalRowGuideModifier(target: target, cornerRadius: cornerRadius))
    }

    func arrivalScrollContainer(targets: Set<ArrivalTarget>) -> some View {
        modifier(ArrivalScrollModifier(targets: targets))
    }
}

/// The small green tick that marks something finishing: a download landing,
/// a message sent. It bounces once as it appears, and only appears for
/// people who asked macOS to reduce motion.
struct DoneTick: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var landed = false

    var body: some View {
        Image(systemName: "checkmark.circle.fill")
            .foregroundStyle(Tone.ready.color)
            .symbolEffect(.bounce, options: .nonRepeating, value: landed)
            .transition(reduceMotion ? .opacity : .scale(scale: 0.6).combined(with: .opacity))
            .onAppear { if !reduceMotion { landed = true } }
            .accessibilityLabel("Done")
    }
}
