import AppIntents
#if !CLOAK_GPUI_BRIDGE
import CloakChat
import CloakControl
import CloakSupervisor
#endif
import Foundation

#if CLOAK_GPUI_BRIDGE
struct AutomationRefusal: LocalizedError {
    let reason: String
    var errorDescription: String? { reason }
}

typealias AutomationResult = Result<String, AutomationRefusal>

final class AutomationReply: Sendable {
    private let complete: @MainActor @Sendable (AutomationResult) -> Void

    init(_ complete: @escaping @MainActor @Sendable (AutomationResult) -> Void) {
        self.complete = complete
    }

    // Rust owns this retain until the single reply, including timeout and shutdown.
    @MainActor func send(source: Int32, name: String, argument: String? = nil) {
        if argument?.utf8.contains(0) == true {
            complete(.failure(AutomationRefusal(reason: "The text contains a null character.")))
            return
        }
        let context = Unmanaged.passRetained(self).toOpaque()
        let id = UInt64(UInt(bitPattern: context))
        func submit(_ input: UnsafePointer<CChar>?) {
            cloak_automation_dispatch(source, name, input, id, receiveAutomationReply, context)
        }
        if let argument {
            argument.withCString { submit($0) }
        } else {
            submit(nil)
        }
    }

    fileprivate func receive(_ result: AutomationResult) {
        if Thread.isMainThread {
            MainActor.assumeIsolated { complete(result) }
        } else {
            DispatchQueue.main.async { self.complete(result) }
        }
    }
}

private func receiveAutomationReply(
    _ context: UnsafeMutableRawPointer, _ id: UInt64, _ status: Int32, _ payload: UnsafePointer<CChar>
) {
    let reply = Unmanaged<AutomationReply>.fromOpaque(context).takeRetainedValue()
    let text = String(cString: payload)
    switch status {
    case 0, 1, 2: reply.receive(.success(text))
    default: reply.receive(.failure(AutomationRefusal(reason: text)))
    }
}

private extension AppIntent {
    @MainActor @discardableResult
    func dispatch(_ argument: String? = nil) async throws -> String {
        let result: AutomationResult = await withCheckedContinuation { continuation in
            AutomationReply { continuation.resume(returning: $0) }
                .send(source: 0, name: String(describing: Self.self), argument: argument)
        }
        return try result.get()
    }
}
#endif

/// Privacy-safe Spotlight, Shortcuts, and macOS 27 control actions (control-only, never accepts prompt text).
enum CloakModeOption: String, AppEnum {
    case local, near, token, anonV

    static let typeDisplayRepresentation = TypeDisplayRepresentation(name: "Cloak Mode")
    static let caseDisplayRepresentations: [CloakModeOption: DisplayRepresentation] = [
        .local: DisplayRepresentation(title: "Local", subtitle: "Offline on this Mac"),
        .near: DisplayRepresentation(title: "NEAR AI", subtitle: "Verified secure hardware"),
        .token: DisplayRepresentation(title: "Private Cloud", subtitle: "Over Tor, paid per prompt in USDC"),
        .anonV: DisplayRepresentation(title: "Anon Inference", subtitle: "Over Tor, with unlinkable payments"),
    ]
    #if !CLOAK_GPUI_BRIDGE
    var chatKind: Chat.Kind {
        switch self {
        case .local: .llama
        case .near: .near
        case .token: .token
        case .anonV: .v
        }
    }
    #endif
}

enum CloakSecurityProfileOption: String, AppEnum {
    case localOnly, anonPrivateCloud, privateCloud

    static let typeDisplayRepresentation = TypeDisplayRepresentation(name: "Security Profile")
    static let caseDisplayRepresentations: [CloakSecurityProfileOption: DisplayRepresentation] = [
        .localOnly: DisplayRepresentation(title: "Local only", subtitle: "Blocks all cloud AI, wallets and serving"),
        .anonPrivateCloud: DisplayRepresentation(title: "Anon only", subtitle: "Local plus Anon Inference over Tor"),
        .privateCloud: DisplayRepresentation(title: "All modes", subtitle: "Local plus every cloud mode"),
    ]
    #if !CLOAK_GPUI_BRIDGE
    var profile: SecurityProfile {
        switch self {
        case .localOnly: .localOnly
        case .anonPrivateCloud: .anonCloud
        case .privateCloud: .privateCloud
        }
    }
    #endif
}

