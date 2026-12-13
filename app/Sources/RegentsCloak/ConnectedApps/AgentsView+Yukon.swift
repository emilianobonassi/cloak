import SwiftUI

extension AgentsView {
    func yukonRunnerSection(line: DoorLine) -> some View {
        Section("Yukon") {
            LabeledContent {
                Button("Open in Work") { AppDelegate.current?.showLocalWork(tab: .yukon) }
                    .accessibilityIdentifier("cloak.connectedApps.yukon.open")
            } label: {
                Text(verbatim: settings.yukonRunnerConfig.benchmark)
                    .fixedSize(horizontal: false, vertical: true)
                Text(verbatim: "Preferred agent · \(settings.yukonRunnerConfig.agentCLI) · Incognito \(line == .open && !settings.doorPaused ? "open" : "unavailable")")
                    .fixedSize(horizontal: false, vertical: true)
                Text("Browse challenges and review results. No scheduled runs.")
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}
