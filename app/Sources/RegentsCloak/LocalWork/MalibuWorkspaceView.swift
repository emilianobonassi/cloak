import CloakChat
import CloakControl
import SwiftUI

struct MalibuWorkspaceView: View {
    let settings: AppSettings
    @Bindable var store: MalibuStore
    let isVisible: Bool
    let onExternalURL: (URL) -> Void
    let onOpenCloudSettings: () -> Void

    @State private var inviteInput = ""
    @State private var inviteFeedback: String?
    @State private var visibleModels = 20
    @State private var showScriptPreview = false
    @State private var confirmDryRunScript = false
    @State private var confirmExecuteScript = false
    @State private var shareArtifact: CloakShareArtifact?
    @ScaledMetric(relativeTo: .caption) private var disclosureLabelWidth: CGFloat = 124
    @ScaledMetric(relativeTo: .caption) private var logBoxHeight: CGFloat = 160

    private static let msFormatter: FloatingPointFormatStyle<Double> = .number.precision(.fractionLength(0))
    private static let oneDecimalFormatter: FloatingPointFormatStyle<Double> = .number.precision(.fractionLength(1))
    private static func shortSHA(_ hex: String) -> String {
        let t = hex.trimmingCharacters(in: .whitespacesAndNewlines)
        return t.count > 16 ? "\(t.prefix(8))…\(t.suffix(8))" : (t.isEmpty ? "unknown" : t)
    }

