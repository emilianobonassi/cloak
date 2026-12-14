import AVFoundation
import CloakControl
import CoreGraphics
import CoreText
import Foundation
import ImageIO
import UniformTypeIdentifiers
import simd

public enum CloakShareRenderError: Error, LocalizedError, Sendable {
    case contextCreationFailed, pngEncodingFailed, pixelBufferFailed
    case writerSetupFailed(String)
    public var errorDescription: String? {
        switch self {
        case .contextCreationFailed: "Could not allocate graphics context for share render."
        case .pngEncodingFailed: "Could not encode share card PNG."
        case .writerSetupFailed(let detail): "Could not initialize MP4 encoder: \(detail)"
        case .pixelBufferFailed: "Could not allocate video frame buffer."
        }
    }
}

/// Native local renderer for 1200×630 PNG social cards and 1080×1350 30fps H.264 MP4 Cloak Films.
public enum CloakShareRenderer {
    public static let cardSize = CGSize(width: 1200, height: 630)
    public static let filmSize = CGSize(width: 1080, height: 1350)

    private enum Palette {
        static let bg = CGColor(srgbRed: 0.067, green: 0.067, blue: 0.063, alpha: 1)
        static let stripBg = CGColor(srgbRed: 0.110, green: 0.110, blue: 0.102, alpha: 1)
        static let hairline = CGColor(srgbRed: 0.180, green: 0.176, blue: 0.161, alpha: 1)
        static let gridLine = CGColor(srgbRed: 0.135, green: 0.135, blue: 0.125, alpha: 0.7)
        static let textPrimary = CGColor(srgbRed: 0.898, green: 0.890, blue: 0.824, alpha: 1)
        static let textMuted = CGColor(srgbRed: 0.604, green: 0.596, blue: 0.549, alpha: 1)
        static let gold = CGColor(srgbRed: 0.961, green: 0.784, blue: 0.298, alpha: 1)
        static let helix = CGColor(srgbRed: 0.176, green: 0.831, blue: 0.749, alpha: 1)
        static let sheet = CGColor(srgbRed: 0.376, green: 0.647, blue: 0.980, alpha: 1)
        static let loop = CGColor(srgbRed: 0.722, green: 0.710, blue: 0.659, alpha: 1)
        static let darkInk = CGColor(srgbRed: 0.067, green: 0.067, blue: 0.063, alpha: 1)
        static func accent(for sphere: CloakShareSphere, alpha: Double = 1.0) -> CGColor {
            let c = sphere.accentRGB
            return CGColor(srgbRed: c.r, green: c.g, blue: c.b, alpha: alpha)
        }
    }

    private struct TextStyle {
        var size: CGFloat
        var bold = false
        var mono = false
        var color: CGColor = Palette.textPrimary
        var align: CTTextAlignment = .left
    }

    public static func ownerOnlyTempDirectory() throws -> URL {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("cloak-share-films-\(getuid())", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: dir.path)
        return dir
    }

    public static func renderCardPNG(artifact: CloakShareArtifact, options: CloakSharePrivacyOptions = .init()) throws -> Data {
        let w = Int(cardSize.width), h = Int(cardSize.height)
        guard let ctx = CGContext(
            data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
            space: CGColorSpace(name: CGColorSpace.sRGB)!,
            bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
        ) else { throw CloakShareRenderError.contextCreationFailed }
        drawFrame(in: ctx, size: cardSize, artifact: artifact, options: options, progress: 1.0, vertical: false)
        guard let cgImage = ctx.makeImage() else { throw CloakShareRenderError.pngEncodingFailed }
        let data = NSMutableData()
        guard let dest = CGImageDestinationCreateWithData(data, UTType.png.identifier as CFString, 1, nil) else {
            throw CloakShareRenderError.pngEncodingFailed
        }
        CGImageDestinationAddImage(dest, cgImage, nil)
        guard CGImageDestinationFinalize(dest) else { throw CloakShareRenderError.pngEncodingFailed }
        return data as Data
    }

