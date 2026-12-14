import AVFoundation
import AVKit
import AppKit
import CloakChat
import CloakControl
import SwiftUI
import UniformTypeIdentifiers

/// Reusable native macOS Share Film & Card sheet.
/// Renders 1200×630 PNG cards and 1080×1350 H.264 MP4 films locally with default-OFF privacy toggles.
struct CloakShareSheet: View {
    private enum MediaTab: String, CaseIterable, Identifiable {
        case film = "Film (MP4)", card = "Card (PNG)"
        var id: Self { self }
    }

    private static let maxRemoteVideoBytes = 40 * 1024 * 1024
    let artifact: CloakShareArtifact
    var allowRemoteVideo: Bool = false
    let onClose: () -> Void

    private let settings = AppSettings.standard
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var mediaTab: MediaTab = .film
    @State private var options = CloakSharePrivacyOptions()
    @State private var postText: String
    @State private var userEditedPost = false
    @State private var cardPNGData: Data?
    @State private var cardTempURL: URL?
    @State private var renderedFilmURL: URL?
    @State private var renderError: String?
    @State private var isRenderingFilm = false
    @State private var isExporting = false
    @State private var statusFeedback: String?
    @State private var confirmExternalURL: URL?
    @State private var renderTask: Task<Void, Never>?
    @State private var saveTask: Task<Void, Never>?
    @State private var renderGeneration = 0
    @State private var isDismissed = false
    @State private var ownedTempFiles: [URL] = []

    init(artifact: CloakShareArtifact, allowRemoteVideo: Bool = false, onClose: @escaping () -> Void) {
        self.artifact = artifact
        self.allowRemoteVideo = allowRemoteVideo
        self.onClose = onClose
        _postText = State(initialValue: CloakSharePrivacyGuard.resolvedPostText(for: artifact, options: .init()))
    }

    private var isRemoteAutolaunch: Bool {
        if case .remoteAutolaunchVideo = artifact.visual { return true }
        return false
    }

    /// Live fail-closed gate: clearnet remote replays require explicit caller opt-in, All-modes profile, online session, and direct HTTPS.
    private var canFetchRemoteVideo: Bool {
        allowRemoteVideo
            && settings.effectiveSecurityProfile == .privateCloud
            && !settings.offlineSessionEnforced
            && !settings.tokenTor
    }

    private var activeVideoURL: URL? {
        if isRemoteAutolaunch {
            guard canFetchRemoteVideo,
                  let url = CloakSharePrivacyGuard.resolvedRemoteVideoURL(for: artifact, options: options),
                  CloakSharePrivacyGuard.isPinnedRegentsShareURL(url)
            else { return nil }
            return url
        }
        return renderedFilmURL
    }

    private var resolvedCanonicalURL: URL { CloakSharePrivacyGuard.resolvedCanonicalURL(for: artifact, options: options) }

    var body: some View {
        ActionSheetChrome(
            title: "Share \(artifact.sphere.label.capitalized)", subtitle: "Review before sharing. Nothing is posted automatically.",
            symbol: "film", width: 740, height: 600, onDismissRequest: { if !isExporting { onClose() } }
        ) {
            HStack(alignment: .top, spacing: 18) {
                mediaStageColumn.frame(width: 310)
                controlsColumn.frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(18).frame(maxHeight: .infinity, alignment: .top)
        } footer: {
            Button(action: saveActiveMedia) { Label(mediaTab == .film ? "Save MP4…" : "Save PNG…", systemImage: "arrow.down.doc") }
                .disabled(isExporting || (mediaTab == .film && activeVideoURL == nil) || (mediaTab == .card && cardPNGData == nil))
                .fixedSize()
            Button("Copy Link") {
                Clipboard.copy(resolvedCanonicalURL.absoluteString)
                statusFeedback = "Copied link."
            }
            .fixedSize()
            if let statusFeedback {
                Text(verbatim: statusFeedback).font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.tail)
            }
            Spacer(minLength: 4)
            Button("Close", action: onClose).keyboardShortcut(.cancelAction).disabled(isExporting).fixedSize()
            Button(action: copyImageAndOpenX) { Label("Copy Image & Open X", systemImage: "arrow.up.right") }
                .buttonStyle(.cloakProminent).disabled(isExporting || cardPNGData == nil).fixedSize()
        }
        .textSelection(.enabled)
        .modalEditingGuard(isExporting)
        .cloakExternalBrowserSheet($confirmExternalURL)
        .onAppear {
            isDismissed = false
            if reduceMotion { mediaTab = .card }
            regenerateMedia()
        }
        .onChange(of: options) { _, newOpts in
            if !userEditedPost { postText = CloakSharePrivacyGuard.resolvedPostText(for: artifact, options: newOpts) }
            regenerateMedia()
        }
        .onChange(of: canFetchRemoteVideo) { _, allowed in
            if !allowed, isRemoteAutolaunch {
                saveTask?.cancel()
                saveTask = nil
                statusFeedback = "Remote replay paused under current security settings."
            }
        }
        .onDisappear {
            isDismissed = true
            renderGeneration &+= 1
            renderTask?.cancel()
            renderTask = nil
            saveTask?.cancel()
            saveTask = nil
            cleanupTempFiles()
        }
    }

