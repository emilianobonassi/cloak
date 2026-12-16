import SwiftUI

extension AgentsView {
    func yukonRunnerSection(line: DoorLine) -> some View {
        let status: String = {
            if settings.offlineSessionEnforced { return "paused (Offline Session)" }
            if settings.effectiveSecurityProfile != .privateCloud { return "paused (needs All modes)" }
            if line != .open || settings.doorPaused { return "unavailable" }
            if !settings.spendGuardEnabled { return "open · set daily spend cap" }
            if !settings.doorBlockSecrets { return "open · turn on Private Data Mask" }
            return "ready"
        }()
        return Section("Yukon") {
            LabeledContent {
                Button("Open in Work") { AppDelegate.current?.showLocalWork(tab: .yukon) }
                    .accessibilityIdentifier("cloak.connectedApps.yukon.open")
            } label: {
                Text(verbatim: settings.yukonRunnerConfig.benchmark)
                    .fixedSize(horizontal: false, vertical: true)
                Text(verbatim: "Preferred agent · \(settings.yukonRunnerConfig.agentCLI) · Incognito \(status)")
                    .fixedSize(horizontal: false, vertical: true)
                Text("Browse challenges, inspect checkouts, and review frozen plans. No Yukon account needed to browse or scan.")
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}
