import AppKit
import CloakChat
import SwiftUI

/// Optional Regents Account (Privy) section inside Settings → General. Hard-gated to `.privateCloud`.
struct RegentsAccountSection: View {
    let profile: SecurityProfile
    private let settings = AppSettings.standard
    @State private var status: RegentsAccountStatus?
    @State private var techtreeOrders: [RegentsTechtreeOrder] = []
    @State private var downloadedByOrder: [String: RegentsTechtreeDownloadResult] = [:]
    @State private var downloadingOrderId: String?
    @State private var showingLinkSheet = false
    @State private var busy = false
    @State private var confirmingDisconnect = false
    @State private var notice: String?

    private var offline: Bool { settings.offlineSessionEnforced }
    private var liveProfile: SecurityProfile { settings.effectiveSecurityProfile }
    private var isAllowed: Bool { profile.allowsCloudIntegrations && liveProfile.allowsCloudIntegrations && !offline }
    private var pausedNotice: String {
        offline ? "Paused while Offline Session is on." : "Paused under \((!liveProfile.allowsCloudIntegrations ? liveProfile : profile).title)."
    }

    private func makeClient() -> RegentsAccountClient? {
        do { return try RegentsAccountClient() }
        catch { notice = "Regents account unavailable: \(error.localizedDescription)"; return nil }
    }

    var body: some View {
        Section("Regents Account (Optional)") {
            if let status, status.connected, let account = status.account {
                let paused = status.suspendedByProfile || offline
                let pausedNote = offline ? "Offline Session is active — Regents Account paused (zero background requests)."
                    : (status.profileNotice ?? "Paused under \(profile.title). Zero background requests.")
                Row(account.primaryLabel, note: paused ? pausedNote : "Connected via Privy (All modes only). Never accesses Shielded Wallet, zkAPI, or local Library keys.") {
                    HStack(spacing: 6) {
                        StatusPill(paused ? "Paused" : "Linked", paused ? .attention : .ready)
                        if busy { ProgressView().controlSize(.mini) }
                        if !paused { Button("Refresh") { Task { await refreshAccount() } }.controlSize(.small).disabled(busy) }
                        Button("Disconnect") { confirmingDisconnect = true }.controlSize(.small).disabled(busy)
                    }
                }
                if !account.linkedDevices.isEmpty {
                    Row("Linked devices", note: account.linkedDevices.map { "\($0.label) (\($0.platform))" }.joined(separator: ", ")) {
                        Text("\(account.linkedDevices.count)").font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                    }
                }
                ForEach(account.linkedWallets) { wallet in
                    Row("Privy \(wallet.chainType.capitalized) wallet", note: "\(wallet.address) · Read-only display (isolated from local Cloak wallets)") {
                        HStack(spacing: 6) { StatusPill("Read-only", .off); CopyButton(text: wallet.address) }
                    }
                }
                if !paused {
                    Row("Techtree Uplift deliveries", note: techtreeOrders.isEmpty ? "Paid Base x402 and Tempo MPP Skill uplift packages linked to your Privy account appear here." : "\(techtreeOrders.count) order(s) linked to this Privy account.") {
                        Button("Check deliveries") { Task { await refreshTechtreeOrders() } }.controlSize(.small).disabled(busy)
                    }
                    ForEach(techtreeOrders) { order in
                        let saved = downloadedByOrder[order.id]
                        Row(order.title, note: "\(order.paymentRailDisplay) · \(order.verdict ?? order.state)" + (saved.map { " · Saved \($0.filename)" } ?? "")) {
                            HStack(spacing: 6) {
                                if order.packageReady {
                                    if let saved {
                                        Button("Reveal in Finder") { NSWorkspace.shared.activateFileViewerSelecting([saved.savedURL]) }.controlSize(.small)
                                    }
                                    Button(downloadingOrderId == order.id ? "Verifying…" : (saved == nil ? "Download .tar.gz" : "Re-download")) {
                                        Task { await downloadTechtreePackage(order) }
                                    }.controlSize(.small).disabled(downloadingOrderId != nil)
                                } else {
                                    StatusPill(order.stage ?? order.state, .attention)
                                }
                            }
                        }
                    }
                }
            } else {
                Row("Connect Regents Account", note: isAllowed
                    ? "Optional Privy link connecting Regents Web, iOS, and this Mac via QR code or browser. Cloak works completely without an account."
                    : (offline ? "Paused while Offline Session is on. Turn off Offline Session to link a Regents account."
                        : "Off under \(profile.title). Cloak needs no Regents account — switch Connections to All modes if you ever want to link one.")) {
                    Button("Connect via QR Code…") { showingLinkSheet = true }.controlSize(.small).disabled(!isAllowed)
                }
            }
            if let notice { Text(notice).font(.caption).foregroundStyle(.secondary) }
        }
        .onAppear {
            reloadLocalStatus()
            if isAllowed && (status?.connected ?? false) { Task { await refreshTechtreeOrders() } }
        }
        .onChange(of: profile) { _, next in
            if !next.allowsCloudIntegrations { showingLinkSheet = false; techtreeOrders = []; downloadedByOrder = [:] }
            reloadLocalStatus()
        }
        .onChange(of: settings.offlineSessionEnforced) { _, isOffline in
            if isOffline { showingLinkSheet = false; techtreeOrders = []; downloadedByOrder = [:] }
            reloadLocalStatus()
        }
        .sheet(isPresented: $showingLinkSheet) {
            RegentsAccountLinkSheet(profile: profile) {
                showingLinkSheet = false; reloadLocalStatus()
                if isAllowed && (status?.connected ?? false) { Task { await refreshTechtreeOrders() } }
            }
        }
        .confirmationDialog("Disconnect Regents Account?", isPresented: $confirmingDisconnect) {
            Button("Disconnect", role: .destructive) { Task { await disconnectAccount() } }
            Button("Cancel", role: .cancel) {}
        } message: { Text("Revokes this Mac's Regents session and clears the local link. Your local Cloak wallets, chats, and models stay untouched.") }
    }