    var body: some View {
        let allowed = store.canUseNetwork(settings: settings)
        let blockMessage = store.blockMessage(settings: settings)

        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                headerCard(allowed: allowed)

                if let blockMessage {
                    WorkBlockedBanner(
                        offline: settings.offlineSessionEnforced,
                        disallowed: !settings.effectiveSecurityProfile.allowsCloudIntegrations,
                        message: blockMessage
                    )
                    .padding(12)
                    .background(.quaternary.opacity(0.45), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                }

                disclosuresCard
                poolTelemetryCard(allowed: allowed)
                hostWorkbenchCard(allowed: allowed)
                verifiedInstallerCard(allowed: allowed)
            }
            .padding(20)
            .frame(maxWidth: 960, alignment: .leading).frame(maxWidth: .infinity)
        }
        .textSelection(.enabled)
        .task(id: "\(isVisible)|\(settings.effectiveSecurityProfile.rawValue)|\(settings.offlineSessionEnforced)") {
            await store.refreshKeychainPresence()
            await store.refreshLocalHostProbe()
            if isVisible && store.canUseNetwork(settings: settings) {
                store.refreshPublicTelemetry(settings: settings)
            } else if !store.canUseNetwork(settings: settings) {
                store.clearForPostureChange()
            }
        }
        .confirmationDialog(
            "Run Verified Dry-Run Preview?",
            isPresented: $confirmDryRunScript,
            titleVisibility: .visible
        ) {
            Button("Run --dry-run") {
                Task { await store.runVerifiedDryRun(settings: settings) }
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            if let script = store.stagedScript {
                Text(verbatim: "Running --dry-run executes the inspected script (\(Self.shortSHA(script.sha256Hex))) via verified stdin on your Mac. Review the script preview above before proceeding.")
            }
        }
        .confirmationDialog(
            store.stagedScript?.kind.title ?? "Run Verified Malibu Script",
            isPresented: $confirmExecuteScript,
            titleVisibility: .visible
        ) {
            Button("Run Verified Script", role: .destructive) {
                Task { await store.executeVerifiedStagedScript(settings: settings) }
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            if let script = store.stagedScript {
                let inviteNote = (script.kind == .install && store.hasInviteKey)
                    ? " Your saved Keychain invite will be passed via an ephemeral 0600 MACPROVIDER_REFERRAL_CODE_FILE and zeroized immediately on exit."
                    : ""
                Text(verbatim: "Cloak will re-verify SHA-256 \(Self.shortSHA(script.sha256Hex)) via O_NOFOLLOW and pipe those exact verified bytes to /bin/bash -s under a stripped environment.\(inviteNote)")
            }
        }
        .sheet(item: $shareArtifact) { artifact in
            CloakShareSheet(artifact: artifact) { shareArtifact = nil }
        }
    }

    // MARK: - Header

    private func headerCard(allowed: Bool) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            AdaptiveSplitRow(trailingWrap: .trailing) {
                HStack(spacing: 10) {
                    Image(systemName: "water.waves")
                        .font(.system(size: 18, weight: .semibold))
                        .foregroundStyle(store.hostDaemonRunning ? Color.green : Color.accentColor)
                        .frame(width: 34, height: 34)
                        .background((store.hostDaemonRunning ? Color.green : Color.accentColor).opacity(0.12), in: RoundedRectangle(cornerRadius: 9, style: .continuous))
                    VStack(alignment: .leading, spacing: 2) {
                        TMFlowLayout(spacing: 6) {
                            Text("Malibu").font(.title2.bold())
                            if store.hostDaemonRunning { StatusPill("Host running", .ready, truncatable: false) }
                            else if let badge = AppPostureSupport.privateCloudOnly.badge(for: settings.effectiveSecurityProfile, offline: settings.offlineSessionEnforced) {
                                StatusPill(badge.title, badge.tone, truncatable: false)
                            }
                            if store.rateLimitGate.retryAfter != nil {
                                TimelineView(.periodic(from: .now, by: 1)) { ctx in
                                    if store.rateLimitGate.isLimited(at: ctx.date) {
                                        StatusPill("429 backoff (\(store.rateLimitGate.remainingSeconds(at: ctx.date).formatted())s)", .attention, truncatable: false)
                                    }
                                }
                            }
                        }
                        Text("Apple Silicon MLX provider network (Work host) & OpenAI-compatible client pool (1M free tokens/day on GLM 5.3 Flash Uncensored).")
                            .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                }
            } trailing: {
                TMFlowLayout(spacing: 8) {
                    Button { store.refreshPublicTelemetry(settings: settings) } label: { Label(store.isRefreshing ? "Refreshing…" : "Refresh", systemImage: "arrow.clockwise") }
                        .controlSize(.small).fixedSize().disabled(!allowed || store.isRefreshing)
                    Button { onOpenCloudSettings() } label: { Label(store.hasApiKey ? "Cloud API Ready" : "Set Up Cloud API", systemImage: "cloud") }
                        .controlSize(.small).buttonStyle(.borderedProminent).fixedSize()
                    Button { onExternalURL(MalibuEndpoints.hostPortalURL) } label: { Label("malibu.tech/host", systemImage: "arrow.up.right").environment(\.layoutDirection, .leftToRight) }
                        .controlSize(.small).fixedSize()
                    if store.hostDaemonRunning || store.status != nil {
                        CloakShareTriggerButton(title: "Share Film") {
                            let hostCount = store.status?.pool.ready ?? 0
                            let modelName = store.status?.models.first?.id ?? "Apple Silicon MLX Host"
                            shareArtifact = .idleEarnings(
                                network: "Malibu",
                                modelName: modelName,
                                tokensServed: 0,
                                requestsServed: hostCount,
                                uptimeLabel: store.hostDaemonRunning ? "Host running" : "\(hostCount) ready hosts",
                                throughputTPS: nil,
                                earnedUSDFormatted: nil
                            )
                        }
                    }
                }
            }
        }
    }

    // MARK: - Honest Disclosures (Primitive S4)

    private var disclosuresCard: some View {
        VStack(alignment: .leading, spacing: 8) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                Label("Protocol & Economics Honesty", systemImage: "checkmark.shield").font(.headline)
            } trailing: {
                Button("Read skill.md") { onExternalURL(MalibuEndpoints.skillDocsURL) }.buttonStyle(.link).font(.caption).fixedSize()
            }