    private var mediaStageColumn: some View {
        VStack(alignment: .leading, spacing: 10) {
            Picker("Format", selection: $mediaTab) { ForEach(MediaTab.allCases) { Text($0.rawValue).tag($0) } }
                .pickerStyle(.segmented).labelsHidden()
            ZStack {
                RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color.black.opacity(0.88))
                if mediaTab == .film {
                    if let videoURL = activeVideoURL {
                        CloakLoopingVideoPlayer(url: videoURL)
                            .clipShape(RoundedRectangle(cornerRadius: 11, style: .continuous))
                            .draggable(videoURL)
                    } else if isRemoteAutolaunch && !canFetchRemoteVideo {
                        VStack(spacing: 8) {
                            Image(systemName: "wifi.slash").font(.title2).foregroundStyle(.secondary)
                            Text("Autolaunch MP4 requires All modes without Offline Session or Tor-only routing. Switch to Card (PNG) for local export.")
                                .font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center).padding(.horizontal, 16)
                        }
                    } else if let renderError {
                        VStack(spacing: 8) {
                            Image(systemName: "exclamationmark.triangle").font(.title2).foregroundStyle(.orange)
                            Text(verbatim: renderError).font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center).padding(.horizontal, 16)
                        }
                    } else {
                        VStack(spacing: 10) {
                            ProgressView().controlSize(.regular)
                            Text("Rendering 1080×1350 Cloak Film locally…").font(.caption).foregroundStyle(.secondary)
                        }
                    }
                } else if let pngData = cardPNGData, let nsImage = NSImage(data: pngData) {
                    Image(nsImage: nsImage).resizable().aspectRatio(contentMode: .fit)
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous)).padding(8)
                        .ifLet(cardTempURL) { view, url in view.draggable(url) }
                } else {
                    ProgressView().controlSize(.small)
                }
            }
            .frame(width: 310, height: 388)
            .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.primary.opacity(0.12), lineWidth: 0.75))
            Text(mediaTab == .film
                 ? "1080×1350 H.264 MP4 · Drag preview onto X, Messages, or Finder."
                 : "1200×630 PNG card · Click Copy Image & Open X, then press ⌘V.")
                .font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        }
    }

    private var controlsColumn: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                HStack(alignment: .top, spacing: 8) {
                    Image(systemName: "checkmark.shield.fill").foregroundStyle(.green).accessibilityHidden(true)
                    Text("Local render · Zero prompts, secrets, file paths, or Private Funds included.")
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                .padding(10).frame(maxWidth: .infinity, alignment: .leading)
                .background(Color.green.opacity(0.08), in: RoundedRectangle(cornerRadius: 9, style: .continuous))

                if !artifact.availableToggles.isEmpty {
                    VStack(alignment: .leading, spacing: 8) {
                        Text("Optional Disclosures (Off by Default)").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                        ForEach(artifact.availableToggles) { toggle in
                            Toggle(isOn: binding(for: toggle)) {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(toggle.title).font(.callout)
                                    Text(toggle.caption).font(.caption2).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                                }
                            }.toggleStyle(.checkbox)
                        }
                    }
                    .padding(10).frame(maxWidth: .infinity, alignment: .leading)
                    .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 9, style: .continuous))
                }

                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Text("Post text").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                        Spacer()
                        if userEditedPost {
                            Button("Reset") {
                                userEditedPost = false
                                postText = CloakSharePrivacyGuard.resolvedPostText(for: artifact, options: options)
                            }.buttonStyle(.link).font(.caption2)
                        }
                        Text("\(postText.count) / 280").font(.caption2.monospacedDigit()).foregroundStyle(postText.count > 260 ? .orange : .secondary)
                    }
                    TextEditor(text: Binding(
                        get: { postText },
                        set: {
                            postText = $0
                            userEditedPost = true
                        }
                    ))
                        .font(.callout).frame(height: 118).padding(6)
                        .background(Color.primary.opacity(0.03), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(Color.primary.opacity(0.12), lineWidth: 0.75))
                        .accessibilityLabel("Editable post text")
                }

                VStack(alignment: .leading, spacing: 3) {
                    Text("Canonical Link (UTM-free)").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                    Text(verbatim: resolvedCanonicalURL.absoluteString)
                        .font(.caption.monospaced()).foregroundStyle(.secondary).lineLimit(2).truncationMode(.middle)
                }

                if isRenderingFilm {
                    HStack(spacing: 6) {
                        ProgressView().controlSize(.mini)
                        Text("Updating film frames…").font(.caption2).foregroundStyle(.secondary)
                    }
                }
            }
        }
    }

    private func binding(for toggle: CloakSharePrivacyToggle) -> Binding<Bool> {
        switch toggle {
        case .showDollarAmounts: $options.showDollarAmounts
        case .includePublicWallet: $options.includePublicWallet
        case .includeCostDetails: $options.includeCostDetails
        }
    }

    private func regenerateMedia() {
        renderTask?.cancel()
        renderError = nil
        renderGeneration &+= 1
        let gen = renderGeneration, currentArtifact = artifact, currentOptions = options, skipLocalFilm = isRemoteAutolaunch
        isRenderingFilm = !skipLocalFilm

        renderTask = Task.detached(priority: .userInitiated) {
            do {
                try Task.checkCancellation()
                let png = try CloakShareRenderer.renderCardPNG(artifact: currentArtifact, options: currentOptions)
                try Task.checkCancellation()
                let pngURL = try CloakShareRenderer.ownerOnlyTempDirectory().appendingPathComponent("\(currentArtifact.filenameStem)-\(UUID().uuidString.prefix(6)).png")
                try png.write(to: pngURL, options: [.atomic])
                let keepPNG = await MainActor.run { () -> Bool in
                    guard !Task.isCancelled, !isDismissed, renderGeneration == gen else { return false }
                    cardPNGData = png
                    cardTempURL = pngURL
                    ownedTempFiles.append(pngURL)
                    if skipLocalFilm { isRenderingFilm = false }
                    return true
                }
                guard keepPNG else {
                    try? FileManager.default.removeItem(at: pngURL)
                    return
                }
                guard !skipLocalFilm else { return }

                let mp4URL = try await CloakShareRenderer.renderFilmMP4(artifact: currentArtifact, options: currentOptions)
                let keepMP4 = await MainActor.run { () -> Bool in
                    guard !Task.isCancelled, !isDismissed, renderGeneration == gen else { return false }
                    renderedFilmURL = mp4URL
                    ownedTempFiles.append(mp4URL)
                    isRenderingFilm = false
                    return true
                }
                if !keepMP4 { try? FileManager.default.removeItem(at: mp4URL) }
            } catch {
                guard !Task.isCancelled else { return }
                await MainActor.run {
                    guard !isDismissed, renderGeneration == gen else { return }
                    renderError = error.localizedDescription
                    isRenderingFilm = false
                }
            }
        }
    }

    private func copyImageAndOpenX() {
        if let pngData = cardPNGData {
            let pb = NSPasteboard.general
            pb.clearContents()
            pb.setData(pngData, forType: .png)
            if let img = NSImage(data: pngData), let tiff = img.tiffRepresentation { pb.setData(tiff, forType: .tiff) }
            statusFeedback = "Image copied — paste with ⌘V in X."
        }
        confirmExternalURL = CloakSharePrivacyGuard.xIntentURL(text: postText, url: resolvedCanonicalURL)
    }

    private func saveActiveMedia() {
        guard !isExporting else { return }
        isExporting = true
        let savingFilm = mediaTab == .film
        saveTask?.cancel()
        saveTask = Task {
            defer {
                isExporting = false
                saveTask = nil
            }
            let panel = NSSavePanel()
            panel.title = savingFilm ? "Save Cloak Film" : "Save Cloak Card"
            panel.allowedContentTypes = [savingFilm ? .mpeg4Movie : .png]
            panel.nameFieldStringValue = "\(artifact.filenameStem).\(savingFilm ? "mp4" : "png")"
            guard await panel.presentAsync() == .OK, let dest = panel.url else { return }
            do {
                if savingFilm {
                    guard let src = activeVideoURL else { return }
                    if src.isFileURL {
                        if FileManager.default.fileExists(atPath: dest.path) { try FileManager.default.removeItem(at: dest) }
                        try FileManager.default.copyItem(at: src, to: dest)
                    } else {
                        guard canFetchRemoteVideo, CloakSharePrivacyGuard.isPinnedRegentsShareURL(src) else {
                            throw NSError(domain: "CloakShare", code: 1, userInfo: [NSLocalizedDescriptionKey: "Remote replay downloads require All modes without Offline Session or Tor-only routing."])
                        }
                        let session = URLSession.cloakEphemeralNoRedirect(requestTimeout: 20, resourceTimeout: 45)
                        defer { session.invalidateAndCancel() }
                        var req = URLRequest(url: src)
                        req.httpMethod = "GET"
                        req.setValue("video/mp4", forHTTPHeaderField: "Accept")
                        let (data, _) = try await session.cloakBoundedData(for: req, maxBytes: Self.maxRemoteVideoBytes) { resp in
                            guard (200...299).contains(resp.statusCode) else {
                                throw NSError(domain: "CloakShare", code: resp.statusCode, userInfo: [NSLocalizedDescriptionKey: "Replay server returned HTTP \(resp.statusCode)."])
                            }
                            let mime = (resp.value(forHTTPHeaderField: "Content-Type") ?? "").lowercased()
                            guard mime.contains("video/mp4") || mime.contains("application/octet-stream") else {
                                throw NSError(domain: "CloakShare", code: 2, userInfo: [NSLocalizedDescriptionKey: "Replay server did not return an MP4 video."])
                            }
                        }
                        try Task.checkCancellation()
                        guard canFetchRemoteVideo else { return }
                        try data.write(to: dest, options: [.atomic])
                    }
                    statusFeedback = "Saved \(dest.lastPathComponent)."
                } else if let png = cardPNGData {
                    try png.write(to: dest, options: [.atomic])
                    statusFeedback = "Saved \(dest.lastPathComponent)."
                }
            } catch {
                if !Task.isCancelled { statusFeedback = "Save failed: \(error.localizedDescription)" }
            }
        }
    }

    private func cleanupTempFiles() {
        for url in ownedTempFiles { try? FileManager.default.removeItem(at: url) }
        ownedTempFiles.removeAll()
    }
}

