import AppKit
import AVFoundation
import CoreGraphics
import CoreText
import ImageIO
import SwiftUI
import UniformTypeIdentifiers

// MARK: - Native Animated GIF & Raster Image View

/// Native AppKit `NSImageView` wrapper so animated `.gif` entries play smoothly at full frame rate.
struct TMAnimatedRasterView: NSViewRepresentable {
    let data: Data
    func makeNSView(context: Context) -> NSImageView {
        let iv = NSImageView()
        iv.imageScaling = .scaleProportionallyUpOrDown
        iv.animates = true
        iv.canDrawSubviewsIntoLayer = true
        iv.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        iv.setContentCompressionResistancePriority(.defaultLow, for: .vertical)
        iv.image = NSImage(data: data)
        return iv
    }
    func updateNSView(_ nsView: NSImageView, context: Context) {
        if context.coordinator.lastHash != data.hashValue || nsView.image == nil {
            context.coordinator.lastHash = data.hashValue
            nsView.animates = true
            nsView.image = NSImage(data: data)
        }
    }
    func makeCoordinator() -> Coordinator { Coordinator() }
    final class Coordinator { var lastHash: Int? }
}

// MARK: - Native macOS Video -> Captioned Animated GIF Converter

enum TMVideoToGifError: LocalizedError {
    case unreadableVideo, noFramesExtracted, encoderFailed, outputTooLarge(Int)
    var errorDescription: String? {
        switch self {
        case .unreadableVideo: "Could not read video duration or frames from this file."
        case .noFramesExtracted: "No video frames could be extracted from the selected range."
        case .encoderFailed: "Could not encode the animated GIF."
        case .outputTooLarge(let bytes):
            "Generated GIF is \(CloakByteFormat.string(UInt64(bytes))) — shorten duration or lower width/FPS."
        }
    }
}

enum TMVideoToGifConverter {
    struct Options: Sendable {
        var startSeconds: Double = 0
        var durationSeconds: Double = 8
        var fps: Double = 10
        var maxWidth: Int = 480
        var topCaption = ""
        var bottomCaption = ""
        var maxOutputBytes = 7_500_000
    }
    struct Output: Sendable {
        let fileURL: URL
        let fileName: String
        let byteCount: Int
        let frameCount: Int
        let width: Int
        let height: Int
    }

    static func convert(
        sourceURL: URL,
        outputDirectory: URL,
        options: Options,
        onProgress: @escaping @Sendable (Double) -> Void
    ) async throws -> Output {
        let asset = AVURLAsset(url: sourceURL)
        let totalSecs = CMTimeGetSeconds(try await asset.load(.duration))
        guard totalSecs.isFinite && totalSecs > 0.1 else { throw TMVideoToGifError.unreadableVideo }
        let safeStart = max(0, min(options.startSeconds, max(0, totalSecs - 0.5)))
        let safeDur = max(0.5, min(29.0, min(options.durationSeconds, totalSecs - safeStart)))
        let safeFPS = max(4.0, min(15.0, options.fps))
        let safeWidth = max(240, min(720, options.maxWidth))
        let stem = sourceURL.deletingPathExtension().lastPathComponent
            .replacingOccurrences(of: " ", with: "-").lowercased()
        let outName = "\(stem.isEmpty ? "meme" : stem)-entry.gif"
        try FileManager.default.createDirectory(at: outputDirectory, withIntermediateDirectories: true)
        let outURL = outputDirectory.appendingPathComponent(outName)
        let widths = safeWidth > 360 ? [safeWidth, 360] : [safeWidth]
        let top = options.topCaption.trimmingCharacters(in: .whitespacesAndNewlines)
        let bot = options.bottomCaption.trimmingCharacters(in: .whitespacesAndNewlines)
        var lastBytes = 0
        for (idx, width) in widths.enumerated() {
            let res = try await encodePass(
                asset: asset, outURL: outURL, outName: outName, start: safeStart, duration: safeDur,
                fps: idx == 0 ? safeFPS : min(safeFPS, 8.0), maxWidth: width, top: top, bottom: bot,
                onProgress: onProgress
            )
            lastBytes = res.byteCount
            if res.byteCount <= options.maxOutputBytes || idx == widths.count - 1 {
                if res.byteCount > options.maxOutputBytes * 2 { throw TMVideoToGifError.outputTooLarge(res.byteCount) }
                return res
            }
        }
        throw TMVideoToGifError.outputTooLarge(lastBytes)
    }

