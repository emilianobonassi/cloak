import CloakChat
import CloakControl
import CloakSupervisor
import SwiftUI

/// Delineated, optional-first runtime packs section shared across Settings → Preferences and Status & Proofs.
struct OptionalRuntimePacksSection: View {
    let supervisor: Supervisor
    let settings: AppSettings
    @State private var trackedPackUpdateIDs: Set<Manifest.RuntimePackID> = []
    @State private var expandedGroups: Set<Manifest.RuntimePackID.PackGroup> = []
    @State private var manuallyToggledGroups: Set<Manifest.RuntimePackID.PackGroup> = []

    var body: some View {
        let allPacks = supervisor.manifest.runtimePacks
        if !allPacks.isEmpty {
            let profile = settings.effectiveSecurityProfile
            let packsBlocked = profile == .localOnly || settings.offlineSessionEnforced
            let torConnected = !(supervisor.torSocket ?? "").isEmpty
            let overview = RuntimePackPresentation.buildOverview(
                packs: allPacks,
                stateFor: { supervisor.runtimePacks.state(for: $0) },
                isEligible: { supervisor.runtimePacks.isPackEligibleOnThisMac($0) },
                torConnected: torConnected,
                torOnlyProfile: profile == .anonCloud,
                packNeedsTor: { supervisor.runtimePacks.packNeedsTorStart($0) }
            )
            let showVerifiedBanner = !trackedPackUpdateIDs.isEmpty
                && overview.activePacks.isEmpty
                && overview.failedPacks.isEmpty
                && overview.readyToUpdatePacks.isEmpty
                && overview.torOptInStalePacks.isEmpty
                && overview.waitingForTorPacks.isEmpty
                && trackedPackUpdateIDs.allSatisfy { supervisor.runtimePacks.state(for: $0).isReady }

            Section {
                Text("Cloak works in any combination of Local AI, Cloud, Work, and Private Money — install or update only the optional packs you use.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.vertical, 1)

                overviewBanner(
                    overview: overview,
                    packsBlocked: packsBlocked,
                    showVerifiedBanner: showVerifiedBanner
                )

                ForEach(overview.groups, id: \.group) { slice in
                    DisclosureGroup(isExpanded: binding(for: slice)) {
                        VStack(alignment: .leading, spacing: 10) {
                            ForEach(Array(slice.packs.enumerated()), id: \.element.id) { idx, pack in
                                if idx > 0 { Divider().opacity(0.45) }
                                packRow(pack: pack, packsBlocked: packsBlocked)
                            }
                        }
                        .padding(.top, 6)
                        .padding(.bottom, 2)
                    } label: {
                        groupHeader(slice: slice)
                    }
                }
            } header: {
                Text("Optional Runtime Packs")
            } footer: {
                HStack(spacing: 2) {
                    Text("All runtime packs are optional and verified against SHA-256 pins in Cloak’s Apple-notarized manifest.")
                    InfoButton("About Optional Runtime Packs", note: "Each download is checked against a SHA-256 pin in Cloak's Apple-notarized manifest. Private Money packs download over Tor so GitHub and your ISP don’t log Private Money opt-in.")
                }
            }
            .onAppear { syncAutoExpansion(overview: overview) }
            .onChange(of: allPacks.map { supervisor.runtimePacks.state(for: $0.id) }) { _, _ in
                syncTrackedAndExpansion(allPacks: allPacks, profile: profile, torConnected: torConnected)
            }
        }
    }

    private func binding(for slice: RuntimePackPresentation.GroupSlice) -> Binding<Bool> {
        Binding(
            get: { expandedGroups.contains(slice.group) },
            set: { next in
                manuallyToggledGroups.insert(slice.group)
                if next { expandedGroups.insert(slice.group) } else { expandedGroups.remove(slice.group) }
            }
        )
    }

    private func syncAutoExpansion(overview: RuntimePackPresentation.Overview) {
        for slice in overview.groups where !manuallyToggledGroups.contains(slice.group) {
            if slice.shouldAutoExpand { expandedGroups.insert(slice.group) } else { expandedGroups.remove(slice.group) }
        }
    }

    private func syncTrackedAndExpansion(allPacks: [Manifest.RuntimePack], profile: SecurityProfile, torConnected: Bool) {
        for pack in allPacks where supervisor.runtimePacks.state(for: pack.id).isBusy {
            trackedPackUpdateIDs.insert(pack.id)
        }
        let overview = RuntimePackPresentation.buildOverview(
            packs: allPacks,
            stateFor: { supervisor.runtimePacks.state(for: $0) },
            isEligible: { supervisor.runtimePacks.isPackEligibleOnThisMac($0) },
            torConnected: torConnected,
            torOnlyProfile: profile == .anonCloud,
            packNeedsTor: { supervisor.runtimePacks.packNeedsTorStart($0) }
        )
        syncAutoExpansion(overview: overview)
    }

    private func groupHeader(slice: RuntimePackPresentation.GroupSlice) -> some View {
        HStack(alignment: .center, spacing: 8) {
            Image(systemName: slice.group.symbol)
                .font(.callout)
                .foregroundStyle(.secondary)
                .frame(width: 18)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 1) {
                Text(slice.group.title).font(.callout.weight(.medium)).foregroundStyle(.primary)
                Text(slice.group.subtitle).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 8)
            groupBadge(slice: slice)
        }
        .padding(.vertical, 2)
    }