struct StartCloakIntent: AppIntent {
    static let title: LocalizedStringResource = "Start Cloak"
    #if CLOAK_GPUI_BRIDGE
    static let description = IntentDescription("Starts Cloak for connected apps.", categoryName: "Privacy Controls")
    #else
    static let description = IntentDescription("Starts Cloak's Tor connection, rewriter and sandbox.", categoryName: "Privacy Controls")
    #endif
    static let openAppWhenRun = false
    #if compiler(>=6.2)
    @available(macOS 26.0, *) static var supportedModes: IntentModes { .background }
    #endif
    @MainActor func perform() async throws -> some IntentResult & ProvidesDialog {
        #if CLOAK_GPUI_BRIDGE
        let state = try await dispatch()
        let dialog = state.isEmpty ? "Cloak is running for connected apps." : state
        #else
        AppDelegate.current?.handleWidgetCommand(.start)
        let dialog = switch AppDelegate.current?.supervisor.phase {
        case .running: "Cloak is running."
        case .preparing: "Cloak is starting."
        case .needsAttention(let reason): "Cloak needs attention: \(reason.title)."
        default: "Requested Cloak start."
        }
        #endif
        return .result(dialog: "\(dialog)")
    }
}

struct PauseCloakIntent: AppIntent {
    static let title: LocalizedStringResource = "Pause Cloak"
    #if CLOAK_GPUI_BRIDGE
    static let description = IntentDescription("Pauses requests from connected apps.", categoryName: "Privacy Controls")
    #else
    static let description = IntentDescription(
        "Pauses Cloak's Tor connection and sandbox to save memory and battery.",
        categoryName: "Privacy Controls"
    )
    #endif
    static let openAppWhenRun = false
    #if compiler(>=6.2)
    @available(macOS 26.0, *) static var supportedModes: IntentModes { .background }
    #endif
    @MainActor func perform() async throws -> some IntentResult & ProvidesDialog {
        #if CLOAK_GPUI_BRIDGE
        try await dispatch()
        let dialog = "Connected apps are paused."
        #else
        AppDelegate.current?.handleWidgetCommand(.pause)
        let dialog = switch AppDelegate.current?.supervisor.phase {
        case .paused, .ready: "Cloak is paused."
        case .stopping: "Pausing Cloak."
        default: "Requested Cloak pause."
        }
        #endif
        return .result(dialog: "\(dialog)")
    }
}

struct ToggleCoverTrafficIntent: AppIntent {
    static let title: LocalizedStringResource = "Toggle Cover Traffic"
    static let description = IntentDescription("Turns Cloak's background Tor cover traffic on or off.", categoryName: "Privacy Controls")
    static let openAppWhenRun = false
    #if compiler(>=6.2)
    @available(macOS 26.0, *) static var supportedModes: IntentModes { .background }
    #endif
    @MainActor func perform() async throws -> some IntentResult & ProvidesDialog {
        #if CLOAK_GPUI_BRIDGE
        let status = try await dispatch()
        return .result(dialog: "\(status)")
        #else
        AppDelegate.current?.handleWidgetCommand(.toggleCover)
        return .result(dialog: AppSettings.standard.cover ? "Cover traffic is on." : "Cover traffic is off.")
        #endif
    }
}

struct NewPrivateChatIntent: AppIntent {
    static let title: LocalizedStringResource = "New Chat"
    static let description = IntentDescription(
        "Opens a new chat in Cloak without sharing any prompt text with Spotlight or Siri.",
        categoryName: "Chat"
    )
    static let openAppWhenRun = true
    #if compiler(>=6.2)
    @available(macOS 26.0, *) static var supportedModes: IntentModes { .foreground }
    #endif
    @Parameter(title: "Mode") var mode: CloakModeOption?
    static var parameterSummary: some ParameterSummary { Summary("Open a new \(\.$mode) chat in Cloak") }
    @MainActor func perform() async throws -> some IntentResult {
        #if CLOAK_GPUI_BRIDGE
        try await dispatch(mode?.rawValue)
        #else
        AppDelegate.current?.openNewChat(mode: mode?.chatKind)
        #endif
        return .result()
    }
}

struct OpenCloakFundsIntent: AppIntent {
    static let title: LocalizedStringResource = "Open Cloak Funds"
    static let description = IntentDescription(
        "Opens Cloak's Funds for Private Cloud, Anon Inference and NEAR AI.",
        categoryName: "Navigation"
    )
    static let openAppWhenRun = true
    #if compiler(>=6.2)
    @available(macOS 26.0, *) static var supportedModes: IntentModes { .foreground }
    #endif
    @MainActor func perform() async throws -> some IntentResult {
        #if CLOAK_GPUI_BRIDGE
        try await dispatch()
        #else
        AppDelegate.current?.showFunds()
        #endif
        return .result()
    }
}

struct TakeCloakTourIntent: AppIntent {
    static let title: LocalizedStringResource = "Open Cloak Welcome"
    static let description = IntentDescription("Opens Cloak's Welcome.", categoryName: "Navigation")
    static let openAppWhenRun = true
    #if compiler(>=6.2)
    @available(macOS 26.0, *) static var supportedModes: IntentModes { .foreground }
    #endif
    @MainActor func perform() async throws -> some IntentResult {
        #if CLOAK_GPUI_BRIDGE
        try await dispatch()
        #else
        AppDelegate.current?.showTour()
        #endif
        return .result()
    }
}