    private static func encodePass(
        asset: AVURLAsset, outURL: URL, outName: String, start: Double, duration: Double,
        fps: Double, maxWidth: Int, top: String, bottom: String, onProgress: @escaping @Sendable (Double) -> Void
    ) async throws -> Output {
        let count = max(2, min(240, Int((duration * fps).rounded())))
        let delay = max(0.04, 1.0 / fps)
        let gen = AVAssetImageGenerator(asset: asset)
        gen.appliesPreferredTrackTransform = true
        gen.maximumSize = CGSize(width: maxWidth, height: maxWidth)
        let tol = CMTime(seconds: delay * 0.4, preferredTimescale: 600)
        gen.requestedTimeToleranceBefore = tol
        gen.requestedTimeToleranceAfter = tol
        let frameProps = [
            kCGImagePropertyGIFDictionary: [kCGImagePropertyGIFDelayTime: delay, kCGImagePropertyGIFUnclampedDelayTime: delay],
        ] as CFDictionary
        var dest: CGImageDestination?
        var added = 0
        var outW = 0
        var outH = 0
        for i in 0..<count {
            if Task.isCancelled { throw CancellationError() }
            if let (img, _) = try? await gen.image(at: CMTime(seconds: start + Double(i) * delay, preferredTimescale: 600)) {
                autoreleasepool {
                    let frame = renderCaptionIfNeeded(img, top: top, bottom: bottom)
                    if dest == nil {
                        dest = CGImageDestinationCreateWithURL(outURL as CFURL, UTType.gif.identifier as CFString, count, nil)
                        if let d = dest {
                            let loopProps = [kCGImagePropertyGIFDictionary: [kCGImagePropertyGIFLoopCount: 0]] as CFDictionary
                            CGImageDestinationSetProperties(d, loopProps)
                        }
                        outW = frame.width
                        outH = frame.height
                    }
                    if let d = dest {
                        CGImageDestinationAddImage(d, frame, frameProps)
                        added += 1
                    }
                }
            }
            onProgress(Double(i + 1) / Double(count) * 0.9)
        }
        guard added > 0, let d = dest else { throw TMVideoToGifError.noFramesExtracted }
        guard CGImageDestinationFinalize(d) else { throw TMVideoToGifError.encoderFailed }
        onProgress(1.0)
        let size = (try FileManager.default.attributesOfItem(atPath: outURL.path)[.size] as? NSNumber)?.intValue ?? 0
        return Output(fileURL: outURL, fileName: outName, byteCount: size, frameCount: added, width: outW, height: outH)
    }

