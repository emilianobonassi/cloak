import CloakChat
import SwiftUI

typealias IMDConnection = WorkReadConnection

extension WorkReadConnection {
    @MainActor var statusPill: StatusPill {
        switch self {
        case .tor: StatusPill("Tor", .working)
        case .direct: StatusPill("Direct HTTPS", .working)
        default: StatusPill("Reads paused", .attention)
        }
    }
}

struct WorkBlockedBanner: View {
    let offline: Bool
    let disallowed: Bool
    let message: String
    var compact: Bool = false

    var body: some View {
        let layout = compact ? AnyLayout(VStackLayout(alignment: .leading, spacing: 6)) : AnyLayout(HStackLayout(spacing: 8))
        layout {
            Label(message, systemImage: "network.slash")
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            if !compact { Spacer(minLength: 8) }
            TMFlowLayout(spacing: 8) {
                if disallowed {
                    Button("Open Settings…") { AppDelegate.current?.showSettings(on: .general) }.controlSize(.small).fixedSize()
                }
                if offline {
                    Button("Open Local Models…") { AppDelegate.current?.openLocalModels() }.controlSize(.small).fixedSize()
                }
            }
        }
    }
}