/// Compact reusable trigger button matching Cloak's quiet human-first controls.
struct CloakShareTriggerButton: View {
    var title: String = "Share Film", symbol: String = "film", controlSize: ControlSize = .small
    let action: () -> Void
    var body: some View {
        Button(action: action) { Label(title, systemImage: symbol) }
            .buttonStyle(.cloakPush).controlSize(controlSize).fixedSize()
            .help("Preview and export a local 1080×1350 film or 1200×630 card with zero prompts or secrets.")
    }
}

/// Lightweight inline looping AVPlayerView for 1080×1350 MP4 previews.
private struct CloakLoopingVideoPlayer: NSViewRepresentable {
    let url: URL
    final class Coordinator {
        var currentURL: URL?
        var looper: AVPlayerLooper?
        let player = AVQueuePlayer()
    }
    func makeCoordinator() -> Coordinator { Coordinator() }
    func makeNSView(context: Context) -> AVPlayerView {
        let view = AVPlayerView()
        view.controlsStyle = .inline
        view.showsFullScreenToggleButton = false
        view.player = context.coordinator.player
        context.coordinator.player.isMuted = true
        load(url, in: context.coordinator)
        return view
    }
    func updateNSView(_ nsView: AVPlayerView, context: Context) {
        if context.coordinator.currentURL != url { load(url, in: context.coordinator) }
    }
    static func dismantleNSView(_ nsView: AVPlayerView, coordinator: Coordinator) {
        coordinator.player.pause()
        coordinator.looper?.disableLooping()
        coordinator.looper = nil
        coordinator.player.removeAllItems()
        nsView.player = nil
    }
    private func load(_ url: URL, in coord: Coordinator) {
        coord.currentURL = url
        coord.player.pause()
        coord.looper?.disableLooping()
        coord.player.removeAllItems()
        guard url.isFileURL || CloakSharePrivacyGuard.isPinnedRegentsShareURL(url) else { return }
        coord.looper = AVPlayerLooper(player: coord.player, templateItem: AVPlayerItem(url: url))
        coord.player.play()
    }
}