    private static func renderCaptionIfNeeded(_ image: CGImage, top: String, bottom: String) -> CGImage {
        guard !top.isEmpty || !bottom.isEmpty else { return image }
        let (w, h) = (image.width, image.height)
        guard let ctx = CGContext(
            data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ) else { return image }
        ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
        ctx.textMatrix = .identity
        let fontSize = max(16.0, min(36.0, CGFloat(w) * 0.068))
        let font = CTFontCreateWithName("Impact" as CFString, fontSize, nil)
        var align = CTTextAlignment.center
        var lineBreak = CTLineBreakMode.byWordWrapping
        let para = withUnsafeBytes(of: &align) { aBuf in
            withUnsafeBytes(of: &lineBreak) { lBuf in
                let settings = [
                    CTParagraphStyleSetting(spec: .alignment, valueSize: 1, value: aBuf.baseAddress!),
                    CTParagraphStyleSetting(spec: .lineBreakMode, valueSize: 1, value: lBuf.baseAddress!),
                ]
                return CTParagraphStyleCreate(settings, settings.count)
            }
        }
        let attrs: [CFString: Any] = [
            kCTFontAttributeName: font,
            kCTForegroundColorAttributeName: CGColor.white,
            kCTStrokeColorAttributeName: CGColor.black,
            kCTStrokeWidthAttributeName: -4.5 as CFNumber,
            kCTParagraphStyleAttributeName: para,
        ]
        let padX = CGFloat(w) * 0.05
        let boxW = CGFloat(w) * 0.9
        let maxH = CGFloat(h) * 0.35
        for (text, isTop) in [(top, true), (bottom, false)] where !text.isEmpty {
            let cfStr = CFAttributedStringCreate(nil, text.uppercased() as CFString, attrs as CFDictionary)!
            let setter = CTFramesetterCreateWithAttributedString(cfStr)
            let fit = CTFramesetterSuggestFrameSizeWithConstraints(setter, CFRange(), nil, CGSize(width: boxW, height: maxH), nil)
            let boxH = min(maxH, fit.height + 6)
            let y = isTop ? CGFloat(h) - boxH - 10 : 10
            let path = CGPath(rect: CGRect(x: padX, y: y, width: boxW, height: boxH), transform: nil)
            let frame = CTFramesetterCreateFrame(setter, CFRange(), path, nil)
            CTFrameDraw(frame, ctx)
        }
        return ctx.makeImage() ?? image
    }
}

// MARK: - Visa TAP Verification Card (Inspector + Agents & Setup)

struct TMTapVerificationCard: View {
    @Bindable var store: TaskmarketStore
    @Binding var externalURL: URL?
    var retainTaskIDOnSwitch: String? = nil

    @State private var showImportForm = false
    @State private var importPem = ""
    @State private var importKeyID = ""
    @State private var importAgent = ""