struct OpenCloakSettingsIntent: AppIntent {
    static let title: LocalizedStringResource = "Open Cloak Settings"
    static let description = IntentDescription("Opens Cloak's Settings window.", categoryName: "Navigation")
    static let openAppWhenRun = true
    #if compiler(>=6.2)
    @available(macOS 26.0, *) static var supportedModes: IntentModes { .foreground }
    #endif
    @MainActor func perform() async throws -> some IntentResult {
        #if CLOAK_GPUI_BRIDGE
        try await dispatch()
        #else
        AppDelegate.current?.showSettings()
        #endif
        return .result()
    }
}

struct GetCloakStatusIntent: AppIntent {
    static let title: LocalizedStringResource = "Get Cloak Status"
    static let description = IntentDescription(
        "Returns Cloak's current status for Shortcuts automations. Never reads chats or keys.",
        categoryName: "Privacy Controls"
    )
    static let openAppWhenRun = false
    #if compiler(>=6.2)
    @available(macOS 26.0, *) static var supportedModes: IntentModes { .background }
    #endif
    @MainActor func perform() async throws -> some IntentResult & ReturnsValue<String> & ProvidesDialog {
        #if CLOAK_GPUI_BRIDGE
        let reply = try await dispatch()
        let status = String(reply.prefix { !$0.isNewline })
        let cover = String(reply.dropFirst(status.count + 1))
        let summary = status == "Needs attention" ? "Cloak needs attention." : "Cloak is \(status.lowercased())."
        return .result(value: status, dialog: "\(summary) \(cover)")
        #else
        let supervisor = AppDelegate.current?.supervisor, phase = supervisor?.phase
        let status = (phase?.state == .preparing) ? (supervisor?.startStep?.menuTitle ?? "Starting…") : (phase?.title ?? "Paused")
        let cover = AppSettings.standard.cover ? "Cover traffic on" : "Cover traffic off"
        return .result(value: status, dialog: "Cloak is \(status). \(cover).")
        #endif
    }
}

struct IsCloakRunningIntent: AppIntent {
    static let title: LocalizedStringResource = "Is Cloak Running"
    static let description = IntentDescription(
        "Returns true while Cloak is running, for Shortcuts automations.",
        categoryName: "Privacy Controls"
    )
    static let openAppWhenRun = false
    #if compiler(>=6.2)
    @available(macOS 26.0, *) static var supportedModes: IntentModes { .background }
    #endif
    @MainActor func perform() async throws -> some IntentResult & ReturnsValue<Bool> {
        #if CLOAK_GPUI_BRIDGE
        let running = try await dispatch()
        return .result(value: running == "true")
        #else
        return .result(value: AppDelegate.current?.supervisor.phase == .running)
        #endif
    }
}

struct SwitchSecurityProfileIntent: AppIntent {
    static let title: LocalizedStringResource = "Switch Cloak Security Profile"
    static let description = IntentDescription(
        "Changes Cloak's security profile (Local only, Anon only or All modes) for Focus and Shortcuts automations.",
        categoryName: "Privacy Controls"
    )
    static let openAppWhenRun = false
    #if compiler(>=6.2)
    @available(macOS 26.0, *) static var supportedModes: IntentModes { .background }
    #endif
    @Parameter(title: "Security Profile") var profile: CloakSecurityProfileOption
    static var parameterSummary: some ParameterSummary { Summary("Switch Cloak to \(\.$profile)") }
    @MainActor func perform() async throws -> some IntentResult & ProvidesDialog {
        #if CLOAK_GPUI_BRIDGE
        try await dispatch(profile.rawValue)
        return .result(dialog: "Security profile updated.")
        #else
        let target = profile.profile
        AppSettings.standard.securityProfile = target
        return .result(dialog: "Switched Cloak Security Profile to \(target.title).")
        #endif
    }
}

struct ScrubSecretsIntent: AppIntent {
    static let title: LocalizedStringResource = "Scrub Secrets with Cloak"
    static let description = IntentDescription(
        "Replaces API keys, private keys and passwords in text with a placeholder, on this Mac.",
        categoryName: "Privacy Controls"
    )
    static let openAppWhenRun = false
    #if compiler(>=6.2)
    @available(macOS 26.0, *) static var supportedModes: IntentModes { .background }
    #endif
    @Parameter(title: "Text") var text: String
    static var parameterSummary: some ParameterSummary { Summary("Scrub secrets from \(\.$text)") }
    @MainActor func perform() async throws -> some IntentResult & ReturnsValue<String> & ProvidesDialog {
        #if CLOAK_GPUI_BRIDGE
        let scrubbed = try await dispatch(text)
        let dialog = scrubbed == text ? "No secrets detected." : "Text scrubbed locally."
        #else
        let (scrubbed, count) = ClipboardSecretGuard.scrubText(text)
        let dialog = count == 0 ? "No secrets detected." : "Scrubbed \(count) secret\(count == 1 ? "" : "s") locally."
        #endif
        return .result(value: scrubbed, dialog: "\(dialog)")
    }
}