private extension View {
    @ViewBuilder func ifLet<T, Content: View>(_ value: T?, transform: (Self, T) -> Content) -> some View {
        if let value { transform(self, value) } else { self }
    }
}

/// Captures any Cloud provider's real vector logo + local-only lifetime token stats into a Share Film artifact.
@MainActor
enum CloakShareCloudProviderBuilder {
    static func logoPNG(for provider: SettingsView.CloudProviderTab) -> Data? {
        let view = CloudProviderLogo(provider: provider, size: 72).foregroundStyle(Color(red: 0.898, green: 0.890, blue: 0.824)).padding(6)
        let renderer = ImageRenderer(content: view)
        renderer.scale = 2.0
        guard let cgImage = renderer.cgImage else { return nil }
        return NSBitmapImageRep(cgImage: cgImage).representation(using: .png, properties: [:])
    }
    static func stats(for provider: SettingsView.CloudProviderTab) -> CloudProviderLifetimeStats {
        CloudProviderTokenLedger.shared.stats(
            for: provider.taxonomyID.isEmpty ? provider.rawValue : provider.taxonomyID,
            conversations: AppDelegate.current?.conversations.conversations ?? [],
            spendReceipts: AppDelegate.current?.door.spendSnapshot.recentReceipts ?? []
        )
    }
    static func artifact(for provider: SettingsView.CloudProviderTab, privacyTier: String) -> CloakShareArtifact {
        CloakShareArtifact.cloudProvider(
            providerID: provider.taxonomyID.isEmpty ? provider.rawValue : provider.taxonomyID,
            providerName: provider.title, domain: provider.websiteURL?.host() ?? "regents.sh/cloak",
            privacyTier: privacyTier, websiteURL: provider.websiteURL, stats: stats(for: provider), logoPNGData: logoPNG(for: provider)
        )
    }
}

