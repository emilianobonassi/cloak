import CloakChat
import CloakControl
import CloakDoor
import CloakSupervisor
import SwiftUI

/// Cloak's runtime status pane inside Settings (`Settings → General → Status & Proofs`).
struct DetailsView: View {
    let supervisor: Supervisor; let download: ModelDownload; let near: NearMode
    let door: Door; let payer: Payer; let settings: AppSettings; var isVisible: Bool = true; let showTour: () -> Void
    @Environment(\.cloakPaneActive) private var isPaneActive
    @State private var memory: Memory?
    @State private var verification: ReleaseVerification?
    @State private var recentCrash: DiagnosticReport.CrashInfo?
    @State private var showingDiagnostics = false; @State private var showingTrustProofs = false
    @State private var showVerifySteps = false; @State private var technical = false
    @State private var confirmExternalURL: URL?

    var body: some View {
        let status = supervisor.status
        Form {
            if download.state != .installed { DownloadSection(download: download) }
            if let crash = recentCrash {
                Section {
                    ActionRow(title: "Crash Report", subtitle: "Saved on this Mac on \(crash.date.formatted(date: .abbreviated, time: .shortened)). Cloak never sends it; you can copy a safe version.", symbol: "exclamationmark.triangle.fill", symbolTint: .orange) {
                        CalmStatusLabel(crash.processName, .attention, truncatable: false)
                        Button("View Report…") { showingDiagnostics = true }.controlSize(.small)
                    }
                }
            }

            Section {
                LabeledContent("Release", value: status.release)
                LabeledContent("Rewriter") {
                    HStack(spacing: 6) { Text(status.model.label); if supervisor.resting { CalmStatusLabel("Unloaded", .off, sep: true) } }
                }
                LabeledContent("Memory") {
                    switch memory.map(\.total) {
                    case .some(let total?): Text(Memory.text(total))
                    case .some(nil): CalmStatusLabel("Unknown", .off)
                    case nil: CalmStatusLabel("Measuring", .working)
                    }
                }
                LabeledContent("Last check") { lastCheck(status.check) }
                LabeledContent("Trust & Proofs") {
                    Button { showingTrustProofs = true } label: { Label("Open…", systemImage: "checkmark.shield") }
                        .buttonStyle(.cloakProminent).controlSize(.small)
                }
                LabeledContent("Diagnostics") { Button("Create Report…") { showingDiagnostics = true }.controlSize(.small) }
                LabeledContent("Welcome") { Button("Open…", action: showTour).controlSize(.small) }
                LabeledContent("Credits") { Button("Open…") { AppDelegate.current.showCredits() }.controlSize(.small) }
            }

            OptionalRuntimePacksSection(supervisor: supervisor, settings: settings)
            verificationSection
            negotiatedCryptoSection

            Section {
                DisclosureHeader("Technical Details", isExpanded: $technical)
                if technical {
                    Text(status.detail).font(.system(.caption, design: .monospaced)).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
        .onReturn { download.refreshAsync() }
        .sheet(isPresented: $showingDiagnostics) { DiagnosticReportSheet(supervisor: supervisor, negotiatedCryptoSummary: near.negotiatedCryptoSummary) }
        .sheet(isPresented: $showingTrustProofs) {
            TrustProofsSheet(supervisor: supervisor, near: near, door: door, payer: payer, settings: settings, chatReceipts: { AppDelegate.current?.chatSentCloudReceipts ?? [] }, onClose: { showingTrustProofs = false })
        }
        .cloakExternalBrowserSheet($confirmExternalURL)
        .task {
            supervisor.runtimePacks.refreshAsync()
            verification = await ReleaseVerification.inspectCurrentBundle()
            recentCrash = await Task.detached(priority: .utility) { DiagnosticReport.latestCrash() }.value
        }
        .task(id: isVisible && isPaneActive) {
            guard isVisible && isPaneActive else { return }
            repeat {
                let sample = await supervisor.readMemory()
                guard !Task.isCancelled else { break }
                memory = sample
            } while (try? await Task.sleep(for: .seconds(3), tolerance: .milliseconds(500))) != nil
        }
    }

    private var negotiatedCryptoSection: some View {
        Section {
            LabeledContent("NEAR") {
                if let latest = near.cryptoSessions.first {
                    HStack(spacing: 2) {
                        CalmStatusLabel(latest.isHybridPostQuantum ? "Post-quantum" : "Classical", latest.isHybridPostQuantum ? .ready : .off)
                        InfoButton("About NEAR encryption") {
                            BulletNote([latest.tlsProtocol, latest.tlsKeyExchange, latest.tlsCipherSuite, latest.routeLabel].compactMap(\.self).joined(separator: " · "),
                                       bullets: near.cryptoSessions.dropFirst().prefix(4).map { "\($0.recordedAt.formatted(date: .omitted, time: .shortened)) · \($0.routeLabel) · \($0.tlsProtocol) · \($0.tlsKeyExchange)" })
                        }
                    }
                } else { CalmStatusLabel("None yet", .off) }
            }
        } header: { Text("Encryption") } footer: { Text("Read from NEAR's connection and kept in memory on this Mac. Nothing is sent.") }
    }

    private var verificationSection: some View {
        Section {
            if let v = verification {
                if let sha = v.binarySHA256 { CopyableMonoRow(label: "Fingerprint", value: sha, copyTitle: "Copy fingerprint") }
                else { LabeledContent("Fingerprint") { CalmStatusLabel("Unavailable", .off) } }
                let sigTone: Tone = v.signaturePosture.isTrustedDeveloperID ? .ready : (v.signaturePosture.isSignedAndValid ? .attention : .blocked)
                if let cdHash = v.cdHash {
                    CopyableMonoRow(label: "Apple Signature", value: cdHash, copyTitle: "Copy signature hash", maxWidth: 165, pill: (v.signaturePosture.pillTitle, sigTone))
                } else { LabeledContent("Apple Signature") { CalmStatusLabel(v.signaturePosture.pillTitle, sigTone) } }
                if let fp = v.pqPublicKeyFingerprint {
                    CopyableMonoRow(label: "Release Key", value: fp, copyTitle: "Copy release key fingerprint", maxWidth: 165, pill: ("Pinned", .ready))
                } else { LabeledContent("Release Key") { CalmStatusLabel("Not enrolled", .off) } }
                LabeledContent("Compare") {
                    HStack(spacing: 8) {
                        Button { confirmExternalURL = ReleaseVerification.githubReleasesURL } label: { Label("GitHub Releases", systemImage: "arrow.up.right.square") }.controlSize(.small)
                        Button { confirmExternalURL = ReleaseVerification.websiteInstallURL } label: { Label("Website", systemImage: "arrow.up.right.square") }.controlSize(.small)
                    }
                }
                DisclosureHeader("Terminal Commands", isExpanded: $showVerifySteps)
                if showVerifySteps {
                    VStack(alignment: .leading, spacing: 8) {
                        Text("An app can't vouch for itself. Run these in Terminal and match the results with GitHub Releases and the website.")
                            .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        ForEach(v.verificationCommands, id: \.label) { item in
                            VStack(alignment: .leading, spacing: 2) {
                                Text(item.label).font(.caption2.weight(.semibold)).foregroundStyle(.secondary)
                                HStack(spacing: 6) {
                                    Text(item.command).font(.system(.subheadline, design: .monospaced)).textSelection(.enabled).lineLimit(1).truncationMode(.middle)
                                    Spacer(minLength: 4); CopyButton("Copy command", side: 24, text: item.command)
                                }.padding(.horizontal, 8).padding(.vertical, 5).background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: 6))
                            }
                        }
                    }.padding(.vertical, 2)
                }
            } else { LabeledContent("Fingerprint") { CalmStatusLabel("Calculating", .working) } }
        } header: { Text("Verification") } footer: { Text("Read from this copy of Cloak just now. Compare it with GitHub Releases and the website.").foregroundStyle(.secondary) }
    }

    @ViewBuilder private func lastCheck(_ check: StatusDocument.Check?) -> some View {
        if let check { HStack(spacing: 6) { Text(check.at.formatted(date: .omitted, time: .shortened)).monospacedDigit(); CalmStatusLabel(check.passed ? "Checked" : "Failed", check.passed ? .ready : .blocked, sep: true) } }
        else { CalmStatusLabel("Not yet", .off) }
    }
}