    private func reloadLocalStatus() { status = try? RegentsAccountClient().status(in: profile) }

    private func refreshAccount() async {
        guard isAllowed else { notice = pausedNotice; return }
        guard let client = makeClient() else { return }
        busy = true; defer { busy = false; reloadLocalStatus() }
        do {
            _ = try await client.refreshSummary(profile: profile)
            guard isAllowed else { techtreeOrders = []; downloadedByOrder = [:]; notice = pausedNotice; return }
            let orders = try await client.fetchTechtreeOrders(profile: profile)
            guard isAllowed else { techtreeOrders = []; downloadedByOrder = [:]; notice = pausedNotice; return }
            techtreeOrders = orders
            notice = "Updated \(Date.now.formatted(date: .omitted, time: .standard))."
        } catch {
            if isAllowed { notice = error.localizedDescription }
        }
    }

    private func refreshTechtreeOrders() async {
        guard isAllowed else { notice = pausedNotice; return }
        guard let client = makeClient() else { return }
        busy = true; defer { busy = false; reloadLocalStatus() }
        do {
            let orders = try await client.fetchTechtreeOrders(profile: profile)
            guard isAllowed else { techtreeOrders = []; downloadedByOrder = [:]; notice = pausedNotice; return }
            techtreeOrders = orders
            notice = orders.isEmpty ? "No Techtree uplift deliveries yet." : "Loaded \(orders.count) Techtree order(s)."
        } catch {
            if isAllowed { notice = error.localizedDescription }
        }
    }

    private func downloadTechtreePackage(_ order: RegentsTechtreeOrder) async {
        guard isAllowed else { notice = pausedNotice; return }
        guard let client = makeClient() else { return }
        downloadingOrderId = order.id; defer { downloadingOrderId = nil; reloadLocalStatus() }
        do {
            let saved = try await client.downloadTechtreeOrderPackage(
                profile: profile,
                orderId: order.id,
                expectedSha256: order.packageSha256,
                preferredFilename: order.packageFilename
            )
            guard isAllowed else { techtreeOrders = []; downloadedByOrder = [:]; notice = pausedNotice; return }
            downloadedByOrder[order.id] = saved
            notice = "Verified and saved \(saved.filename) (SHA-256 \(saved.sha256.prefix(12))…) to Downloads."
        } catch {
            if isAllowed { notice = error.localizedDescription }
        }
    }

