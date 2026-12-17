import AppKit
import CloakChat
import CloakDoor
import SwiftUI

/// Live state snapshot + action routing for Cloak's 6-sector Apps Radial Command Wheel.
extension AppDelegate {
    func makeCommandWheel() -> CommandWheelController {
        CommandWheelController(
            snapshot: { [unowned self] in self.currentCommandWheelSnapshot() },
            onAction: { [unowned self] in self.performCommandWheelAction($0) }
        )
    }

    func presentCommandWheel() {
        commandWheel.presentAtCursor(holdMode: false)
    }

    private func currentCommandWheelSnapshot() -> CommandWheelSnapshot {
        let settings = AppSettings.standard
        let localReady = downloads.contains { !$0.rewords && $0.state == .installed }
            || AppSettings.externalLocalSelection(in: .standard) != nil
        let badge = madeChat.flatMap { chat in
            UnifiedBalanceBuilder.snapshot(
                settings: settings,
                wallet: chat.wallet,
                veniceMode: chat.veniceMode,
                surplusMode: chat.surplusMode,
                arcMode: chat.arcMode,
                payer: chat.payer,
                nearMode: nearMode
            ).menuBadge
        }
        #if DARKBLOOM
        let hasDarkbloom = true
        #else
        let hasDarkbloom = false
        #endif
        return CommandWheelSnapshot.build(
            CommandWheelContext(
                profile: settings.securityProfile,
                offlineSessionEnforced: settings.offlineSessionEnforced,
                localReady: localReady,
                connectedAppsCount: door.apps.count,
                appsPaused: settings.doorPaused,
                pendingProposalsCount: UnifiedAgentProposalsStore.shared.totalNeedingAttention,
                balanceSummary: badge,
                localVisible: settings.isSphereVisible(.local),
                cloudVisible: settings.isSphereVisible(.cloudAndCredits),
                privateVisible: settings.isSphereVisible(.privateFunds),
                workVisible: settings.isSphereVisible(.localWork),
                regentsVisible: settings.isSphereVisible(.regents),
                pinnedSphereApps: settings.pinnedSphereApps,
                darkbloomAvailable: hasDarkbloom
            )
        )
    }

    private func performCommandWheelAction(_ action: CommandWheelActionID) {
        let settings = AppSettings.standard
        switch action {
        case .quickBar:
            ArrivalCueStore.shared.pulse(.quickBarInput)
            toggleQuickBar()
        case .newLocalChat:
            ArrivalCueStore.shared.pulse(.localChatComposer)
            openNewChat(mode: .llama)
        case .newCloudChat:
            let profile = settings.effectiveSecurityProfile
            guard profile.allowsAnyCloud else {
                let title = settings.offlineSessionEnforced
                    ? "Cloud Chat Off in Offline Session"
                    : "Cloud Chat Off in Local Only"
                let detail = settings.offlineSessionEnforced
                    ? "Turn off Offline Session to use cloud providers."
                    : "Switch Connections to Anon only or All modes below."
                CommandActionHUD.shared.show(symbol: "lock.laptopcomputer", tint: .orange, title: title, detail: detail)
                ArrivalCueStore.shared.pulse(.settingsConnections)
                showSettings(on: .general)
                return
            }
            ArrivalCueStore.shared.pulse(.cloudChatComposer)
            openNewChat(mode: profile == .anonCloud ? .v : .near)
        case .settings:
            ArrivalCueStore.shared.pulse(.settingsConnections)
            showSettings(on: .general)

        case .localModels:
            guard settings.isSphereVisible(.local) else { return }
            openLocalModels()
        case .localLibrary:
            guard settings.isSphereVisible(.local) else { return }
            ArrivalCueStore.shared.pulse(.libraryAddOrSearch)
            showLocalWorkspace(page: .library)
        case .localNotebooks:
            guard settings.isSphereVisible(.local) else { return }
            showLocalWorkspace(page: .notebooks)
        case .localVoiceNotes:
            guard settings.isSphereVisible(.local) else { return }
            ArrivalCueStore.shared.pulse(.voiceNoteRecord)
            showVoiceNotes()
        case .localMemory:
            guard settings.isSphereVisible(.local) else { return }
            showLocalWorkspace(page: .memoryProjects)

        case .cloudProviders:
            guard settings.isSphereVisible(.cloudAndCredits) else { return }
            ArrivalCueStore.shared.pulse(.cloudAndFundsOverview)
            showCloudAndFunds()
        case .connectedApps:
            ArrivalCueStore.shared.pulse(.connectedAppsPrimary)
            showAgents()
        case .togglePauseApps:
            settings.doorPaused.toggle()
            door.setPaused(settings.doorPaused)
            publishWidgetSnapshot()
            CommandActionHUD.shared.show(
                symbol: settings.doorPaused ? "pause.circle.fill" : "play.circle.fill",
                tint: settings.doorPaused ? .orange : .green,
                title: settings.doorPaused ? "External Apps Paused" : "External Apps Resumed",
                detail: settings.doorPaused
                    ? "New app requests blocked; Local chat stays ready."
                    : "External apps can route through Cloak again."
            )
        case .liveActivity:
            ArrivalCueStore.shared.pulse(.activityTimeline)
            showActivityDashboard()
        case .trustProofs:
            ArrivalCueStore.shared.pulse(.trustProofsVerify)
            showTrustProofs()

        case .privateWallet:
            guard settings.isSphereVisible(.privateFunds) else { return }
            showShieldedWallet()
        case .profileLocalOnly:
            applyWheelProfile(.localOnly, symbol: "lock.laptopcomputer", tint: .green,
                              title: "Local Only", detail: "Zero cloud traffic — offline Mac models only.")
        case .profileAnonOnly:
            applyWheelProfile(.anonCloud, symbol: "theatermasks", tint: .purple,
                              title: "Anon Only", detail: "Tor locked on — Anon Inference & Private Funds Wallet only.")
        case .profileAllModes:
            applyWheelProfile(.privateCloud, symbol: "globe", tint: .accentColor,
                              title: "All Modes", detail: "Local, NEAR AI, Boundless, Venice, Surplus & Anon Inference enabled.")
        case .scrubClipboard:
            scrubClipboardNow()

        case .workOverview:
            guard settings.isSphereVisible(.localWork) else { return }
            showLocalWork(tab: .overview)
        case .workApp(let slug):
            guard settings.isSphereVisible(.localWork) else { return }
            showLocalWork(tab: Self.workTab(forSlug: slug))

        case .regentsHome:
            guard settings.isSphereVisible(.regents) else { return }
            showRegents(slug: "gallery")
        case .regentsApp(let slug):
            guard settings.isSphereVisible(.regents) else { return }
            showRegents(slug: slug)
        }
    }