    public static func renderFilmMP4(
        artifact: CloakShareArtifact, options: CloakSharePrivacyOptions = .init(),
        durationSeconds: Double? = nil, fps: Int32 = 30, outputURL: URL? = nil
    ) async throws -> URL {
        let targetURL = try outputURL ?? ownerOnlyTempDirectory().appendingPathComponent("\(artifact.filenameStem)-\(UUID().uuidString.prefix(6)).mp4")
        if FileManager.default.fileExists(atPath: targetURL.path) { try FileManager.default.removeItem(at: targetURL) }

        let safeFPS = max(Int32(1), min(fps, Int32(60)))
        let defaultDur: Double = if case .protein3D = artifact.visual { 6.0 } else { 5.0 }
        let duration = durationSeconds.flatMap { $0.isFinite ? min(max($0, 0.3), 30.0) : nil } ?? defaultDur
        let totalFrames = safeInt(duration * Double(safeFPS), min: 6, max: 1800)
        let w = Int(filmSize.width), h = Int(filmSize.height)

        let writer: AVAssetWriter
        do { writer = try AVAssetWriter(outputURL: targetURL, fileType: .mp4) }
        catch { throw CloakShareRenderError.writerSetupFailed(error.localizedDescription) }
        writer.shouldOptimizeForNetworkUse = true

        let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: w, AVVideoHeightKey: h,
            AVVideoCompressionPropertiesKey: [AVVideoAverageBitRateKey: 4_800_000, AVVideoProfileLevelKey: AVVideoProfileLevelH264HighAutoLevel],
        ])
        input.expectsMediaDataInRealTime = false
        let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            kCVPixelBufferWidthKey as String: w, kCVPixelBufferHeightKey as String: h,
            kCVPixelBufferCGImageCompatibilityKey as String: true, kCVPixelBufferCGBitmapContextCompatibilityKey as String: true,
        ])
        guard writer.canAdd(input) else { throw CloakShareRenderError.writerSetupFailed("Cannot attach H.264 input") }
        writer.add(input)
        guard writer.startWriting() else { throw CloakShareRenderError.writerSetupFailed(writer.error?.localizedDescription ?? "startWriting failed") }
        writer.startSession(atSourceTime: .zero)
        guard let pool = adaptor.pixelBufferPool else {
            writer.cancelWriting()
            try? FileManager.default.removeItem(at: targetURL)
            throw CloakShareRenderError.pixelBufferFailed
        }

        let colorSpace = CGColorSpace(name: CGColorSpace.sRGB)!
        let bitmapInfo = CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
        do {
            for frameIdx in 0..<totalFrames {
                try Task.checkCancellation()
                while !input.isReadyForMoreMediaData {
                    try Task.checkCancellation()
                    try await Task.sleep(for: .milliseconds(4))
                }
                var maybeBuffer: CVPixelBuffer?
                guard CVPixelBufferPoolCreatePixelBuffer(nil, pool, &maybeBuffer) == kCVReturnSuccess, let pb = maybeBuffer else {
                    throw CloakShareRenderError.pixelBufferFailed
                }
                CVPixelBufferLockBaseAddress(pb, [])
                if let base = CVPixelBufferGetBaseAddress(pb),
                   let ctx = CGContext(data: base, width: w, height: h, bitsPerComponent: 8, bytesPerRow: CVPixelBufferGetBytesPerRow(pb), space: colorSpace, bitmapInfo: bitmapInfo)
                {
                    let t = totalFrames > 1 ? Double(frameIdx) / Double(totalFrames - 1) : 1.0
                    drawFrame(in: ctx, size: filmSize, artifact: artifact, options: options, progress: t, vertical: true)
                }
                CVPixelBufferUnlockBaseAddress(pb, [])
                guard adaptor.append(pb, withPresentationTime: CMTime(value: CMTimeValue(frameIdx), timescale: safeFPS)) else {
                    throw CloakShareRenderError.writerSetupFailed(writer.error?.localizedDescription ?? "append frame \(frameIdx) failed")
                }
            }
            input.markAsFinished()
            await writer.finishWriting()
            guard writer.status == .completed else {
                throw CloakShareRenderError.writerSetupFailed(writer.error?.localizedDescription ?? "finishWriting failed")
            }
            return targetURL
        } catch {
            writer.cancelWriting()
            try? FileManager.default.removeItem(at: targetURL)
            throw error
        }
    }

    // MARK: - Unified Obsidian Frame Layout

    private static func drawFrame(in ctx: CGContext, size: CGSize, artifact: CloakShareArtifact, options: CloakSharePrivacyOptions, progress: Double, vertical: Bool) {
        ctx.saveGState()
        ctx.translateBy(x: 0, y: size.height)
        ctx.scaleBy(x: 1, y: -1)
        let border: CGFloat = vertical ? 26 : 18, footerH: CGFloat = vertical ? 74 : 52, accent = Palette.accent(for: artifact.sphere)
        ctx.setFillColor(accent)
        ctx.fill(CGRect(origin: .zero, size: size))
        let inner = CGRect(x: border, y: border, width: size.width - border * 2, height: size.height - border - footerH)
        ctx.setFillColor(Palette.bg)
        ctx.fill(inner)

        ctx.setStrokeColor(Palette.gridLine)
        ctx.setLineWidth(1)
        let cols = vertical ? 4 : 6
        for i in 1..<cols {
            let x = inner.minX + inner.width * CGFloat(i) / CGFloat(cols)
            ctx.move(to: CGPoint(x: x, y: inner.minY))
            ctx.addLine(to: CGPoint(x: x, y: inner.maxY))
        }
        ctx.strokePath()

        let padX: CGFloat = vertical ? 52 : 44, padTop: CGFloat = vertical ? 48 : 34
        let stripH: CGFloat = artifact.stripItems.isEmpty ? 0 : (vertical ? 132 : 88)
        let x0 = inner.minX + padX, w = inner.width - padX * 2

        drawText(artifact.eyebrow, in: ctx, x: x0, y: inner.minY + padTop, w: w * 0.72, style: .init(size: vertical ? 22 : 16, bold: true, mono: true, color: accent))
        drawText(artifact.sphere.label, in: ctx, x: x0 + w * 0.72, y: inner.minY + padTop, w: w * 0.28, style: .init(size: vertical ? 20 : 14, bold: true, mono: true, color: Palette.textMuted, align: .right))
        let titleY = inner.minY + padTop + (vertical ? 42 : 28)
        drawText(artifact.title, in: ctx, x: x0, y: titleY, w: w, style: .init(size: vertical ? 50 : 36, bold: true))
        let subY = titleY + (vertical ? 68 : 48)
        drawText(artifact.subtitle, in: ctx, x: x0, y: subY, w: w, style: .init(size: vertical ? 24 : 18, color: Palette.textMuted))

        let stageTop = subY + (vertical ? 54 : 38)
        let stageRect = CGRect(x: x0, y: stageTop, width: w, height: max(120, inner.maxY - stripH - (vertical ? 32 : 20) - stageTop))
        drawLine(in: ctx, from: CGPoint(x: x0, y: stageTop - 16), to: CGPoint(x: x0 + w, y: stageTop - 16), color: Palette.hairline, width: 1.25)

        switch artifact.visual {
        case .bars(let metrics, let badge, let highlight, let caption):
            drawBarsStage(in: ctx, rect: stageRect, metrics: metrics, badge: badge, highlight: highlight, caption: caption, accent: accent, progress: progress, vertical: vertical)
        case .curve(let points, let unitSuffix, let highlight, let redacted, let caption, let goldStyle):
            let lineColor = goldStyle ? Palette.gold : accent
            drawText(options.showDollarAmounts ? highlight : redacted, in: ctx, x: stageRect.minX, y: stageRect.minY + 4, w: stageRect.width, style: .init(size: vertical ? 76 : 50, bold: true, mono: true, color: lineColor))
            drawText(caption, in: ctx, x: stageRect.minX, y: stageRect.minY + (vertical ? 96 : 62), w: stageRect.width, style: .init(size: vertical ? 24 : 16, color: Palette.textMuted))
            let chartTop = stageRect.minY + (vertical ? 168 : 102)
            let chartRect = CGRect(x: stageRect.minX, y: chartTop, width: stageRect.width, height: max(110, stageRect.maxY - chartTop - 16))
            drawTrendCurve(in: ctx, rect: chartRect, points: points, color: lineColor, progress: progress, vertical: vertical, pulseTip: true)
            if !unitSuffix.isEmpty, let lastVal = points.last(where: \.isFinite) {
                drawText("\(safeInt(lastVal).formatted())\(unitSuffix)", in: ctx, x: chartRect.maxX - 240, y: stageRect.minY + (vertical ? 96 : 62), w: 240, style: .init(size: vertical ? 22 : 16, bold: true, mono: true, color: Palette.textMuted, align: .right))
            }
        case .protein3D(let payload):
            drawProtein3DStage(in: ctx, rect: stageRect, payload: payload, accent: accent, progress: progress, vertical: vertical)
        case .receiptGrid(let rows, let sealTitle, let sealSubtitle):
            drawReceiptStage(in: ctx, rect: stageRect, rows: rows.filter { !$0.isSensitiveCost || options.includeCostDetails }, sealTitle: sealTitle, sealSubtitle: sealSubtitle, accent: accent, progress: progress, vertical: vertical)
        case .remoteAutolaunchVideo(let remote):
            drawReceiptStage(in: ctx, rect: stageRect, rows: remote.summaryRows, sealTitle: "Autolaunch Live Replay", sealSubtitle: options.includePublicWallet ? "Public wallet overlay enabled" : "Public market film · regents.sh/autolaunch", accent: accent, progress: progress, vertical: vertical)
        case .cloudProvider(let payload):
            drawCloudProviderStage(in: ctx, rect: stageRect, payload: payload, accent: accent, progress: progress, vertical: vertical)
        }

        if stripH > 0 {
            let strip = CGRect(x: inner.minX, y: inner.maxY - stripH, width: inner.width, height: stripH)
            ctx.setFillColor(Palette.stripBg)
            ctx.fill(strip)
            drawLine(in: ctx, from: CGPoint(x: strip.minX, y: strip.minY), to: CGPoint(x: strip.maxX, y: strip.minY), color: Palette.hairline, width: 1.5)
            let cellW = w / CGFloat(max(1, artifact.stripItems.count))
            for (idx, item) in artifact.stripItems.enumerated() {
                let cx = x0 + CGFloat(idx) * cellW
                drawText(item.label, in: ctx, x: cx, y: strip.minY + (vertical ? 24 : 16), w: cellW - 12, style: .init(size: vertical ? 18 : 13, bold: true, mono: true, color: Palette.textMuted))
                drawText(item.resolvedValue(for: options), in: ctx, x: cx, y: strip.minY + (vertical ? 58 : 40), w: cellW - 12, style: .init(size: vertical ? 28 : 21, bold: true, mono: true))
            }
        }

        // Bottom brand band: URL on left + 13-block Regents Crown logo & "Cloak app on {macOS, Windows, Linux}" on right.
        let bandMidY = size.height - footerH / 2, fSize: CGFloat = vertical ? 22 : 16
        drawText(artifact.footerURLDisplay.uppercased(), in: ctx, x: x0, y: bandMidY - fSize * 0.62, w: w * 0.44, style: .init(size: fSize, bold: true, mono: true, color: Palette.darkInk))
        let brandText = artifact.platform.footerLabel, brandW = measureWidth(brandText, size: fSize, bold: true, mono: false)
        let crownW: CGFloat = vertical ? 32 : 24, crownH = crownW * 0.6, gap: CGFloat = vertical ? 12 : 9, textX = x0 + w - brandW
        let (rects, rx) = RegentsCrownGeometry.blockRects(in: CGRect(x: textX - gap - crownW, y: bandMidY - crownH / 2, width: crownW, height: crownH))
        ctx.setFillColor(Palette.darkInk)
        for block in rects {
            ctx.addPath(CGPath(roundedRect: block, cornerWidth: rx, cornerHeight: rx, transform: nil))
            ctx.fillPath()
        }
        drawText(brandText, in: ctx, x: textX, y: bandMidY - fSize * 0.62, w: brandW + 4, style: .init(size: fSize, bold: true, color: Palette.darkInk))
        ctx.restoreGState()
    }

    // MARK: - Stage Renderers

    private static func drawBarsStage(in ctx: CGContext, rect: CGRect, metrics: [CloakShareMetricBar], badge: String, highlight: String, caption: String, accent: CGColor, progress: Double, vertical: Bool) {
        drawText(highlight, in: ctx, x: rect.minX, y: rect.minY + 4, w: rect.width * 0.68, style: .init(size: vertical ? 78 : 52, bold: true, mono: true))
        drawText(caption, in: ctx, x: rect.minX, y: rect.minY + (vertical ? 96 : 62), w: rect.width * 0.68, style: .init(size: vertical ? 24 : 16, color: Palette.textMuted))
        let badgeW = min(rect.width * 0.34, vertical ? 310 : 250)
        let badgeRect = CGRect(x: rect.maxX - badgeW, y: rect.minY + 12, width: badgeW, height: vertical ? 44 : 34)
        fillStrokeRounded(in: ctx, rect: badgeRect, radius: 10, fill: accent.copy(alpha: 0.16) ?? accent, stroke: accent.copy(alpha: 0.55) ?? accent)
        drawText(badge, in: ctx, x: badgeRect.minX + 12, y: badgeRect.minY + (vertical ? 10 : 7), w: badgeRect.width - 24, style: .init(size: vertical ? 18 : 13, bold: true, mono: true, align: .center))
        drawMetricBars(in: ctx, x: rect.minX, y: rect.minY + (vertical ? 176 : 106), width: rect.width, metrics: Array(metrics.prefix(4)), accent: accent, progress: progress, startDelay: 0.0, rowStep: vertical ? 124 : 62, barHeight: vertical ? 26 : 16, vertical: vertical)
    }

    private static func drawMetricBars(in ctx: CGContext, x: CGFloat, y startY: CGFloat, width: CGFloat, metrics: [CloakShareMetricBar], accent: CGColor, progress: Double, startDelay: Double, rowStep: CGFloat, barHeight: CGFloat, vertical: Bool) {
        for (idx, bar) in metrics.enumerated() {
            let y = startY + CGFloat(idx) * rowStep, localT = easeOutCubic((progress - startDelay - Double(idx) * 0.08) / 0.50)
            drawText(bar.label, in: ctx, x: x, y: y, w: width * 0.55, style: .init(size: vertical ? 23 : 16, color: Palette.textMuted))
            drawText(bar.valueText, in: ctx, x: x + width * 0.55, y: y, w: width * 0.45, style: .init(size: vertical ? 25 : 17, bold: true, mono: true, color: bar.accent ? accent : Palette.textPrimary, align: .right))
            let track = CGRect(x: x, y: y + (vertical ? 38 : 25), width: width, height: barHeight)
            ctx.setFillColor(Palette.stripBg)
            ctx.addPath(CGPath(roundedRect: track, cornerWidth: barHeight / 2, cornerHeight: barHeight / 2, transform: nil))
            ctx.fillPath()
            let fillW = max(barHeight, width * CGFloat(bar.fraction * localT))
            ctx.setFillColor(bar.accent ? accent : Palette.textPrimary.copy(alpha: 0.78) ?? Palette.textPrimary)
            ctx.addPath(CGPath(roundedRect: CGRect(x: track.minX, y: track.minY, width: fillW, height: barHeight), cornerWidth: barHeight / 2, cornerHeight: barHeight / 2, transform: nil))
            ctx.fillPath()
        }
    }

    private static func drawTrendCurve(in ctx: CGContext, rect: CGRect, points: [Double], color: CGColor, progress: Double, vertical: Bool, pulseTip: Bool) {
        for step in 0...3 {
            let gy = rect.minY + rect.height * CGFloat(step) / 3.0
            drawLine(in: ctx, from: CGPoint(x: rect.minX, y: gy), to: CGPoint(x: rect.maxX, y: gy), color: Palette.hairline, width: 1)
        }
        let pts = points.filter(\.isFinite)
        guard pts.count >= 2 else {
            let baseY = rect.maxY - rect.height * 0.28
            drawLine(in: ctx, from: CGPoint(x: rect.minX, y: baseY), to: CGPoint(x: rect.maxX, y: baseY), color: Palette.textMuted.copy(alpha: 0.35) ?? Palette.textMuted, width: 2)
            drawText("NO LOCAL ACTIVITY RECORDED YET", in: ctx, x: rect.minX, y: baseY - (vertical ? 34 : 24), w: rect.width, style: .init(size: vertical ? 18 : 13, bold: true, mono: true, color: Palette.textMuted))
            return
        }
        let loRaw = pts.min() ?? 0, hiRaw = pts.max() ?? 1
        let minV = loRaw * 0.92, maxV = max(minV + 0.001, hiRaw * 1.05), span = max(maxV - minV, 0.001)
        let revealT = easeOutCubic(max(0.08, progress / 0.85))
        let exact = Double(pts.count - 1) * revealT
        let fullIdx = safeInt(floor(exact), min: 0, max: pts.count - 1), frac = max(0.0, min(1.0, exact - Double(fullIdx)))

        func pt(_ i: Int) -> CGPoint {
            let norm = max(0.0, min(1.0, (pts[i] - minV) / span))
            return CGPoint(x: rect.minX + rect.width * CGFloat(i) / CGFloat(pts.count - 1), y: rect.maxY - rect.height * CGFloat(norm))
        }
        var tip = pt(0)
        let line = CGMutablePath(), fill = CGMutablePath()
        line.move(to: tip)
        fill.move(to: CGPoint(x: tip.x, y: rect.maxY))
        fill.addLine(to: tip)
        for i in 1...max(1, fullIdx) where i < pts.count {
            let p = pt(i)
            line.addLine(to: p)
            fill.addLine(to: p)
            tip = p
        }
        if fullIdx + 1 < pts.count, frac > 0.001 {
            let a = pt(fullIdx), b = pt(fullIdx + 1)
            tip = CGPoint(x: a.x + (b.x - a.x) * CGFloat(frac), y: a.y + (b.y - a.y) * CGFloat(frac))
            line.addLine(to: tip)
            fill.addLine(to: tip)
        }
        fill.addLine(to: CGPoint(x: tip.x, y: rect.maxY))
        fill.closeSubpath()
        ctx.setFillColor(color.copy(alpha: 0.16) ?? color)
        ctx.addPath(fill)
        ctx.fillPath()
        ctx.setStrokeColor(color)
        ctx.setLineWidth(vertical ? 5.0 : 3.25)
        ctx.setLineJoin(.round)
        ctx.setLineCap(.round)
        ctx.addPath(line)
        ctx.strokePath()
        if pulseTip {
            let haloR = (vertical ? 18.0 : 12.0) * (1.0 + 0.35 * sin(progress * .pi * 8.0))
            ctx.setFillColor(color.copy(alpha: 0.25) ?? color)
            ctx.fillEllipse(in: CGRect(x: tip.x - haloR, y: tip.y - haloR, width: haloR * 2, height: haloR * 2))
        }
        let dotR: CGFloat = vertical ? 8 : 5.5
        ctx.setFillColor(color)
        ctx.fillEllipse(in: CGRect(x: tip.x - dotR, y: tip.y - dotR, width: dotR * 2, height: dotR * 2))
    }

    private static func drawProtein3DStage(in ctx: CGContext, rect: CGRect, payload: CloakShareProteinPayload, accent: CGColor, progress: Double, vertical: Bool) {
        let viewport = CGRect(x: rect.minX, y: rect.minY, width: rect.width, height: vertical ? rect.height * 0.78 : rect.height)
        let cardPath = CGPath(roundedRect: viewport, cornerWidth: 18, cornerHeight: 18, transform: nil)
        fillStrokeRounded(in: ctx, rect: viewport, radius: 18, fill: CGColor(srgbRed: 0.055, green: 0.075, blue: 0.105, alpha: 1), stroke: accent.copy(alpha: 0.35) ?? accent)

        let (coords, kinds): ([SIMD3<Float>], [UInt8]) = payload.backbone.map {
            let f = $0.frame(atProgress: progress)
            return (f.coords, f.kinds)
        } ?? ParsedPDBBackbone.synthetic(preset: payload.preset, progress: progress)
        let yaw = Float(progress * .pi * 2.0), cy = cos(yaw), sy = sin(yaw), cp = cos(Float(0.32)), sp = sin(Float(0.32))
        let center = CGPoint(x: viewport.midX, y: viewport.midY), scale = min(viewport.width, viewport.height) * 0.058, camDist: Float = 24.0
        struct Atom {
            let pt: CGPoint
            let depth: Float
            let r: CGFloat
            let kind: UInt8
        }
        let projected: [Atom] = coords.indices.map { i in
            let v = coords[i], x1 = v.x * cy + v.z * sy, z1 = -v.x * sy + v.z * cy, y2 = v.y * cp - z1 * sp, z2 = v.y * sp + z1 * cp
            let persp = camDist / max(6.0, camDist - z2)
            return Atom(pt: CGPoint(x: center.x + CGFloat(x1 * persp) * scale, y: center.y - CGFloat(y2 * persp) * scale), depth: z2, r: max(3.5, CGFloat(persp) * (vertical ? 10.5 : 7.5)), kind: i < kinds.count ? kinds[i] : 0)
        }
        let bonds = projected.count >= 2 ? (0..<(projected.count - 1)).map { (a: projected[$0], b: projected[$0 + 1], z: (projected[$0].depth + projected[$0 + 1].depth) * 0.5) }.sorted { $0.z < $1.z } : []

        ctx.saveGState()
        ctx.addPath(cardPath)
        ctx.clip()
        for bond in bonds {
            let depthNorm = Double(min(max((bond.z + 10.0) / 20.0, 0.2), 1.0))
            let base = bond.a.kind == 1 ? Palette.helix : (bond.a.kind == 2 ? Palette.sheet : Palette.loop)
            drawLine(in: ctx, from: bond.a.pt, to: bond.b.pt, color: base.copy(alpha: 0.35 + 0.65 * depthNorm) ?? base, width: (vertical ? 9.0 : 6.0) * CGFloat(0.6 + 0.5 * depthNorm))
            let r = bond.a.r * CGFloat(0.68 + 0.32 * depthNorm)
            ctx.setFillColor(base.copy(alpha: 0.45 + 0.55 * depthNorm) ?? base)
            ctx.fillEllipse(in: CGRect(x: bond.a.pt.x - r, y: bond.a.pt.y - r, width: r * 2, height: r * 2))
            if depthNorm > 0.55 {
                let hr = r * 0.34
                ctx.setFillColor(CGColor(srgbRed: 1, green: 1, blue: 1, alpha: 0.35 * depthNorm))
                ctx.fillEllipse(in: CGRect(x: bond.a.pt.x - r * 0.45, y: bond.a.pt.y - r * 0.45, width: hr * 2, height: hr * 2))
            }
        }
        ctx.restoreGState()
        drawText(payload.offlineBadge.uppercased(), in: ctx, x: viewport.minX + 20, y: viewport.minY + 18, w: viewport.width - 40, style: .init(size: vertical ? 20 : 14, bold: true, mono: true, color: accent))
        drawText("HELIX  ·  SHEET  ·  LOOP", in: ctx, x: viewport.minX + 20, y: viewport.maxY - (vertical ? 36 : 28), w: viewport.width - 40, style: .init(size: vertical ? 17 : 12, bold: true, mono: true, color: Palette.textMuted))

        if vertical && payload.rmsdSeries.count >= 2 {
            let top = viewport.maxY + 24
            drawText("CONFORMATIONAL RMSD TRACE (Å)", in: ctx, x: rect.minX, y: top, w: rect.width, style: .init(size: 18, bold: true, mono: true, color: Palette.textMuted))
            let box = CGRect(x: rect.minX, y: top + 30, width: rect.width, height: max(40, rect.maxY - top - 34))
            drawTrendCurve(in: ctx, rect: box, points: payload.rmsdSeries, color: accent, progress: 1.0, vertical: false, pulseTip: false)
            let cx = box.minX + box.width * CGFloat(progress)
            drawLine(in: ctx, from: CGPoint(x: cx, y: box.minY), to: CGPoint(x: cx, y: box.maxY), color: Palette.textPrimary.copy(alpha: 0.7) ?? Palette.textPrimary, width: 2)
        }
    }

    private static func drawReceiptStage(in ctx: CGContext, rect: CGRect, rows: [CloakShareReceiptRow], sealTitle: String, sealSubtitle: String, accent: CGColor, progress: Double, vertical: Bool) {
        let sealRect = CGRect(x: rect.minX, y: rect.minY + 2, width: rect.width, height: vertical ? 116 : 66)
        fillStrokeRounded(in: ctx, rect: sealRect, radius: 14, fill: accent.copy(alpha: 0.14) ?? accent, stroke: accent.copy(alpha: 0.5) ?? accent)
        drawText(sealTitle, in: ctx, x: sealRect.minX + 24, y: sealRect.minY + (vertical ? 24 : 11), w: sealRect.width - 48, style: .init(size: vertical ? 32 : 21, bold: true))
        drawText(sealSubtitle, in: ctx, x: sealRect.minX + 24, y: sealRect.minY + (vertical ? 68 : 39), w: sealRect.width - 48, style: .init(size: vertical ? 21 : 14, color: Palette.textMuted))
        let visible = Array(rows.prefix(5)), listTop = sealRect.maxY + (vertical ? 30 : 12)
        let rowH: CGFloat = min(vertical ? 104 : 46, max(40, rect.maxY - listTop) / CGFloat(max(1, visible.count)))
        let textOffsetY: CGFloat = max(2, (rowH - (vertical ? 28 : 18)) * 0.35)
        for (idx, row) in visible.enumerated() {
            let alpha = max(0.25, easeOutCubic((progress - Double(idx) * 0.08) / 0.30)), y = listTop + CGFloat(idx) * rowH
            if idx > 0 { drawLine(in: ctx, from: CGPoint(x: rect.minX, y: y), to: CGPoint(x: rect.maxX, y: y), color: Palette.hairline, width: 1) }
            drawText(row.label.uppercased(), in: ctx, x: rect.minX, y: y + textOffsetY + (vertical ? 2 : 1), w: rect.width * 0.42, style: .init(size: vertical ? 20 : 13, bold: true, mono: true, color: Palette.textMuted.copy(alpha: alpha) ?? Palette.textMuted))
            drawText(row.value, in: ctx, x: rect.minX + rect.width * 0.42, y: y + textOffsetY, w: rect.width * 0.58, style: .init(size: vertical ? 26 : 16, bold: true, mono: true, color: Palette.textPrimary.copy(alpha: alpha) ?? Palette.textPrimary, align: .right))
        }
    }

    private static func drawCloudProviderStage(in ctx: CGContext, rect: CGRect, payload: CloakShareCloudProviderPayload, accent: CGColor, progress: Double, vertical: Bool) {
        let side: CGFloat = vertical ? 104 : 72, tile = CGRect(x: rect.minX, y: rect.minY + 4, width: side, height: side)
        fillStrokeRounded(in: ctx, rect: tile, radius: vertical ? 22 : 16, fill: Palette.stripBg, stroke: accent.copy(alpha: 0.48) ?? accent)
        if let data = payload.logoPNGData, let src = CGImageSourceCreateWithData(data as CFData, nil), let cgLogo = CGImageSourceCreateImageAtIndex(src, 0, nil) {
            let drawRect = tile.insetBy(dx: vertical ? 18 : 12, dy: vertical ? 18 : 12)
            ctx.saveGState()
            ctx.translateBy(x: drawRect.minX, y: drawRect.maxY)
            ctx.scaleBy(x: 1, y: -1)
            ctx.draw(cgLogo, in: CGRect(origin: .zero, size: drawRect.size))
            ctx.restoreGState()
        } else {
            drawText(String(payload.providerName.prefix(2)).uppercased(), in: ctx, x: tile.minX, y: tile.midY - (vertical ? 18 : 13), w: tile.width, style: .init(size: vertical ? 32 : 22, bold: true, mono: true, align: .center))
        }
        let factor = easeOutCubic(max(0.05, progress / 0.72))
        let animatedTokens: UInt64 = factor >= 0.999 ? payload.lifetimeTotalTokens : safeUInt64(Double(payload.lifetimeTotalTokens) * factor)
        let infoX = tile.maxX + (vertical ? 26 : 20), infoW = max(120, rect.maxX - infoX)
        drawText(payload.lifetimeTotalTokens > 0 ? animatedTokens.formatted() : "Ready", in: ctx, x: infoX, y: tile.minY + (vertical ? 2 : 0), w: infoW, style: .init(size: vertical ? 58 : 42, bold: true, mono: true))
        let caption = payload.lifetimeTotalTokens > 0 ? "LIFETIME TOKENS · \(payload.storageNote.uppercased())" : "\(payload.privacyTierLabel.uppercased()) · \(payload.storageNote.uppercased())"
        drawText(caption, in: ctx, x: infoX, y: tile.minY + (vertical ? 72 : 50), w: infoW, style: .init(size: vertical ? 18 : 13, bold: true, mono: true, color: accent))

        let bodyTop = tile.maxY + (vertical ? 34 : 20), bodyRect = CGRect(x: rect.minX, y: bodyTop, width: rect.width, height: max(90, rect.maxY - bodyTop - 8))
        if vertical {
            let chartRect = CGRect(x: bodyRect.minX, y: bodyRect.minY, width: bodyRect.width, height: bodyRect.height * 0.50)
            drawTrendCurve(in: ctx, rect: chartRect, points: payload.dailyTrend, color: accent, progress: progress, vertical: true, pulseTip: !payload.dailyTrend.isEmpty)
            let maxPart = Double(max(payload.inputTokens, payload.outputTokens, payload.cachedTokens, 1))
            let bars: [CloakShareMetricBar] = [
                .init("in", label: "Input Tokens", valueText: payload.inputTokens.formatted(), fraction: Double(payload.inputTokens) / maxPart, accent: true),
                .init("out", label: "Output Tokens", valueText: payload.outputTokens.formatted(), fraction: Double(payload.outputTokens) / maxPart),
                .init("cache", label: "Cached Prompt Tokens", valueText: payload.cachedTokens.formatted(), fraction: max(0.05, Double(payload.cachedTokens) / maxPart)),
            ]
            drawMetricBars(in: ctx, x: bodyRect.minX, y: chartRect.maxY + 30, width: bodyRect.width, metrics: bars, accent: accent, progress: progress, startDelay: 0.14, rowStep: 86, barHeight: 18, vertical: true)
        } else {
            drawTrendCurve(in: ctx, rect: bodyRect, points: payload.dailyTrend, color: accent, progress: progress, vertical: false, pulseTip: false)
        }
    }

    // MARK: - Low-Level Drawing & Safe Math Helpers

    private static func safeInt(_ value: Double, min lo: Int = 0, max hi: Int = 1_000_000_000) -> Int {
        guard value.isFinite else { return lo }
        let clamped = Swift.min(Swift.max(value.rounded(), Double(lo)), Double(hi))
        return Int(clamped)
    }

    private static func safeUInt64(_ value: Double) -> UInt64 {
        guard value.isFinite, value > 0 else { return 0 }
        let maxSafe = Double(UInt64.max / 2)
        return value >= maxSafe ? UInt64(maxSafe) : UInt64(value.rounded())
    }

    private static func drawLine(in ctx: CGContext, from a: CGPoint, to b: CGPoint, color: CGColor, width: CGFloat) {
        ctx.setStrokeColor(color)
        ctx.setLineWidth(width)
        ctx.setLineCap(.round)
        ctx.move(to: a)
        ctx.addLine(to: b)
        ctx.strokePath()
    }

    private static func fillStrokeRounded(in ctx: CGContext, rect: CGRect, radius: CGFloat, fill: CGColor, stroke: CGColor) {
        let p = CGPath(roundedRect: rect, cornerWidth: radius, cornerHeight: radius, transform: nil)
        ctx.setFillColor(fill)
        ctx.addPath(p)
        ctx.fillPath()
        ctx.setStrokeColor(stroke)
        ctx.setLineWidth(1.5)
        ctx.addPath(p)
        ctx.strokePath()
    }

    private static func makeFont(size: CGFloat, bold: Bool, mono: Bool) -> CTFont {
        let name = mono ? (bold ? "Menlo-Bold" : "Menlo-Regular") : (bold ? "HelveticaNeue-Bold" : "HelveticaNeue")
        return CTFontCreateWithName(name as CFString, size, nil)
    }

    private static func measureWidth(_ string: String, size: CGFloat, bold: Bool, mono: Bool) -> CGFloat {
        let attrs: [NSAttributedString.Key: Any] = [NSAttributedString.Key(kCTFontAttributeName as String): makeFont(size: size, bold: bold, mono: mono)]
        let line = CTLineCreateWithAttributedString(CFAttributedStringCreate(nil, string as CFString, attrs as CFDictionary)!)
        return CGFloat(CTLineGetTypographicBounds(line, nil, nil, nil))
    }

    private static func drawText(_ string: String, in ctx: CGContext, x: CGFloat, y: CGFloat, w: CGFloat, style: TextStyle) {
        let attrs: [NSAttributedString.Key: Any] = [
            NSAttributedString.Key(kCTFontAttributeName as String): makeFont(size: style.size, bold: style.bold, mono: style.mono),
            NSAttributedString.Key(kCTForegroundColorAttributeName as String): style.color,
        ]
        let line = CTLineCreateWithAttributedString(CFAttributedStringCreate(nil, string as CFString, attrs as CFDictionary)!)
        let truncated: CTLine = {
            guard CTLineGetTypographicBounds(line, nil, nil, nil) > Double(w), w > 20 else { return line }
            let ellip = CTLineCreateWithAttributedString(CFAttributedStringCreate(nil, "…" as CFString, attrs as CFDictionary)!)
            return CTLineCreateTruncatedLine(line, Double(w), .end, ellip) ?? line
        }()
        var ascent: CGFloat = 0
        let lineW = CGFloat(CTLineGetTypographicBounds(truncated, &ascent, nil, nil))
        let drawX = style.align == .right ? x + max(0, w - lineW) : (style.align == .center ? x + max(0, (w - lineW) / 2) : x)
        ctx.saveGState()
        ctx.textMatrix = .identity
        ctx.translateBy(x: drawX, y: y + ascent)
        ctx.scaleBy(x: 1, y: -1)
        CTLineDraw(truncated, ctx)
        ctx.restoreGState()
    }

    private static func easeOutCubic(_ t: Double) -> Double {
        let c = min(max(t, 0.0), 1.0)
        return 1.0 - pow(1.0 - c, 3.0)
    }
}