    private func disconnectAccount() async {
        guard let client = makeClient() else { return }
        busy = true; defer { busy = false; reloadLocalStatus() }
        techtreeOrders = []; downloadedByOrder = [:]
        do { notice = try await client.disconnect(profile: offline ? .localOnly : profile) ? "Disconnected and revoked on Regents." : "Local session cleared on this Mac." }
        catch { notice = error.localizedDescription }
    }
}

private struct RegentsAccountLinkSheet: View {
    let profile: SecurityProfile; let onFinish: () -> Void
    private let settings = AppSettings.standard
    @Environment(\.dismiss) private var dismiss
    @State private var liveProfile: SecurityProfile
    @State private var pending: PendingRegentsDeviceLink?
    @State private var qrCGImage: CGImage?
    @State private var statusText = "Generating single-use QR link…"
    @State private var errorText: String?
    @State private var pollTask: Task<Void, Never>?
    @State private var remainingSeconds = 300

    private var canConnectOnline: Bool { liveProfile.allowsCloudIntegrations && !settings.offlineSessionEnforced }

    init(profile: SecurityProfile, onFinish: @escaping () -> Void) {
        self.profile = profile; self.onFinish = onFinish; _liveProfile = State(initialValue: profile)
    }

    private static var deviceLabel: String {
        let raw = ProcessInfo.processInfo.hostName.replacingOccurrences(of: ".local", with: "").trimmingCharacters(in: .whitespacesAndNewlines)
        return "\(raw.isEmpty ? "Mac" : raw) (macOS)"
    }
    private static var appVersion: String { Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "0.9.0" }

    private var expiryText: String {
        remainingSeconds <= 0
            ? "Expired · Single-use"
            : "Expires in \(Duration.seconds(remainingSeconds).formatted(.units(allowed: [.hours, .minutes, .seconds], width: .abbreviated))) · Single-use"
    }

    var body: some View {
        ActionSheetChrome(
            title: "Connect Regents Account",
            subtitle: "Scan with Regents iOS or approve in your browser using Privy.",
            width: 480, minWidth: 320, minHeight: 340, maxHeight: 560,
            onDismissRequest: { pollTask?.cancel(); dismiss() }
        ) {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    if let pending {
                        let qrView = Group {
                            if let qrCGImage {
                                Image(qrCGImage, scale: 1, label: Text("QR code")).interpolation(.none).resizable().frame(width: 176, height: 176)
                                    .padding(10).background(Color.white, in: RoundedRectangle(cornerRadius: 12))
                                    .overlay(RoundedRectangle(cornerRadius: 12).stroke(Color.primary.opacity(0.12), lineWidth: 1))
                            } else {
                                Label("QR code unavailable — use Open in Browser.", systemImage: "qrcode")
                                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                                    .frame(maxWidth: 196, alignment: .leading).padding(12)
                                    .background(Color.primary.opacity(0.05), in: RoundedRectangle(cornerRadius: 12))
                            }
                        }
                        let detailsView = VStack(alignment: .leading, spacing: 10) {
                            Text("Verification code").font(.caption).foregroundStyle(.secondary)
                            Text(pending.shortCode).font(.title2.monospaced().weight(.semibold)).lineLimit(1).minimumScaleFactor(0.75).textSelection(.enabled)
                            Text(expiryText).font(.caption.monospacedDigit()).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            Button { if canConnectOnline { NSWorkspace.shared.open(pending.qrUrl) } } label: { Label("Open in Browser", systemImage: "arrow.up.right.square") }
                                .fixedSize()
                                .disabled(!canConnectOnline)
                            Text(statusText).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        }
                        ViewThatFits(in: .horizontal) {
                            HStack(alignment: .top, spacing: 18) {
                                qrView
                                detailsView.frame(minWidth: 200, maxWidth: .infinity, alignment: .leading)
                            }
                            VStack(alignment: .leading, spacing: 14) {
                                qrView
                                detailsView.frame(maxWidth: .infinity, alignment: .leading)
                            }
                        }
                    } else if let errorText {
                        VStack(alignment: .leading, spacing: 8) {
                            Text(errorText).font(.callout).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                            Button("Try Again", action: startLinkFlow).controlSize(.small).fixedSize()
                        }
                    } else {
                        HStack(spacing: 8) { ProgressView().controlSize(.small); Text(statusText).font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
                    }
                    Divider()
                    VStack(alignment: .leading, spacing: 4) {
                        Label("Scopes: identity, paired iOS/Web device discovery, and read-only linked Privy wallet display.", systemImage: "checkmark.shield").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                        Label("Never accesses Cloak Private Funds Wallet, zkAPI Sealed VM, or local Library keys. Pauses automatically outside All modes.", systemImage: "lock.shield").font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                }.padding(18).frame(maxWidth: .infinity, alignment: .leading)
            }
        } footer: {
            Spacer(); Button("Close") { pollTask?.cancel(); dismiss() }.keyboardShortcut(.cancelAction).fixedSize()
        }
        .modalEditingGuard(pending != nil || (errorText == nil && pollTask != nil))
        .onAppear { liveProfile = profile; startLinkFlow() }
        .onChange(of: profile) { _, next in
            liveProfile = next
            if !next.allowsCloudIntegrations {
                pollTask?.cancel(); pending = nil; errorText = "Paused under \(next.title)."; dismiss()
            }
        }
        .onChange(of: settings.offlineSessionEnforced) { _, isOffline in
            if isOffline {
                pollTask?.cancel(); pending = nil; errorText = "Paused while Offline Session is on."; dismiss()
            }
        }
        .onDisappear { pollTask?.cancel() }
    }

