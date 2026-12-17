import AppKit

#if CLOAK_GPUI_BRIDGE
private class AutomationCommand: NSScriptCommand {
    override func performDefaultImplementation() -> Any? {
        // Cocoa supplies a non-Sendable command. Both accesses stay on the main actor.
        nonisolated(unsafe) let command = self
        MainActor.assumeIsolated {
            command.suspendExecution()
            AutomationReply { result in
                if case .failure(let error) = result {
                    command.scriptErrorNumber = errAEEventFailed
                    command.scriptErrorString = error.reason
                }
                command.resumeExecution(withResult: nil)
            }.send(source: 1, name: NSStringFromClass(type(of: command)))
        }
        return nil
    }
}

@objc(CloakStartCommand) private final class StartCommand: AutomationCommand {}
@objc(CloakPauseCommand) private final class PauseCommand: AutomationCommand {}
@objc(CloakShowChatCommand) private final class ShowChatCommand: AutomationCommand {}
@objc(CloakShowAgentsCommand) private final class ShowAgentsCommand: AutomationCommand {}
@objc(CloakShowDarkbloomCommand) private final class ShowDarkbloomCommand: AutomationCommand {}
@objc(CloakShowDetailsCommand) private final class ShowDetailsCommand: AutomationCommand {}
@objc(CloakShowSettingsCommand) private final class ShowSettingsCommand: AutomationCommand {}

// The GPUI linker roots this symbol. Cocoa and Shortcuts discover the types by name.
@_cdecl("cloak_macos_automation_link_anchor")
public func cloakMacOSAutomationLinkAnchor() -> Int {
    let types: [Any.Type] = [
        StartCloakIntent.self, PauseCloakIntent.self, ToggleCoverTrafficIntent.self, NewPrivateChatIntent.self,
        OpenCloakFundsIntent.self, TakeCloakTourIntent.self, OpenCloakSettingsIntent.self, GetCloakStatusIntent.self,
        IsCloakRunningIntent.self, SwitchSecurityProfileIntent.self, ScrubSecretsIntent.self, OpenQuickBarIntent.self,
        UnloadLocalModelsIntent.self, OpenVoiceNotesIntent.self, CloakAppShortcuts.self,
        StartCommand.self, PauseCommand.self, ShowChatCommand.self, ShowAgentsCommand.self,
        ShowDarkbloomCommand.self, ShowDetailsCommand.self, ShowSettingsCommand.self,
    ]
    return Set(types.map { ObjectIdentifier($0) }).count
}
#else
import CloakControl

// AppleScript commands exposed via RegentsCloak.sdef (start, pause, show windows).

@objc(CloakStartCommand) final class StartCommand: NSScriptCommand {
    override func performDefaultImplementation() -> Any? {
        refuse(MainActor.assumeIsolated { AppDelegate.current.supervisor.send(.start) })
        return nil
    }
}

@objc(CloakPauseCommand) final class PauseCommand: NSScriptCommand {
    override func performDefaultImplementation() -> Any? {
        refuse(MainActor.assumeIsolated { AppDelegate.current.supervisor.send(.pause) })
        return nil
    }
}

@objc(CloakShowChatCommand) final class ShowChatCommand: NSScriptCommand {
    override func performDefaultImplementation() -> Any? {
        MainActor.assumeIsolated { AppDelegate.current.showChat() }
        return nil
    }
}

@objc(CloakShowAgentsCommand) final class ShowAgentsCommand: NSScriptCommand {
    override func performDefaultImplementation() -> Any? {
        MainActor.assumeIsolated { AppDelegate.current.showAgents() }
        return nil
    }
}

#if DARKBLOOM
@objc(CloakShowDarkbloomCommand) final class ShowDarkbloomCommand: NSScriptCommand {
    override func performDefaultImplementation() -> Any? {
        MainActor.assumeIsolated { AppDelegate.current.showDarkbloom() }
        return nil
    }
}
#endif

@objc(CloakShowDetailsCommand) final class ShowDetailsCommand: NSScriptCommand {
    override func performDefaultImplementation() -> Any? {
        MainActor.assumeIsolated { AppDelegate.current.showDetails() }
        return nil
    }
}

@objc(CloakShowSettingsCommand) final class ShowSettingsCommand: NSScriptCommand {
    override func performDefaultImplementation() -> Any? {
        MainActor.assumeIsolated { AppDelegate.current.showSettings() }
        return nil
    }
}

extension NSScriptCommand {
    fileprivate func refuse(_ refusal: Refusal?) {
        guard let refusal else { return }
        scriptErrorNumber = errAEEventFailed
        scriptErrorString = refusal.title
    }
}
#endif