/// Local-only lifetime token summary + Share Film button shown inside every Cloud Provider detail screen.
struct CloudProviderLifetimeShareSection: View {
    let provider: SettingsView.CloudProviderTab
    let privacyTier: String
    let onShare: (CloakShareArtifact) -> Void
    var body: some View {
        let stats = CloakShareCloudProviderBuilder.stats(for: provider)
        let totalText = stats.totalTokens > 0 ? "\(CloudProviderTokenLedger.formatCompactTokens(stats.totalTokens)) lifetime tokens" : "0 lifetime tokens yet"
        Section {
            HStack(spacing: 10) {
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 5) {
                        Text(verbatim: totalText).font(.callout.weight(.semibold)).monospacedDigit()
                        Image(systemName: "info.circle").font(.caption).foregroundStyle(.secondary)
                            .tip(CloudProviderTokenLedger.localOnlyTooltip).accessibilityLabel(CloudProviderTokenLedger.localOnlyTooltip)
                    }
                    Text(stats.requestCount > 0 ? "\(stats.requestCount.formatted()) requests · saved locally on this Mac only" : "Saved locally on this Mac only — never uploaded unless you share.")
                        .font(.caption).foregroundStyle(.secondary)
                }
                Spacer(minLength: 8)
                CloakShareTriggerButton(title: "Share Film") { onShare(CloakShareCloudProviderBuilder.artifact(for: provider, privacyTier: privacyTier)) }
            }
        }
    }
}