    var body: some View {
        let tap = store.tapStatus
        let onTempo = tap?.tapSupportedOnChain ?? (
            store.activeChainID == TaskmarketNetwork.tempo.rawValue
                || store.activeChainID == TaskmarketNetwork.tempoModerato.rawValue
        )
        TMSurface {
            VStack(alignment: .leading, spacing: 8) {
                AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                    HStack(spacing: 6) {
                        Image(systemName: tap?.readyToSign == true ? "checkmark.seal.fill" : "person.badge.shield.checkmark")
                            .foregroundStyle(tap?.readyToSign == true ? Color.green : Color.accentColor)
                        Text("Visa TAP Agent Verification").font(.callout.weight(.semibold))
                    }
                } trailing: {
                    TMFlowLayout(spacing: 6) {
                        if store.tapLoading { ProgressView().controlSize(.small) }
                        if onTempo {
                            Button("Check Status") { Task { await store.refreshTapStatus(refreshRemote: true) } }
                                .tmPushButton(size: .mini).disabled(store.tapLoading || store.walletAddr == nil)
                        }
                    }
                }
                if !onTempo {
                    AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                        Text("Visa TAP runs on Tempo networks (Tempo Mainnet 4217 / Moderato 42431).")
                            .font(.caption).foregroundStyle(.secondary).tmWrapText()
                    } trailing: {
                        Button("Switch to Tempo Mainnet") {
                            Task { await store.switchNetwork(to: .tempo, retainTaskID: retainTaskIDOnSwitch) }
                        }.tmPrimaryButton()
                    }
                } else if !store.vaultWalletSealed {
                    AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                        Text("Set up a Taskmarket vault wallet first, then enroll a local P-256 Visa TAP key.")
                            .font(.caption).foregroundStyle(.secondary).tmWrapText()
                    } trailing: {
                        Button("Set Up Wallet…") { store.openTour() }.tmPrimaryButton()
                    }
                } else if let tap, tap.readyToSign {
                    let shortKey = TMH.shortMiddle(tap.keyId ?? "key", head: 10, tail: 6)
                    Text(verbatim: "Verified on Tempo · Key \(shortKey) · RFC 9421 signing runs automatically on TAP bounties.")
                        .font(.caption).foregroundStyle(.secondary).tmWrapText()
                    Button("Remove Local Key", role: .destructive) { Task { await store.removeTapKey() } }
                        .tmPushButton(size: .mini).disabled(store.tapLoading)
                } else if let sess = tap?.pendingSession {
                    let cardHint = sess.reusableCard?.last4.map { " (\(sess.reusableCard?.brand ?? "Card") •••• \($0))" } ?? ""
                    Text(
                        verbatim: "Hosted Visa card & bank check pending\(cardHint). "
                            + "Complete it in your browser (no charge), then return here."
                    )
                    .font(.caption).foregroundStyle(.orange).tmWrapText()
                    if let msg = TMH.nonEmpty(sess.message) {
                        Text(verbatim: msg).font(.caption2).foregroundStyle(.secondary).tmWrapText()
                    }
                    TMFlowLayout(spacing: 8) {
                        if let url = TMH.safeHttpsURL(sess.verificationUrl) {
                            Button("Open Visa Verification Link ↗") { externalURL = url }.tmPrimaryButton()
                        }
                        Button("Check Verification Status") { Task { await store.pollTapEnrolment() } }
                            .tmPushButton().disabled(store.tapLoading)
                        Button("Start Over") { Task { await store.enrolTapKey() } }
                            .tmPushButton().disabled(store.tapLoading)
                    }
                } else {
                    Text(
                        "Generates a local ECDSA P-256 key sealed in Keychain, opens Visa's zero-charge card check "
                            + "if needed, and signs TAP bounties automatically."
                    ).font(.caption).foregroundStyle(.secondary).tmWrapText()
                    if let err = TMH.nonEmpty(tap?.error) {
                        Text(verbatim: err).font(.caption2).foregroundStyle(.orange).tmWrapText()
                    }
                    TMFlowLayout(spacing: 8) {
                        Button("Verify with Visa TAP…") {
                            Task { if let url = await store.enrolTapKey() { externalURL = url } }
                        }.tmPrimaryButton().disabled(store.tapLoading || store.isBusy)
                        Button(showImportForm ? "Hide Import" : "Import Existing TAP Key…") {
                            showImportForm.toggle()
                        }.tmPushButton().disabled(store.tapLoading)
                    }
                }
                if showImportForm {
                    Divider()
                    VStack(alignment: .leading, spacing: 6) {
                        Text("Import Existing P-256 TAP Key").font(.caption.weight(.semibold))
                        TMLabeledInput("Key ID", text: $importKeyID, placeholder: "key_...", width: 220, maxWidth: 340)
                        TMLabeledInput(
                            "Signature Agent (optional)", text: $importAgent,
                            placeholder: "https://taskmarket.dev", width: 220, maxWidth: 340
                        )
                        Text("Private Key PEM (PKCS#8 or SEC1 P-256)").font(.caption2).foregroundStyle(.secondary)
                        TMEditorBox(text: $importPem, minHeight: 72)
                        HStack {
                            Spacer()
                            Button("Seal & Verify Key") {
                                let pem = importPem
                                let kid = importKeyID
                                let agent = importAgent
                                Task {
                                    if await store.importTapKey(pem: pem, keyID: kid, signatureAgent: agent) {
                                        importPem = ""
                                        importKeyID = ""
                                        importAgent = ""
                                        showImportForm = false
                                    }
                                }
                            }
                            .tmPrimaryButton()
                            .disabled(TMH.nonEmpty(importPem) == nil || TMH.nonEmpty(importKeyID) == nil || store.tapLoading)
                        }
                    }
                }
            }
        }
    }
}

// MARK: - Guided Multi-Artifact Bounty Entry & Meme GIF Studio Sheet

struct TMBountyEntryComposerSheet: View {
    @Bindable var store: TaskmarketStore
    let taskID: String
    let taskTitle: String
    let isFreeSubmit: Bool
    let requiresTap: Bool
    let expectsGif: Bool