    @ViewBuilder
    private func groupBadge(slice: RuntimePackPresentation.GroupSlice) -> some View {
        if slice.activeCount > 0 {
            CalmStatusLabel("Updating", .working, truncatable: false)
        } else if slice.failedCount > 0 {
            CalmStatusLabel("\(slice.failedCount) failed", .attention, truncatable: false)
        } else if slice.waitingForTorCount > 0 {
            CalmStatusLabel("Waiting for Tor", .off, truncatable: false)
        } else if slice.staleCount > 0 {
            CalmStatusLabel("\(slice.staleCount) \(slice.staleCount == 1 ? "update" : "updates")", slice.group == .privateMoney ? .off : .attention, truncatable: false)
        } else if slice.installedCount > 0 {
            CalmStatusLabel("\(slice.installedCount) installed", .ready, truncatable: false)
        } else {
            CalmStatusLabel("Optional", .off, truncatable: false)
        }
    }

    @ViewBuilder
    private func overviewBanner(overview: RuntimePackPresentation.Overview, packsBlocked: Bool, showVerifiedBanner: Bool) -> some View {
        if !overview.activePacks.isEmpty {
            HStack(alignment: .center, spacing: 10) {
                ProgressView().controlSize(.small)
                VStack(alignment: .leading, spacing: 2) {
                    Text(overview.allBusyStartingTor
                         ? "Starting Tor for optional pack…"
                         : "Updating \(overview.activePacks.count) optional \(overview.activePacks.count == 1 ? "pack" : "packs")…")
                        .font(.callout.weight(.semibold))
                    Text("Verifying SHA-256 pins against this build’s notarized manifest.")
                        .font(.caption).foregroundStyle(.secondary)
                }
                Spacer(minLength: 8)
                Button("Cancel All") { for pack in overview.activePacks { supervisor.runtimePacks.cancel(pack.id) } }.controlSize(.small)
            }.padding(.vertical, 2)
        } else if !overview.failedPacks.isEmpty {
            HStack(alignment: .center, spacing: 10) {
                Label("\(overview.failedPacks.count) optional \(overview.failedPacks.count == 1 ? "pack" : "packs") couldn’t update", systemImage: "exclamationmark.triangle.fill")
                    .font(.callout.weight(.semibold)).foregroundStyle(.orange)
                Spacer(minLength: 8)
                Button("Retry Failed") {
                    for pack in overview.failedPacks {
                        trackedPackUpdateIDs.insert(pack.id)
                        supervisor.runtimePacks.startDownload(pack.id, allowTorAutoStart: true)
                    }
                }.buttonStyle(.cloakProminent).controlSize(.small).disabled(packsBlocked)
            }.padding(.vertical, 2)
        } else if !overview.readyToUpdatePacks.isEmpty {
            let totalBytes = overview.readyToUpdatePacks.reduce(Int64(0)) { $0 + Int64($1.archiveSize) }
            let sizeText = CloakByteFormat.string(totalBytes)
            HStack(alignment: .center, spacing: 10) {
                VStack(alignment: .leading, spacing: 2) {
                    let readyN = overview.readyToUpdatePacks.count
                    let torN = overview.torOptInStalePacks.count
                    let torNote = torN > 0 ? " (+ \(torN) over Tor)" : ""
                    let packWord = readyN == 1 ? "pack has an update" : "packs have updates"
                    Label(
                        "\(readyN) optional \(packWord)\(torNote)",
                        systemImage: "arrow.triangle.2.circlepath.circle.fill"
                    )
                        .font(.callout.weight(.semibold)).foregroundStyle(.orange)
                    Text("Update to match this build’s verified SHA-256 pins, or remove packs you don’t use.")
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 8)
                Button("Update All (\(sizeText))") {
                    for pack in overview.readyToUpdatePacks {
                        trackedPackUpdateIDs.insert(pack.id)
                        supervisor.runtimePacks.startDownload(pack.id, allowTorAutoStart: false)
                    }
                }
                .buttonStyle(.cloakProminent).controlSize(.small).disabled(packsBlocked)
                .tip(packsBlocked ? "Exit Local only / Offline Session to update runtime packs." : "Download and SHA-256 verify ready optional runtime packs.")
            }.padding(.vertical, 2)
        } else if !overview.torOptInStalePacks.isEmpty {
            HStack(alignment: .center, spacing: 10) {
                VStack(alignment: .leading, spacing: 2) {
                    Label("\(overview.torOptInStalePacks.count) Tor-protected optional \(overview.torOptInStalePacks.count == 1 ? "pack can update" : "packs can update")", systemImage: "lock.shield")
                        .font(.callout.weight(.medium)).foregroundStyle(.primary)
                    Text("Downloads over Tor when you choose Start Tor & Update below — or remove if you don’t use it.")
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 8)
            }.padding(.vertical, 2)
        } else if !overview.waitingForTorPacks.isEmpty {
            HStack(alignment: .center, spacing: 10) {
                VStack(alignment: .leading, spacing: 2) {
                    Label("Optional pack waiting for Tor", systemImage: "lock.shield")
                        .font(.callout.weight(.medium)).foregroundStyle(.primary)
                    Text("Use Start Tor & Update below to fetch over Tor, or remove if unused.")
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 8)
            }.padding(.vertical, 2)
        } else if showVerifiedBanner {
            HStack(alignment: .center, spacing: 10) {
                Label("Optional packs verified & up to date (SHA-256 matched)", systemImage: "checkmark.seal.fill")
                    .font(.callout.weight(.semibold)).foregroundStyle(.green)
                Spacer(minLength: 8)
                Button("Dismiss") { trackedPackUpdateIDs.removeAll() }.controlSize(.small)
            }.padding(.vertical, 2)
        }
    }