    private func applyWheelProfile(
        _ profile: SecurityProfile,
        symbol: String,
        tint: Color,
        title: String,
        detail: String
    ) {
        let settings = AppSettings.standard
        if profile != .localOnly && settings.offlineSessionEnforced {
            CommandActionHUD.shared.show(
                symbol: "lock.laptopcomputer", tint: .orange,
                title: "Offline Session Active",
                detail: "Turn off Offline Session in Settings to switch to \(title)."
            )
            return
        }
        settings.securityProfile = profile
        publishWidgetSnapshot()
        CommandActionHUD.shared.show(symbol: symbol, tint: tint, title: title, detail: detail)
    }

    private static func workTab(forSlug slug: String) -> LocalWorkTab {
        switch slug.lowercased() {
        case "darkbloom": .darkbloom
        case "antseed": .antseed
        case "malibu": .malibu
        case "gray", "gray.ai", "megaeth gray.ai": .gray
        case "taskmarket": .taskmarket
        case "visa": .visa
        case "poidh": .poidh
        case "imd": .imd
        case "arkhai", "arkhai scm": .arkhai
        case "bio": .bio
        case "yukon": .yukon
        case "pearl": .pearl
        default: .overview
        }
    }

    private func scrubClipboardNow() {
        let (cleaned, count) = ClipboardSecretGuard.scrubText(NSPasteboard.general.string(forType: .string) ?? "")
        if count > 0 {
            Clipboard.copy(cleaned)
            let msg = "Scrubbed \(count) secret\(count == 1 ? "" : "s") from clipboard."
            CommandActionHUD.shared.show(symbol: "checkmark.shield.fill", tint: .green, title: "Clipboard Scrubbed", detail: msg)
            Notifier.shared.post(id: "sh.regents.cloak.clipboard.scrubbed", title: msg, chat: nil, category: .security)
        } else {
            CommandActionHUD.shared.show(
                symbol: "checkmark.circle.fill",
                tint: .green,
                title: "Clipboard Clean",
                detail: "No API keys, tokens, or recovery phrases detected."
            )
            Notifier.shared.post(id: "sh.regents.cloak.clipboard.clean", title: "Clipboard clean — no secrets detected.", chat: nil, category: .security)
        }
    }
}