    @State private var includeEntryMarkdown = true
    @State private var eventTopic = ""
    @State private var newsSourceURL = ""
    @State private var punchline = ""
    @State private var toolsUsed = "Cloak Local AI + Video-to-GIF Studio"
    @State private var freeformMarkdown = ""
    @State private var useFreeformMarkdown = false
    @State private var mediaURL: URL?
    @State private var mediaPreviewData: Data?
    @State private var mediaMimeType = "image/gif"
    @State private var mediaByteCount = 0
    @State private var sourceVideoURL: URL?
    @State private var gifStartSecs = "0"
    @State private var gifDurationSecs = "8"
    @State private var gifFPS: Double = 10
    @State private var gifWidth = 480
    @State private var topCaption = ""
    @State private var bottomCaption = ""
    @State private var convertingVideo = false
    @State private var convertProgress: Double = 0
    @State private var convertError: String?
    @State private var submitting = false
    @State private var localError: String?

    private var assembledMarkdown: String {
        if useFreeformMarkdown { return freeformMarkdown }
        var lines = ["# \(TMH.nonEmpty(punchline) ?? "Meme Bounty Entry")", ""]
        if let m = mediaURL {
            lines.append("**Media:** attached as `\(m.lastPathComponent)` (\(CloakByteFormat.string(UInt64(max(0, mediaByteCount)))))")
        }
        if let ev = TMH.nonEmpty(eventTopic) { lines.append("**Current event:** \(ev)") }
        if let src = TMH.nonEmpty(newsSourceURL) { lines.append("**News link:** \(src)") }
        if let joke = TMH.nonEmpty(punchline) { lines.append("**Punchline:** \(joke)") }
        if let tools = TMH.nonEmpty(toolsUsed) { lines.append("**Tools:** \(tools)") }
        lines.append("")
        return lines.joined(separator: "\n")
    }
    private var canSubmit: Bool {
        ((includeEntryMarkdown && TMH.nonEmpty(assembledMarkdown) != nil) || mediaURL != nil)
            && !convertingVideo && !submitting && !store.isBusy
    }