    private func startLinkFlow() {
        pollTask?.cancel(); pending = nil; qrCGImage = nil; errorText = nil; statusText = "Requesting single-use Privy QR link…"
        pollTask = Task {
            defer { if !Task.isCancelled { pollTask = nil } }
            do {
                guard canConnectOnline else { errorText = settings.offlineSessionEnforced ? "Paused while Offline Session is on." : "Paused under \(liveProfile.title)."; return }
                let client = try RegentsAccountClient()
                let started = try await client.startDeviceLink(profile: liveProfile, deviceLabel: Self.deviceLabel, platform: "macos", cloakVersion: Self.appVersion)
                guard canConnectOnline else { return }
                pending = started; qrCGImage = QRCode.image(for: started.qrUrl.absoluteString)
                remainingSeconds = Int(max(0, started.expiresAtUnix - Int64(Date().timeIntervalSince1970)))
                statusText = "Waiting for approval on Regents iOS or browser…"
                while !Task.isCancelled {
                    try await Task.sleep(for: .seconds(started.pollIntervalSeconds))
                    guard canConnectOnline else { pending = nil; errorText = settings.offlineSessionEnforced ? "Paused while Offline Session is on." : "Paused under \(liveProfile.title)."; return }
                    remainingSeconds = Int(max(0, started.expiresAtUnix - Int64(Date().timeIntervalSince1970)))
                    do {
                        switch try await client.pollDeviceLink(profile: liveProfile, pending: started, currentProfile: { AppSettings.effectiveSecurityProfile(in: .standard) }) {
                        case .pending: statusText = "Waiting for approval on Regents iOS or browser…"; continue
                        case .approved:
                            guard canConnectOnline else { pending = nil; return }
                            onFinish(); return
                        case .denied: errorText = "Link request was declined."; pending = nil; return
                        case .expired, .consumed: errorText = "This QR code expired or was already used."; pending = nil; return
                        }
                    } catch is CancellationError { return }
                    catch let err as RegentsAccountError {
                        if case .network = err, remainingSeconds > 0 { statusText = "Connection hiccup — retrying…"; continue }
                        errorText = err.localizedDescription; pending = nil; return
                    } catch {
                        if remainingSeconds > 0 { statusText = "Connection hiccup — retrying…"; continue }
                        errorText = error.localizedDescription; pending = nil; return
                    }
                }
            } catch is CancellationError { return }
            catch { errorText = error.localizedDescription; pending = nil }
        }
    }
}
