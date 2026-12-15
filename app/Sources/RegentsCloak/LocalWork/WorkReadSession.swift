import CloakChat
import SwiftUI

typealias IMDConnection = WorkReadConnection

extension WorkReadConnection {
    @MainActor var statusPill: CalmStatusLabel {
        switch self {
        case .tor: CalmStatusLabel("Tor", .working)
        case .direct: CalmStatusLabel("Direct HTTPS", .working)
        default: CalmStatusLabel("Reads paused", .attention)
        }
    }
}

struct WorkBlockedBanner: View {
    let offline: Bool
    let disallowed: Bool
    let message: String
    var compact: Bool = false

    var body: some View {
        let label = Label { Text(verbatim: message) } icon: { Image(systemName: "network.slash") }
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
        let actions = TMFlowLayout(spacing: 8) {
            if disallowed {
                Button("Open Settings…") { AppDelegate.current?.showSettings(on: .general) }.controlSize(.small).fixedSize()
            }
            if offline {
                Button("Open Local Models…") { AppDelegate.current?.openLocalModels() }.controlSize(.small).fixedSize()
            }
        }
        if compact {
            VStack(alignment: .leading, spacing: 6) { label; actions }
        } else {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, trailingWrap: .flow) { label } trailing: { actions }
        }
    }
}