struct OpenQuickBarIntent: AppIntent {
    static let title: LocalizedStringResource = "Open Cloak Quick Bar"
    static let description = IntentDescription("Opens Cloak's Quick Bar over any app.", categoryName: "Chat")
    static let openAppWhenRun = true
    #if compiler(>=6.2)
    @available(macOS 26.0, *) static var supportedModes: IntentModes { .foreground }
    #endif
    @MainActor func perform() async throws -> some IntentResult {
        #if CLOAK_GPUI_BRIDGE
        try await dispatch()
        #else
        AppDelegate.current?.toggleQuickBar()
        #endif
        return .result()
    }
}

struct UnloadLocalModelsIntent: AppIntent {
    static let title: LocalizedStringResource = "Unload Local Models"
    static let description = IntentDescription("Frees the memory local models are using.", categoryName: "Privacy Controls")
    static let openAppWhenRun = false
    #if compiler(>=6.2)
    @available(macOS 26.0, *) static var supportedModes: IntentModes { .background }
    #endif
    @MainActor func perform() async throws -> some IntentResult & ProvidesDialog {
        #if CLOAK_GPUI_BRIDGE
        let status = try await dispatch()
        return .result(dialog: "\(status)")
        #else
        AppDelegate.current?.unloadLocalModels()
        return .result(dialog: "Local models unloaded.")
        #endif
    }
}

struct OpenVoiceNotesIntent: AppIntent {
    static let title: LocalizedStringResource = "Open Cloak Voice Notes"
    static let description = IntentDescription("Opens Cloak's voice notes, transcribed on this Mac.", categoryName: "Navigation")
    static let openAppWhenRun = true
    #if compiler(>=6.2)
    @available(macOS 26.0, *) static var supportedModes: IntentModes { .foreground }
    #endif
    @MainActor func perform() async throws -> some IntentResult {
        #if CLOAK_GPUI_BRIDGE
        try await dispatch()
        #else
        AppDelegate.current?.showVoiceNotes()
        #endif
        return .result()
    }
}

struct CloakAppShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(
            intent: OpenQuickBarIntent(),
            phrases: ["Open \(.applicationName) quick bar", "Ask \(.applicationName)"],
            shortTitle: "Open Quick Bar", systemImageName: "sparkles.rectangle.stack"
        )
        AppShortcut(
            intent: NewPrivateChatIntent(),
            phrases: [
                "New private chat in \(.applicationName)",
                "Start a private chat in \(.applicationName)",
                "Open \(.applicationName) chat"
            ],
            shortTitle: "New Chat", systemImageName: "bubble.left.and.text.bubble.right"
        )
        AppShortcut(
            intent: SwitchSecurityProfileIntent(),
            phrases: ["Switch \(.applicationName) security profile", "Change \(.applicationName) security profile"],
            shortTitle: "Switch Security Profile", systemImageName: "lock.shield"
        )
        AppShortcut(
            intent: UnloadLocalModelsIntent(),
            phrases: ["Unload local models in \(.applicationName)", "Free \(.applicationName) memory"],
            shortTitle: "Unload Local Models", systemImageName: "memorychip"
        )
        AppShortcut(
            intent: StartCloakIntent(),
            phrases: ["Start \(.applicationName)", "Connect \(.applicationName) to Tor"],
            shortTitle: "Start Cloak", systemImageName: "lock.shield.fill"
        )
        AppShortcut(
            intent: PauseCloakIntent(),
            phrases: ["Pause \(.applicationName)", "Stop \(.applicationName) Tor"],
            shortTitle: "Pause Cloak", systemImageName: "pause.circle"
        )
        AppShortcut(
            intent: ToggleCoverTrafficIntent(),
            phrases: ["Toggle cover traffic in \(.applicationName)", "Switch cover traffic in \(.applicationName)"],
            shortTitle: "Toggle Cover Traffic", systemImageName: "waveform.path"
        )
        AppShortcut(
            intent: OpenCloakFundsIntent(),
            phrases: ["Open funds in \(.applicationName)", "Check \(.applicationName) funds"],
            shortTitle: "Open Funds", systemImageName: "creditcard"
        )
        AppShortcut(
            intent: TakeCloakTourIntent(),
            phrases: ["Open \(.applicationName) welcome", "Show \(.applicationName) welcome"],
            shortTitle: "Welcome", systemImageName: "sparkles"
        )
    }
}