    var body: some View {
        ActionSheetChrome(
            title: "Compose Bounty Entry", subtitle: taskTitle, symbol: "sparkles.rectangle.stack",
            width: 780, minWidth: 360, minHeight: 500, height: 660,
            onDismissRequest: { if !convertingVideo && !submitting { store.activeSheet = nil } }
        ) {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    if let err = localError ?? store.errorText {
                        InlineNoticeBanner(err, tone: .blocked, onDismiss: {
                            localError = nil
                            store.errorText = nil
                        })
                    }
                    if requiresTap && store.tapStatus?.readyToSign != true {
                        InlineNoticeBanner(
                            "Visa TAP verification is required before this bounty accepts submissions. Complete TAP verification first.",
                            tone: .attention, symbol: "person.badge.shield.checkmark"
                        )
                    }
                    TMSurface {
                        VStack(alignment: .leading, spacing: 8) {
                            AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                                Toggle("Include `entry.md` write-up (final)", isOn: $includeEntryMarkdown)
                                    .font(.callout.weight(.semibold))
                            } trailing: {
                                if includeEntryMarkdown {
                                    Button(useFreeformMarkdown ? "Structured Fields" : "Edit Raw Markdown") {
                                        if !useFreeformMarkdown { freeformMarkdown = assembledMarkdown }
                                        useFreeformMarkdown.toggle()
                                    }.tmPushButton(size: .mini)
                                }
                            }
                            if includeEntryMarkdown {
                                if useFreeformMarkdown {
                                    TMEditorBox(text: $freeformMarkdown, minHeight: 130)
                                } else {
                                    TMFlowLayout(spacing: 10) {
                                        TMLabeledInput(
                                            "Current Event & Date", text: $eventTopic, placeholder: "Last 7 days",
                                            width: 280, maxWidth: 340
                                        )
                                        TMLabeledInput(
                                            "News Source URL", text: $newsSourceURL, placeholder: "https://...",
                                            width: 280, maxWidth: 340
                                        )
                                    }
                                    TMLabeledInput(
                                        "One-Sentence Joke / Caption", text: $punchline,
                                        placeholder: "The punchline that beats existing entries", width: 340, maxWidth: 680
                                    )
                                    TMLabeledInput(
                                        "Tools & Models Used", text: $toolsUsed,
                                        placeholder: "Seedance / Veo + Cloak GIF Studio", width: 320, maxWidth: 500
                                    )
                                }
                            }
                        }
                    }
                    TMSurface {
                        VStack(alignment: .leading, spacing: 10) {
                            AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                                Label("Media Attachment & Video-to-GIF Studio", systemImage: "film.stack")
                                    .font(.callout.weight(.semibold))
                            } trailing: {
                                TMFlowLayout(spacing: 6) {
                                    Button("Choose GIF / Image…") { pickMediaFile(videoOnly: false) }.tmPushButton()
                                    Button("Convert Video (.mp4/.mov) → Meme GIF…") { pickMediaFile(videoOnly: true) }.tmPrimaryButton()
                                }
                            }
                            if let videoURL = sourceVideoURL {
                                VStack(alignment: .leading, spacing: 8) {
                                    Text(verbatim: "Source video: \(videoURL.lastPathComponent)")
                                        .font(.caption.weight(.medium)).foregroundStyle(.secondary)
                                    TMFlowLayout(spacing: 10) {
                                        TMLabeledInput("Start (s)", text: $gifStartSecs, placeholder: "0", width: 70)
                                        TMLabeledInput("Duration (<=29s)", text: $gifDurationSecs, placeholder: "8", width: 105)
                                        TMLabeledPicker("FPS", selection: $gifFPS) {
                                            Text("8 fps").tag(8.0)
                                            Text("10 fps").tag(10.0)
                                            Text("12 fps").tag(12.0)
                                        }
                                        TMLabeledPicker("Width", selection: $gifWidth) {
                                            Text("360 px").tag(360)
                                            Text("480 px").tag(480)
                                            Text("640 px").tag(640)
                                        }
                                    }
                                    TMFlowLayout(spacing: 10) {
                                        TMLabeledInput(
                                            "Top Meme Caption", text: $topCaption, placeholder: "WHEN THE AGENT...",
                                            width: 280, maxWidth: 330
                                        )
                                        TMLabeledInput(
                                            "Bottom Meme Caption", text: $bottomCaption, placeholder: "STILL WINS $100 OUSD",
                                            width: 280, maxWidth: 330
                                        )
                                    }
                                    if let cerr = convertError { InlineNoticeBanner(cerr, tone: .blocked) }
                                    HStack(spacing: 10) {
                                        Button(convertingVideo ? "Converting Locally…" : "Generate Animated GIF") {
                                            Task { await runVideoToGif(videoURL) }
                                        }.tmPrimaryButton().disabled(convertingVideo)
                                        if convertingVideo {
                                            ProgressView(value: convertProgress).frame(width: 140)
                                            Text(verbatim: "\(Int((convertProgress * 100).rounded()))%")
                                                .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                                        }
                                    }
                                }
                                .padding(10)
                                .background(Color.primary.opacity(0.035), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                            }
                            if expectsGif, let url = mediaURL, url.pathExtension.lowercased() != "gif" {
                                InlineNoticeBanner(
                                    "This bounty asks for an animated GIF. Use “Convert Video → Meme GIF” above or pick a .gif file.",
                                    tone: .attention, symbol: "exclamationmark.triangle.fill"
                                )
                            }
                            if let mURL = mediaURL {
                                VStack(alignment: .leading, spacing: 6) {
                                    AdaptiveSplitRow(spacing: 8, trailingWrap: .trailing) {
                                        let sizeLabel = CloakByteFormat.string(UInt64(max(0, mediaByteCount)))
                                        Text(verbatim: "Attached: \(mURL.lastPathComponent) · \(sizeLabel) · \(mediaMimeType)")
                                            .font(.caption.weight(.medium).monospacedDigit())
                                    } trailing: {
                                        Button("Remove", role: .destructive) {
                                            mediaURL = nil
                                            mediaPreviewData = nil
                                            mediaByteCount = 0
                                        }.tmPushButton(size: .mini)
                                    }
                                    if let data = mediaPreviewData {
                                        let previewBg = RoundedRectangle(cornerRadius: 8, style: .continuous)
                                        TMAnimatedRasterView(data: data)
                                            .frame(maxWidth: .infinity, minHeight: 160, maxHeight: 260)
                                            .background(Color.black.opacity(0.06), in: previewBg)
                                    }
                                }
                            } else {
                                Text("Attach a `.gif` or convert any `.mp4`/`.mov` clip directly on this Mac with zero external tools.")
                                    .font(.caption).foregroundStyle(.secondary)
                            }
                        }
                    }
                }
                .padding(18).frame(maxWidth: .infinity, alignment: .leading)
            }
        } footer: {
            Button("Cancel") { store.activeSheet = nil }
                .keyboardShortcut(.cancelAction).disabled(convertingVideo || submitting).fixedSize()
            if convertingVideo || submitting || store.isBusy { ProgressView().controlSize(.small) }
            Spacer(minLength: 4)
            let submitLabel = isFreeSubmit
                ? (requiresTap ? "Review & Submit (Free · TAP Signed)…" : "Review & Submit (Free)…")
                : (requiresTap ? "Review & Submit (TAP Signed)…" : "Review & Submit…")
            Button(submitLabel) { Task { await submitBundle() } }
                .buttonStyle(.cloakProminent).fixedSize().disabled(!canSubmit)
        }
        .modalEditingGuard(convertingVideo || submitting || mediaURL != nil || TMH.nonEmpty(punchline) != nil)
    }

    private func pickMediaFile(videoOnly: Bool) {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.allowsMultipleSelection = false
        panel.allowedContentTypes = videoOnly
            ? [.mpeg4Movie, .quickTimeMovie, .movie, .video]
            : [.gif, .png, .jpeg, .webP, .mpeg4Movie, .quickTimeMovie]
        panel.begin { response in
            guard response == .OK, let url = panel.url else { return }
            if ["mp4", "mov", "m4v", "webm"].contains(url.pathExtension.lowercased()) {
                sourceVideoURL = url
                convertError = nil
            } else {
                attachRasterFile(url)
            }
        }
    }

    private func attachRasterFile(_ url: URL) {
        let maxRasterBytes = 15 * 1024 * 1024
        if let fileSize = (try? url.resourceValues(forKeys: [.fileSizeKey]))?.fileSize, fileSize > maxRasterBytes {
            localError = "Image exceeds the 15 MB attachment limit (\(CloakByteFormat.string(UInt64(fileSize))))."
            return
        }
        guard let data = try? Data(contentsOf: url), data.count <= maxRasterBytes else {
            localError = "Could not read \(url.lastPathComponent) (or file exceeds 15 MB)."
            return
        }
        mediaURL = url
        mediaPreviewData = data
        mediaByteCount = data.count
        mediaMimeType = UTType(filenameExtension: url.pathExtension)?.preferredMIMEType ?? "image/gif"
        localError = nil
    }

    private func runVideoToGif(_ videoURL: URL) async {
        convertingVideo = true
        convertProgress = 0.02
        convertError = nil
        let opts = TMVideoToGifConverter.Options(
            startSeconds: Double(gifStartSecs) ?? 0, durationSeconds: Double(gifDurationSecs) ?? 8,
            fps: gifFPS, maxWidth: gifWidth, topCaption: topCaption, bottomCaption: bottomCaption
        )
        let outDir = store.workspaceURL(for: taskID)
        do {
            let output = try await Task.detached(priority: .userInitiated) {
                try await TMVideoToGifConverter.convert(sourceURL: videoURL, outputDirectory: outDir, options: opts) { p in
                    Task { @MainActor in convertProgress = p }
                }
            }.value
            attachRasterFile(output.fileURL)
            let outSz = CloakByteFormat.string(UInt64(output.byteCount))
            store.notice = "Created \(output.fileName) (\(outSz), \(output.frameCount) frames, \(output.width)×\(output.height))."
        } catch {
            convertError = error.localizedDescription
        }
        convertingVideo = false
    }

    private func submitBundle() async {
        submitting = true
        localError = nil
        defer { submitting = false }
        await store.submitBountyEntryBundle(
            taskID: taskID, entryMarkdown: includeEntryMarkdown ? assembledMarkdown : nil,
            mediaURL: mediaURL, mediaMimeType: mediaMimeType, isFreeSubmit: isFreeSubmit
        )
    }
}