    private func packRow(pack: Manifest.RuntimePack, packsBlocked: Bool) -> some View {
        let st = supervisor.runtimePacks.state(for: pack.id)
        let eligible = supervisor.runtimePacks.isPackEligibleOnThisMac(pack.id)
        let viaTor = supervisor.runtimePacks.isDownloadingOverTor(pack.id)
        let onDisk = supervisor.runtimePacks.hasInstalledFilesOnDisk(pack.id)
        let vmRunning = pack.id == .linuxVM && supervisor.phase != .paused && supervisor.phase != .ready
        let sizeText = CloakByteFormat.string(pack.archiveSize)
        let needsTorStart = supervisor.runtimePacks.packNeedsTorStart(pack.id)
        let blockedTip = "Exit Local only or Offline Session above to download or update optional packs."

        return VStack(alignment: .leading, spacing: 5) {
            HStack(alignment: .center, spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 6) {
                        Text(pack.title).font(.callout.weight(.medium))
                        Text("·").font(.caption).foregroundStyle(.tertiary).accessibilityHidden(true)
                        RuntimePackStatusPill(state: st, isOptionalTorPack: pack.id.isFundsPack, viaTor: viaTor, verifiedLabel: true)
                        if case .installed(let bytes) = st {
                            Text("· \(CloakByteFormat.string(bytes))").font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                        } else if case .stalePin(let bytes) = st {
                            Text("· \(CloakByteFormat.string(bytes))").font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                        }
                    }
                    Text(pack.summary).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 8)
                packActions(
                    pack: pack, state: st, eligible: eligible, packsBlocked: packsBlocked,
                    needsTorStart: needsTorStart, onDisk: onDisk, vmRunning: vmRunning, sizeText: sizeText, blockedTip: blockedTip
                )
            }
            RuntimePackStateDetail(
                state: st,
                subject: pack.title,
                progressLabel: viaTor ? "Downloading \(pack.title) over Tor" : "Downloading \(pack.title)",
                viaTor: viaTor,
                staleNote: pack.id.isFundsPack
                    ? "Installed files match an earlier release. Start Tor & Update to refresh over Tor, or Remove if you don’t use Private Funds."
                    : "Installed files match an earlier Cloak release. Update to match this build’s verified SHA-256 pin, or Remove if unused.",
                verifiedNote: trackedPackUpdateIDs.contains(pack.id) ? "SHA-256 verified and installed." : nil
            )
            DownloadSourceLink(url: pack.archiveURL)
        }
    }

    @ViewBuilder
    private func packActions(
        pack: Manifest.RuntimePack,
        state: RuntimePackManager.PackState,
        eligible: Bool,
        packsBlocked: Bool,
        needsTorStart: Bool,
        onDisk: Bool,
        vmRunning: Bool,
        sizeText: String,
        blockedTip: String
    ) -> some View {
        HStack(spacing: 6) {
            switch state {
            case .bundled:
                EmptyView()
            case .installed:
                removeButton(pack: pack, vmRunning: vmRunning)
            case .startingTor, .downloading, .extracting:
                Button("Cancel") { supervisor.runtimePacks.cancel(pack.id) }.controlSize(.small)
            case .stalePin, .waitingForTor:
                let isUpdate = state.isStale || onDisk
                let label = needsTorStart
                    ? (isUpdate ? "Start Tor & Update" : "Start Tor & Download")
                    : (isUpdate ? "Update \(sizeText)" : "Download \(sizeText)")
                Button(label) { triggerPackInstall(pack: pack) }
                    .buttonStyle(.cloakProminent).controlSize(.small)
                    .disabled(packsBlocked || !eligible)
                    .tip(actionTip(pack: pack, eligible: eligible, packsBlocked: packsBlocked, needsTorStart: needsTorStart, blockedTip: blockedTip))
                if onDisk { removeButton(pack: pack, vmRunning: vmRunning) }
            case .notInstalled:
                let label = needsTorStart ? "Start Tor & Download \(sizeText)" : "Download \(sizeText)"
                Button(label) { triggerPackInstall(pack: pack) }
                    .controlSize(.small)
                    .disabled(packsBlocked || !eligible)
                    .tip(actionTip(pack: pack, eligible: eligible, packsBlocked: packsBlocked, needsTorStart: needsTorStart, blockedTip: blockedTip))
            case .failed:
                let label = needsTorStart ? "Start Tor & Retry" : "Retry \(sizeText)"
                Button(label) { triggerPackInstall(pack: pack) }
                    .controlSize(.small)
                    .disabled(packsBlocked || !eligible)
                    .tip(actionTip(pack: pack, eligible: eligible, packsBlocked: packsBlocked, needsTorStart: needsTorStart, blockedTip: blockedTip))
                if onDisk { removeButton(pack: pack, vmRunning: vmRunning) }
            }
        }.fixedSize()
    }

    private func removeButton(pack: Manifest.RuntimePack, vmRunning: Bool) -> some View {
        Button("Remove") {
            trackedPackUpdateIDs.remove(pack.id)
            supervisor.runtimePacks.remove(pack.id)
        }
        .controlSize(.small)
        .disabled(vmRunning)
        .tip(vmRunning ? "Stop Cloak before removing the Linux sandbox runtime." : "Remove this optional pack from disk.")
    }

    private func triggerPackInstall(pack: Manifest.RuntimePack) {
        trackedPackUpdateIDs.insert(pack.id)
        supervisor.runtimePacks.startDownload(pack.id, allowTorAutoStart: true)
    }

    private func actionTip(pack: Manifest.RuntimePack, eligible: Bool, packsBlocked: Bool, needsTorStart: Bool, blockedTip: String) -> String {
        if !eligible { return "Requires Apple Silicon and macOS 26.2 or later." }
        if packsBlocked { return blockedTip }
        if pack.id.isFundsPack { return "Starts Tor automatically and downloads \(pack.title) over Tor so GitHub and your ISP don’t log Private Money opt-in." }
        if needsTorStart { return "Starts Tor and downloads \(pack.title) over Tor under Anon only." }
        return "Download and SHA-256 verify \(pack.title)."
    }
}