            disclosureRow(label: "Weight Hashes", value: store.disclosures.weightHashStatus, tone: .secondary)
            disclosureRow(label: "Compute Integrity", value: store.disclosures.computeIntegrityStatus, tone: .orange)
            disclosureRow(label: "Plaintext Boundary", value: store.disclosures.relayBlindStatus, tone: .orange)
            disclosureRow(label: "App Attest", value: store.disclosures.attestationBoundaryNote, tone: .secondary)
            disclosureRow(label: "USDC (Base)", value: store.disclosures.usdcEarningsNotice, tone: .secondary)
            disclosureRow(label: "MALIBU Points", value: store.disclosures.malibuPointsNotice, tone: .secondary)
        }
        .padding(14)
        .background(.background.secondary, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    }

    private func disclosureRow(label: String, value: String, tone: Color) -> some View {
        let heading = Text(verbatim: label).font(.caption.weight(.semibold)).foregroundStyle(.secondary)
        let body = Text(verbatim: value).font(.caption).foregroundStyle(tone).fixedSize(horizontal: false, vertical: true)
        return ViewThatFits(in: .horizontal) {
            HStack(alignment: .top, spacing: 8) {
                heading.frame(width: min(disclosureLabelWidth, 180), alignment: .leading)
                body.frame(minWidth: 160, maxWidth: .infinity, alignment: .leading)
            }
            VStack(alignment: .leading, spacing: 2) {
                heading
                body
            }
        }
    }

    // MARK: - Live Pool Telemetry

    private func poolTelemetryCard(allowed: Bool) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                Label("Live Network Pool (api.malibu.tech)", systemImage: "waveform.path.ecg").font(.headline)
            } trailing: {
                if let updated = store.lastUpdated {
                    let sameDay = Calendar.current.isDateInToday(updated)
                    Text(verbatim: "Updated \(updated.formatted(date: sameDay ? .omitted : .abbreviated, time: .shortened))")
                        .font(.caption).monospacedDigit().foregroundStyle(.secondary).fixedSize()
                }
            }

            if let err = store.networkError {
                Text(verbatim: err).font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
            }

            if let status = store.status {
                let rawState = status.status.trimmingCharacters(in: .whitespacesAndNewlines), poolState = rawState.isEmpty ? "Unknown" : rawState
                TMFlowLayout(spacing: 10) {
                    metricChip(title: "Pool", value: status.degraded ? "\(poolState) (degraded)" : poolState)
                    metricChip(title: "Ready Hosts", value: "\(status.pool.ready.formatted())/\(status.pool.totalProviders.formatted())")
                    metricChip(title: "Busy", value: status.pool.busy.formatted())
                    metricChip(title: "Degraded", value: status.pool.degraded.formatted())
                }

                if status.models.isEmpty {
                    Text("No models reported in this pool snapshot.").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                } else {
                    VStack(alignment: .leading, spacing: 8) {
                        ForEach(status.models.prefix(visibleModels)) { model in
                            modelTelemetryRow(model: model, stats: store.statsByModel[model.id])
                        }
                        PagedListFooter(total: status.models.count, visible: $visibleModels, step: 20, noun: "models")
                    }
                }
            } else if allowed {
                Text(store.isRefreshing ? "Loading live pool capacity from api.malibu.tech…" : "Press Refresh to inspect live Malibu pool capacity and 24h latency stats.")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(14)
        .background(.background.secondary, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    }

    private func metricChip(title: String, value: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(verbatim: title)
                .font(.caption2)
                .foregroundStyle(.secondary)
            Text(verbatim: value)
                .font(.callout.weight(.semibold).monospacedDigit())
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .background(.quaternary.opacity(0.45), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
    }

    private func modelTelemetryRow(model: MalibuStatusModel, stats: MalibuModelStatRow?) -> some View {
        let rawID = model.id.trimmingCharacters(in: .whitespacesAndNewlines), displayID = rawID.isEmpty ? "Unknown model" : rawID
        let total = max(0, model.totalSlots), free = min(max(0, model.slotsFree), total)
        let ready = max(0, model.readyProviderCount), providers = max(0, model.providerCount)
        return VStack(alignment: .leading, spacing: 4) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                Text(verbatim: displayID).font(.callout.monospaced().weight(.medium)).lineLimit(1).truncationMode(.middle)
                    .frame(minWidth: 0, alignment: .leading).environment(\.layoutDirection, .leftToRight).help(displayID)
            } trailing: {
                StatusPill(model.available ? "\(free.formatted())/\(total.formatted()) \(total == 1 ? "slot" : "slots") free" : "Unavailable", model.available ? .ready : .attention, truncatable: false)
            }
            TMFlowLayout(spacing: 12, lineSpacing: 4) {
                Text(verbatim: "Hosts: \(ready.formatted())/\(providers.formatted())")
                if let ctx = model.maxContextTokens, ctx > 0 { Text(verbatim: "Ctx: \(ctx.formatted())") }
                if let ttft = stats?.ttftP50Ms, ttft.isFinite, ttft >= 0 { Text(verbatim: "TTFT p50: \(ttft.formatted(Self.msFormatter)) ms") }
                if let tok = stats?.decodeTokPerSP50, tok.isFinite, tok >= 0 { Text(verbatim: "\(tok.formatted(Self.oneDecimalFormatter)) tok/s") }
                if let up = stats?.uptime24hPct, up.isFinite { Text(verbatim: "24h uptime: \(min(max(up, 0), 100).formatted(Self.oneDecimalFormatter))%") }
            }
            .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
        }
        .padding(10)
        .background(.background, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
    }

    // MARK: - Apple Silicon Host Workbench & Keychain Invite

    private func hostWorkbenchCard(allowed: Bool) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            AdaptiveSplitRow(spacing: 8, verticalSpacing: 4) {
                Label("Apple Silicon Provider Host", systemImage: "desktopcomputer").font(.headline)
            } trailing: {
                if let version = store.cliVersion?.split(whereSeparator: \.isNewline).map({ $0.trimmingCharacters(in: .whitespacesAndNewlines) }).first(where: { !$0.isEmpty }) {
                    Text(verbatim: version).font(.caption.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                        .frame(minWidth: 0).environment(\.layoutDirection, .leftToRight).help(version)
                }
            }

            TMFlowLayout(spacing: 10) {
                metricChip(title: "CLI Binary", value: store.localProbe.codesignStatus.shortLabel)
                metricChip(title: "Control Socket", value: store.localProbe.controlSocketPresent ? "Owner 0600 Ready" : "Inactive")
                metricChip(title: "LaunchAgent", value: store.localProbe.launchAgentInstalled ? "Present" : "Not installed")
                metricChip(title: "Config YAML", value: store.localProbe.configInstalled ? "Present" : "Not configured")
                metricChip(title: "Provider Invite", value: store.hasInviteKey ? "Saved in Keychain" : "Not saved")
            }

            if case .rejected(let candidatePath, let reason) = store.localProbe.codesignStatus {
                Text(verbatim: "Refused unverified binary at \(candidatePath): \(reason). Cloak requires Apple Developer ID + Hardened Runtime signing for macprovider-cli.")
                    .font(.caption)
                    .foregroundStyle(.orange)
                    .fixedSize(horizontal: false, vertical: true)
            }

            // Keychain-only invite key storage — never echoes stored key!
            VStack(alignment: .leading, spacing: 6) {
                Text("Provider Invite Key (macOS Keychain Only)")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                AdaptiveSplitRow(spacing: 8, verticalSpacing: 6, trailingWrap: .flow) {
                    SecureField("Paste malibu.tech/j#/MAL1-… or MAL1-… key", text: $inviteInput)
                        .textFieldStyle(.roundedBorder).frame(minWidth: 160).environment(\.layoutDirection, .leftToRight)
                } trailing: {
                    TMFlowLayout(spacing: 8) {
                        Button("Save to Keychain") {
                            let raw = inviteInput
                            inviteInput = ""
                            Task {
                                switch await store.saveInviteKey(raw) {
                                case .success: inviteFeedback = "Invite saved to macOS Keychain (never logged or echoed)."
                                case .failure(let err): inviteFeedback = err.localizedDescription
                                }
                            }
                        }
                        .controlSize(.small).fixedSize().disabled(inviteInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                        if store.hasInviteKey {
                            Button("Remove", role: .destructive) {
                                Task {
                                    await store.removeInviteKey()
                                    inviteFeedback = "Removed invite key from macOS Keychain."
                                }
                            }.controlSize(.small).fixedSize()
                        }
                    }
                }
                if let inviteFeedback {
                    Text(verbatim: inviteFeedback).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                } else if store.hasInviteKey {
                    Text("Saved in macOS Keychain. When you run the verified installer below, Cloak hands it off via an ephemeral 0600 MACPROVIDER_REFERRAL_CODE_FILE and zeroizes it immediately on exit.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            // Read-only argv-only CLI diagnostic buttons (zero shell interpolation)
            VStack(alignment: .leading, spacing: 6) {
                Text("Read-Only Host Diagnostics (Direct Argv · No Shell)")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                TMFlowLayout(spacing: 6) {
                    ForEach(MalibuCLIAction.allCases) { action in
                        Button(action.title) {
                            Task { await store.runReadOnlyCLI(action, settings: settings) }
                        }
                        .controlSize(.small)
                        .disabled(store.isRunningCLI || store.localProbe.cliPath == nil || (!action.isOfflineSafe && !allowed))
                    }
                }

                if !store.lastCLIOutput.isEmpty {
                    VStack(alignment: .leading, spacing: 4) {
                        HStack {
                            Text(verbatim: store.lastCLIAction?.title ?? "Command Output")
                                .font(.caption.weight(.semibold))
                            if let code = store.lastCLIExitCode {
                                StatusPill("exit \(code)", code == 0 ? .ready : .attention)
                            }
                            Spacer()
                        }
                        ScrollView([.vertical, .horizontal]) {
                            Text(verbatim: store.lastCLIOutput).font(.system(.caption, design: .monospaced)).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .scrollIndicators(.visible).environment(\.layoutDirection, .leftToRight)
                        .frame(maxHeight: min(logBoxHeight, 320)).padding(8)
                        .background(.background, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                    }
                }
            }
        }
        .padding(14)
        .background(.background.secondary, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    }

    // MARK: - Verified Script Installer Envelope (Primitive S3 — Zero `curl | bash`)

    private func verifiedInstallerCard(allowed: Bool) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Label("Verified Script Installer (No curl | bash)", systemImage: "lock.doc")
                .font(.headline)
            Text("Cloak fetches scripts once to an owner-only 0600 file, computes SHA-256, and runs parse-only bash -n (zero execution during inspect). Dry-run and execution both require your explicit approval and pipe verified in-memory bytes via bash -s.")
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)

            TMFlowLayout(spacing: 8) {
                Button(store.isStagingScript ? "Fetching & Checking Syntax…" : "Fetch & Inspect install.sh") {
                    Task { await store.stageAndInspectScript(.install, settings: settings) }
                }
                .controlSize(.small)
                .disabled(!allowed || store.isStagingScript || store.isRunningDryRun || store.isExecutingScript)

                Button("Fetch & Inspect uninstall.sh") {
                    Task { await store.stageAndInspectScript(.uninstall, settings: settings) }
                }
                .controlSize(.small)
                .disabled(!allowed || store.isStagingScript || store.isRunningDryRun || store.isExecutingScript)

                if store.stagedScript != nil {
                    Button("Discard Staged File") {
                        store.discardStagedScript()
                    }
                    .controlSize(.small)
                    .disabled(store.isRunningDryRun || store.isExecutingScript)
                }
            }

            if let classification = store.lastInstallClassification {
                VStack(alignment: .leading, spacing: 4) {
                    TMFlowLayout(spacing: 6) {
                        StatusPill("exit \(classification.exitCode) · \(classification.category.replacingOccurrences(of: "_", with: " ").capitalized)", .attention)
                        if classification.retryable { StatusPill("Retryable", .ready) }
                    }
                    Text(verbatim: classification.userMessage)
                        .font(.caption.weight(.medium))
                        .fixedSize(horizontal: false, vertical: true)
                    if let next = classification.nextAction {
                        Text(verbatim: next)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .padding(10)
                .background(.orange.opacity(0.08), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
            } else if let msg = store.installerMessage {
                Text(verbatim: msg)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if let script = store.stagedScript {
                VStack(alignment: .leading, spacing: 8) {
                    let bytes = max(0, script.byteCount), sha = script.sha256Hex.trimmingCharacters(in: .whitespacesAndNewlines)
                    AdaptiveSplitRow(spacing: 8, verticalSpacing: 4, trailingWrap: .flow) {
                        TMFlowLayout(spacing: 6) {
                            Text(verbatim: script.kind.title).font(.callout.weight(.semibold))
                            StatusPill(script.syntaxCheckPassed ? "bash -n passed" : "bash -n failed", script.syntaxCheckPassed ? .ready : .attention, truncatable: false)
                        }
                    } trailing: {
                        Text(verbatim: bytes == 1 ? "1 byte" : "\(bytes.formatted()) bytes").font(.caption.monospacedDigit()).foregroundStyle(.secondary).fixedSize()
                    }
                    HStack(spacing: 6) {
                        Text(verbatim: "SHA-256: \(sha.isEmpty ? "Unknown" : sha)").font(.system(.caption2, design: .monospaced)).foregroundStyle(.secondary)
                            .lineLimit(1).truncationMode(.middle).frame(minWidth: 0, alignment: .leading).environment(\.layoutDirection, .leftToRight).help(sha)
                        if !sha.isEmpty { CopyButton("Copy SHA-256", text: sha) }
                    }

                    if let dryRun = script.dryRunOutput {
                        Text("Dry-Run Output:").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                        ScrollView([.vertical, .horizontal]) {
                            Text(verbatim: dryRun).font(.system(.caption, design: .monospaced)).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .scrollIndicators(.visible).environment(\.layoutDirection, .leftToRight)
                        .frame(maxHeight: min(logBoxHeight * 0.85, 280)).padding(8)
                        .background(.background, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                    } else {
                        Text("Script has NOT been executed yet (bash -n is parse-only). Review the preview and SHA-256, then optionally approve --dry-run or full execution.")
                            .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }

                    DisclosureGroup("Inspect Script Preview (first 40 lines)", isExpanded: $showScriptPreview) {
                        ScrollView([.vertical, .horizontal]) {
                            Text(verbatim: script.previewLines).font(.system(.caption2, design: .monospaced)).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .scrollIndicators(.visible).environment(\.layoutDirection, .leftToRight)
                        .frame(maxHeight: min(logBoxHeight, 320)).padding(8)
                        .background(.background, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                    }
                    .font(.caption)

                    TMFlowLayout(spacing: 8) {
                        Button(store.isRunningDryRun ? "Running Dry-Run…" : "Run --dry-run Preview…") {
                            confirmDryRunScript = true
                        }
                        .controlSize(.small)
                        .disabled(!allowed || !script.canExecuteVerified || store.isRunningDryRun || store.isExecutingScript)

                        Button(store.isExecutingScript ? "Running Verified Script…" : "Approve & Run Verified \(script.kind.stagedFilename)") {
                            confirmExecuteScript = true
                        }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.small)
                        .disabled(!allowed || !script.canExecuteVerified || store.isRunningDryRun || store.isExecutingScript)
                    }
                }
                .padding(12)
                .background(.quaternary.opacity(0.35), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
        }
        .padding(14)
        .background(.background.secondary, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    }
}
