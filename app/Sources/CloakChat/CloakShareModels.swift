import CloakControl
import Foundation
import os
import simd

/// Desktop platform label stamped alongside the Regents crown mark on Share Films & Cards.
public enum CloakSharePlatform: String, Sendable, Equatable, CaseIterable {
    case macOS = "macOS", windows = "Windows", linux = "Linux"
    public static var current: CloakSharePlatform {
        #if os(macOS)
        .macOS
        #elseif os(Windows)
        .windows
        #else
        .linux
        #endif
    }
    public var footerLabel: String { "Cloak app on \(rawValue)" }
}

/// Public-safe Cloak surfaces eligible for sharing.
/// Private Funds balances/rails (Privacy Pools, RAILGUN, Zcash, Aztec, SEAL) are intentionally absent,
/// and only public/synthetic PQAI lab cards are allowed under `.pqai`.
public enum CloakShareSphere: String, Sendable, Equatable, CaseIterable {
    case local, cloud, work, bio, connectedApps, regents, pqai

    public var label: String {
        switch self {
        case .local: "LOCAL AI"
        case .cloud: "PRIVATE CLOUD"
        case .work: "WORK"
        case .bio: "LOCAL BIO"
        case .connectedApps: "PRIVACY SHIELD"
        case .regents: "REGENTS"
        case .pqai: "PQAI LAB"
        }
    }

    public var accentRGB: (r: Double, g: Double, b: Double) {
        switch self {
        case .local: (0.18, 0.66, 0.56)
        case .cloud: (0.36, 0.49, 0.98)
        case .work: (0.91, 0.72, 0.22)
        case .bio: (0.20, 0.78, 0.70)
        case .connectedApps: (0.29, 0.56, 0.89)
        case .regents: (0.85, 0.55, 0.25)
        case .pqai: (0.48, 0.44, 0.96)
        }
    }
}

public enum CloakSharePrivacyToggle: String, Sendable, Equatable, Hashable, Identifiable {
    case showDollarAmounts, includePublicWallet, includeCostDetails
    public var id: String { rawValue }
    public var title: String {
        switch self {
        case .showDollarAmounts: "Show exact $ amounts"
        case .includePublicWallet: "Include my public Autolaunch wallet"
        case .includeCostDetails: "Include spend estimate"
        }
    }
    public var caption: String {
        switch self {
        case .showDollarAmounts: "Off by default so only throughput and uptime appear."
        case .includePublicWallet: "Public Autolaunch trading address only — never Private Funds."
        case .includeCostDetails: "Off by default so only route and proof metadata appear."
        }
    }
}

public struct CloakSharePrivacyOptions: Sendable, Equatable {
    public var showDollarAmounts, includePublicWallet, includeCostDetails: Bool
    public init(showDollarAmounts: Bool = false, includePublicWallet: Bool = false, includeCostDetails: Bool = false) {
        self.showDollarAmounts = showDollarAmounts
        self.includePublicWallet = includePublicWallet
        self.includeCostDetails = includeCostDetails
    }
}

public struct CloakShareMetricBar: Sendable, Equatable, Identifiable {
    public let id, label, valueText: String
    public let fraction: Double
    public let accent: Bool
    public init(_ id: String, label: String, valueText: String, fraction: Double, accent: Bool = false) {
        self.id = id
        self.label = label
        self.valueText = valueText
        self.fraction = fraction.isFinite ? min(max(fraction, 0.04), 1.0) : 0.04
        self.accent = accent
    }
}

public struct CloakShareReceiptRow: Sendable, Equatable, Identifiable {
    public let id, label, value: String
    public let isSensitiveCost: Bool
    public init(_ id: String, _ label: String, _ value: String, sensitiveCost: Bool = false) {
        self.id = id
        self.label = label
        self.value = value
        self.isSensitiveCost = sensitiveCost
    }
}

public struct CloakShareStripItem: Sendable, Equatable, Identifiable {
    public enum RedactionGate: Sendable, Equatable { case dollar, wallet }
    public let id, label, value: String
    public let redactedValue: String?
    public let redactionGate: RedactionGate?

    public init(_ id: String, _ label: String, _ value: String, redacted: String? = nil, redactionGate: RedactionGate? = nil) {
        self.id = id
        self.label = label
        self.value = value
        self.redactedValue = redacted
        self.redactionGate = redacted == nil ? nil : (redactionGate ?? .dollar)
    }

    public func resolvedValue(for options: CloakSharePrivacyOptions) -> String {
        guard let redactedValue, let gate = redactionGate else { return value }
        switch gate {
        case .dollar: return options.showDollarAmounts ? value : redactedValue
        case .wallet: return options.includePublicWallet ? value : redactedValue
        }
    }
}

public struct CloakShareProteinPayload: Sendable, Equatable {
    public let backbone: ParsedPDBBackbone?
    public let preset: BioTrajectoryPreset
    public let rmsdSeries: [Double]
    public let residueCount, frameCount: Int
    public let offlineBadge, structureLabel: String
    public init(backbone: ParsedPDBBackbone?, preset: BioTrajectoryPreset, rmsdSeries: [Double], residueCount: Int, frameCount: Int, offlineBadge: String, structureLabel: String) {
        self.backbone = backbone
        self.preset = preset
        self.rmsdSeries = rmsdSeries.filter(\.isFinite)
        self.residueCount = max(2, residueCount)
        self.frameCount = max(1, frameCount)
        self.offlineBadge = offlineBadge
        self.structureLabel = structureLabel
    }
}

public struct CloakShareRemoteVideo: Sendable, Equatable {
    public let publicVideoURL, publicWebURL: URL
    public let personalVideoURL, personalWebURL: URL?
    public let ticker: String
    public let summaryRows: [CloakShareReceiptRow]
}

public struct CloakShareCloudProviderPayload: Sendable, Equatable {
    public let providerID, providerName, domain, privacyTierLabel, storageNote: String
    public let lifetimeTotalTokens, inputTokens, outputTokens, cachedTokens, requestCount: UInt64
    public let dailyTrend: [Double]
    public let logoPNGData: Data?
}

public enum CloakShareVisual: Sendable, Equatable {
    case bars(metrics: [CloakShareMetricBar], badge: String, highlightValue: String, highlightCaption: String)
    case curve(points: [Double], unitSuffix: String, highlightValue: String, redactedHighlightValue: String, highlightCaption: String, goldStyle: Bool)
    case protein3D(CloakShareProteinPayload)
    case receiptGrid(rows: [CloakShareReceiptRow], sealTitle: String, sealSubtitle: String)
    case remoteAutolaunchVideo(CloakShareRemoteVideo)
    case cloudProvider(CloakShareCloudProviderPayload)
}

public struct CloakShareArtifact: Sendable, Equatable, Identifiable {
    public let id: String
    public let sphere: CloakShareSphere
    public let platform: CloakSharePlatform
    public let eyebrow, title, subtitle, footerURLDisplay, defaultPostText, filenameStem: String
    public let canonicalURL: URL
    public let visual: CloakShareVisual
    public let availableToggles: [CloakSharePrivacyToggle]
    public let stripItems: [CloakShareStripItem]
    public let postWithDollarsText, postWithWalletText: String?

    public init(
        id: String = UUID().uuidString, sphere: CloakShareSphere, platform: CloakSharePlatform = .current,
        eyebrow: String, title: String, subtitle: String, footerURLDisplay: String, canonicalURL: URL,
        visual: CloakShareVisual, availableToggles: [CloakSharePrivacyToggle] = [], stripItems: [CloakShareStripItem] = [],
        defaultPostText: String, postWithDollarsText: String? = nil, postWithWalletText: String? = nil, filenameStem: String
    ) {
        self.id = id
        self.sphere = sphere
        self.platform = platform
        self.eyebrow = CloakSharePrivacyGuard.sanitize(eyebrow, maxLength: 64)
        self.title = CloakSharePrivacyGuard.sanitize(title, maxLength: 96)
        self.subtitle = CloakSharePrivacyGuard.sanitize(subtitle, maxLength: 140)
        self.footerURLDisplay = CloakSharePrivacyGuard.sanitize(footerURLDisplay, maxLength: 64)
        self.canonicalURL = CloakSharePrivacyGuard.cleanShareURL(canonicalURL)
        self.visual = CloakSharePrivacyGuard.sanitizeVisual(visual)
        self.availableToggles = availableToggles
        self.stripItems = stripItems.map {
            CloakShareStripItem(
                $0.id, CloakSharePrivacyGuard.sanitize($0.label, maxLength: 28),
                CloakSharePrivacyGuard.sanitize($0.value, maxLength: 40),
                redacted: $0.redactedValue.map { CloakSharePrivacyGuard.sanitize($0, maxLength: 40) },
                redactionGate: $0.redactionGate
            )
        }
        self.defaultPostText = CloakSharePrivacyGuard.sanitize(defaultPostText, maxLength: 260)
        self.postWithDollarsText = postWithDollarsText.map { CloakSharePrivacyGuard.sanitize($0, maxLength: 260) }
        self.postWithWalletText = postWithWalletText.map { CloakSharePrivacyGuard.sanitize($0, maxLength: 260) }
        self.filenameStem = CloakSharePrivacyGuard.safeFilenameStem(filenameStem)
    }
}

/// Fail-closed sanitizer guaranteeing zero UTM params, secrets, home paths, or Private Funds terms leave Cloak.
public enum CloakSharePrivacyGuard {
    static let fallbackCloakURL = URL(string: "https://regents.sh/cloak")!
    static let fallbackAutolaunchURL = URL(string: "https://regents.sh/autolaunch")!
    private static let blockedTrackingParams: Set<String> = [
        "utm_source", "utm_medium", "utm_campaign", "utm_term", "utm_content", "fbclid", "gclid", "ref",
    ]
    private static let secretPatterns: [NSRegularExpression] = [
        #"\bsk-[A-Za-z0-9_\-]{12,}\b"#, #"\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{16,}\b"#,
        #"\bAKIA[0-9A-Z]{16}\b"#, #"\bxox[baprs]-[A-Za-z0-9\-]{10,}\b"#,
        #"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----"#, #"\b0x[a-fA-F0-9]{64}\b"#,
        #"/Users/[^/\s]+/"#, #"/home/[^/\s]+/"#,
    ].map { try! NSRegularExpression(pattern: $0) }
    private static let forbiddenPrivateFundsTerms = [
        "private funds", "privacy pools", "railgun", "zcash", "aztec", "shielded balance", "seed phrase",
    ]

    public static func sanitize(_ raw: String, maxLength: Int = 280) -> String {
        var text = raw.replacingOccurrences(of: "\r\n", with: "\n")
            .replacingOccurrences(of: "\r", with: "\n")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        for regex in secretPatterns {
            text = regex.stringByReplacingMatches(in: text, range: NSRange(text.startIndex..<text.endIndex, in: text), withTemplate: "[redacted]")
        }
        for term in forbiddenPrivateFundsTerms {
            text = text.replacingOccurrences(of: term, with: "[private]", options: [.caseInsensitive])
        }
        return text.count > maxLength ? String(text.prefix(max(1, maxLength - 1))) + "…" : text
    }

    public static func sanitizeVisual(_ visual: CloakShareVisual) -> CloakShareVisual {
        switch visual {
        case .bars(let metrics, let badge, let hi, let cap):
            return .bars(
                metrics: metrics.map { .init($0.id, label: sanitize($0.label, maxLength: 48), valueText: sanitize($0.valueText, maxLength: 40), fraction: $0.fraction, accent: $0.accent) },
                badge: sanitize(badge, maxLength: 48), highlightValue: sanitize(hi, maxLength: 48), highlightCaption: sanitize(cap, maxLength: 80)
            )
        case .curve(let pts, let suf, let hi, let red, let cap, let gold):
            return .curve(
                points: pts.filter(\.isFinite), unitSuffix: sanitize(suf, maxLength: 16),
                highlightValue: sanitize(hi, maxLength: 48), redactedHighlightValue: sanitize(red, maxLength: 48),
                highlightCaption: sanitize(cap, maxLength: 80), goldStyle: gold
            )
        case .protein3D(let p):
            return .protein3D(.init(
                backbone: p.backbone, preset: p.preset, rmsdSeries: p.rmsdSeries.filter(\.isFinite),
                residueCount: p.residueCount, frameCount: p.frameCount,
                offlineBadge: sanitize(p.offlineBadge, maxLength: 56), structureLabel: sanitize(p.structureLabel, maxLength: 64)
            ))
        case .receiptGrid(let rows, let st, let ss):
            return .receiptGrid(
                rows: rows.map { .init($0.id, sanitize($0.label, maxLength: 40), sanitize($0.value, maxLength: 72), sensitiveCost: $0.isSensitiveCost) },
                sealTitle: sanitize(st, maxLength: 56), sealSubtitle: sanitize(ss, maxLength: 96)
            )
        case .remoteAutolaunchVideo(let r):
            return .remoteAutolaunchVideo(.init(
                publicVideoURL: cleanShareURL(r.publicVideoURL), publicWebURL: cleanShareURL(r.publicWebURL),
                personalVideoURL: r.personalVideoURL.map(cleanShareURL), personalWebURL: r.personalWebURL.map(cleanShareURL),
                ticker: sanitize(r.ticker, maxLength: 32),
                summaryRows: r.summaryRows.map { .init($0.id, sanitize($0.label, maxLength: 40), sanitize($0.value, maxLength: 72), sensitiveCost: $0.isSensitiveCost) }
            ))
        case .cloudProvider(let p):
            return .cloudProvider(.init(
                providerID: safeFilenameStem(p.providerID), providerName: sanitize(p.providerName, maxLength: 48),
                domain: sanitize(p.domain, maxLength: 64), privacyTierLabel: sanitize(p.privacyTierLabel, maxLength: 56),
                storageNote: sanitize(p.storageNote, maxLength: 72),
                lifetimeTotalTokens: p.lifetimeTotalTokens, inputTokens: p.inputTokens, outputTokens: p.outputTokens,
                cachedTokens: p.cachedTokens, requestCount: p.requestCount,
                dailyTrend: p.dailyTrend.filter(\.isFinite), logoPNGData: p.logoPNGData
            ))
        }
    }

    public static func safeFilenameStem(_ raw: String) -> String {
        let allowed = CharacterSet.alphanumerics.union(CharacterSet(charactersIn: "-_"))
        let cleaned = String(raw.lowercased().unicodeScalars.map { allowed.contains($0) ? Character($0) : "-" })
            .trimmingCharacters(in: CharacterSet(charactersIn: "-_"))
        return cleaned.isEmpty ? "cloak-share" : String(cleaned.prefix(48))
    }

    public static func safeSlug(_ raw: String, fallback: String = "live") -> String {
        let allowed = CharacterSet.alphanumerics.union(CharacterSet(charactersIn: "-_"))
        let cleaned = String(raw.unicodeScalars.filter { allowed.contains($0) }.map(Character.init))
            .trimmingCharacters(in: CharacterSet(charactersIn: "-_"))
        return cleaned.isEmpty ? fallback : String(cleaned.prefix(64))
    }

    public static func isPinnedRegentsShareURL(_ url: URL) -> Bool {
        url.scheme?.lowercased() == "https"
            && url.host()?.lowercased() == "regents.sh"
            && url.user == nil && url.password == nil && url.port == nil
    }

    public static func cleanShareURL(_ url: URL) -> URL {
        guard var comps = URLComponents(url: url, resolvingAgainstBaseURL: false),
              let scheme = comps.scheme?.lowercased(), scheme == "https" || scheme == "http"
        else { return fallbackCloakURL }
        comps.scheme = "https"
        if let items = comps.queryItems {
            let kept = items.filter { !blockedTrackingParams.contains($0.name.lowercased()) }
            comps.queryItems = kept.isEmpty ? nil : kept
        }
        return comps.url ?? fallbackCloakURL
    }

    public static func resolvedCanonicalURL(for artifact: CloakShareArtifact, options: CloakSharePrivacyOptions) -> URL {
        if case .remoteAutolaunchVideo(let remote) = artifact.visual, options.includePublicWallet, let personal = remote.personalWebURL {
            return cleanShareURL(personal)
        }
        return cleanShareURL(artifact.canonicalURL)
    }

    public static func resolvedRemoteVideoURL(for artifact: CloakShareArtifact, options: CloakSharePrivacyOptions) -> URL? {
        guard case .remoteAutolaunchVideo(let remote) = artifact.visual else { return nil }
        let candidate = (options.includePublicWallet ? remote.personalVideoURL : nil) ?? remote.publicVideoURL
        let clean = cleanShareURL(candidate)
        return isPinnedRegentsShareURL(clean) ? clean : nil
    }

    public static func resolvedPostText(for artifact: CloakShareArtifact, options: CloakSharePrivacyOptions) -> String {
        if options.includePublicWallet, let custom = artifact.postWithWalletText { return sanitize(custom, maxLength: 260) }
        if options.showDollarAmounts, let custom = artifact.postWithDollarsText { return sanitize(custom, maxLength: 260) }
        return sanitize(artifact.defaultPostText, maxLength: 260)
    }

    public static func xIntentURL(text: String, url: URL) -> URL? {
        var comps = URLComponents(string: "https://x.com/intent/tweet")
        comps?.queryItems = [
            URLQueryItem(name: "text", value: sanitize(text, maxLength: 260)),
            URLQueryItem(name: "url", value: cleanShareURL(url).absoluteString),
        ]
        return comps?.url
    }
}

// MARK: - Canonical Artifact Factories

public extension CloakShareArtifact {
    private static func regentsURL(_ path: String) -> URL {
        var c = URLComponents()
        c.scheme = "https"
        c.host = "regents.sh"
        c.path = path
        return c.url ?? CloakSharePrivacyGuard.fallbackCloakURL
    }

    static func benchmark(receipt: StoredBenchmarkReceipt, submission: CloakBenchSubmissionReceipt? = nil) -> CloakShareArtifact {
        let p = receipt.payload, m = p.metrics, resolvedSub = submission ?? receipt.submission
        let decode = m.decodeTokS ?? m.headlineNumeric, prefill = m.prefillTokS ?? max(decode * 3.5, 1), ttft = m.ttftMs ?? 0
        let maxTok = max(prefill, decode, 20.0), shaShort = String(receipt.envelope.payloadSHA256.prefix(12))
        var bars: [CloakShareMetricBar] = [
            .init("decode", label: "Decode Speed", valueText: String(format: "%.1f tok/s", decode), fraction: decode / maxTok, accent: true),
            .init("prefill", label: "Prompt Prefill", valueText: String(format: "%.0f tok/s", prefill), fraction: prefill / maxTok),
            .init("ram", label: "Peak Unified RAM", valueText: String(format: "%.1f / %d GB", m.peakRamGB, p.hardware.ramGiB), fraction: m.peakRamGB / Double(max(p.hardware.ramGiB, 1))),
        ]
        if ttft > 0 { bars.append(.init("ttft", label: "Time to First Token", valueText: "\(ttft) ms", fraction: max(0.12, 1.0 - min(Double(ttft) / 2500.0, 0.88)))) }
        let permalink = resolvedSub.flatMap { URL(string: $0.permalink) } ?? regentsURL("/cloak/for/benchmarks")
        return CloakShareArtifact(
            sphere: .local, eyebrow: "CLOAK SIGNED · LOCAL BENCHMARK", title: p.model.displayName,
            subtitle: "\(p.hardware.summaryLabel) · \(p.runtime.setupLabel) · \(p.suite.id)",
            footerURLDisplay: resolvedSub != nil ? "regents.sh/benchmarks" : "regents.sh/cloak/for/benchmarks", canonicalURL: permalink,
            visual: .bars(metrics: bars, badge: "Ed25519 Signed · \(shaShort)", highlightValue: m.headlineValue, highlightCaption: "\(p.hardware.chip) · \(m.thermalState) thermal"),
            stripItems: [.init("hw", "HARDWARE", "\(p.hardware.chip) \(p.hardware.ramGiB)GB"), .init("ram", "PEAK RAM", String(format: "%.1f GB", m.peakRamGB)), .init("ttft", "TTFT", ttft > 0 ? "\(ttft) ms" : "—"), .init("sig", "PROOF", "SHA \(shaShort.prefix(8))")],
            defaultPostText: "\(p.model.displayName): \(m.headlineValue) on \(p.hardware.summaryLabel) (\(p.runtime.setupLabel)) — offline Ed25519 signed in Regents Cloak.",
            filenameStem: "cloak-bench-\(p.model.displayName)"
        )
    }

    static func bioProtein(preset: BioTrajectoryPreset, loadedPDB: ParsedPDBBackbone?, rmsdSeries: [Double], isLocalOnly: Bool) -> CloakShareArtifact {
        let cleanName = URL(fileURLWithPath: loadedPDB?.fileName ?? preset.rawValue).lastPathComponent
        let residueCount = loadedPDB?.coords.count ?? preset.residueCount, frameCount = loadedPDB?.frameCount ?? preset.frameCount
        let finiteRMSD = rmsdSeries.filter(\.isFinite), peakRMSD = finiteRMSD.max() ?? 1.8
        let payload = CloakShareProteinPayload(
            backbone: loadedPDB, preset: preset, rmsdSeries: finiteRMSD.isEmpty ? [0.6, 1.1, 1.5, 1.2, 0.9] : finiteRMSD,
            residueCount: residueCount, frameCount: frameCount,
            offlineBadge: isLocalOnly ? "BioEmu2-MLX · 0 B Egress" : "BioEmu2-MLX · Apple Silicon Metal", structureLabel: cleanName
        )
        return CloakShareArtifact(
            sphere: .bio, eyebrow: "LOCAL BIO · 3D CONFORMATION STUDIO", title: cleanName,
            subtitle: "\(residueCount) Cα residues · \(frameCount) conformations · rendered locally on Apple Silicon",
            footerURLDisplay: "regents.sh/cloak/for/bio", canonicalURL: regentsURL("/cloak/for/bio"), visual: .protein3D(payload),
            stripItems: [.init("ca", "RESIDUES", "\(residueCount) Cα"), .init("frames", "ENSEMBLE", "\(frameCount) frames"), .init("rmsd", "PEAK RMSD", String(format: "%.2f Å", peakRMSD)), .init("egress", "NETWORK", "0 B EGRESS")],
            defaultPostText: "Simulated \(cleanName) (\(residueCount) Cα, \(frameCount) frames) locally on Apple Silicon with BioEmu2-MLX in Regents Cloak — 0 bytes sent to the cloud.",
            filenameStem: "cloak-bio-\(cleanName)"
        )
    }

    static func idleEarnings(
        network: String, modelName: String, tokensServed: Int, requestsServed: Int,
        uptimeLabel: String, throughputTPS: Double?, earnedUSDFormatted: String?, curvePoints: [Double]? = nil
    ) -> CloakShareArtifact {
        let cleanCurve = (curvePoints ?? []).filter(\.isFinite)
        let series: [Double] = cleanCurve.count >= 4 ? cleanCurve : {
            let total = max(tokensServed, requestsServed * 120)
            guard total > 0 else { return [] }
            let base = Double(total)
            return (0..<18).map { i in
                let t = Double(i) / 17.0
                return base * (0.08 + 0.92 * pow(t, 1.35) + sin(t * .pi * 2.0) * 0.03 * (1.0 - t))
            }
        }()
        let tpsText = throughputTPS.map { String(format: "%.1f tok/s", $0) } ?? "\(requestsServed.formatted()) reqs"
        let hasDollars = !(earnedUSDFormatted ?? "").isEmpty
        let servedText = tokensServed > 0 ? "\(tokensServed.formatted()) tok" : "\(requestsServed.formatted()) req"
        return CloakShareArtifact(
            sphere: .work, eyebrow: "IDLE MAC · \(network.uppercased())", title: modelName.isEmpty ? "\(network) Idle Compute Node" : modelName,
            subtitle: "Auto-pauses when typing, on battery, or running hot · Apple Silicon MLX",
            footerURLDisplay: "regents.sh/cloak/for/idle-mac", canonicalURL: regentsURL("/cloak/for/idle-mac"),
            visual: .curve(points: series, unitSuffix: " tok", highlightValue: earnedUSDFormatted ?? tpsText, redactedHighlightValue: tokensServed > 0 ? "\(tokensServed.formatted()) tok" : tpsText, highlightCaption: hasDollars ? "Session settled · \(uptimeLabel)" : "Idle serving · \(uptimeLabel)", goldStyle: true),
            availableToggles: hasDollars ? [.showDollarAmounts] : [],
            stripItems: [.init("net", "NETWORK", network), .init("tok", "SERVED", servedText), .init("speed", "SPEED", tpsText), .init("settled", "SETTLED", earnedUSDFormatted ?? "Active", redacted: hasDollars ? "Hidden" : "Active", redactionGate: .dollar)],
            defaultPostText: "My Mac served \(tokensServed > 0 ? "\(tokensServed.formatted()) tokens" : "\(requestsServed.formatted()) requests") on \(network) while idle via Regents Cloak — auto-pauses the moment I come back.",
            postWithDollarsText: earnedUSDFormatted.map { "My Mac earned \($0) serving \(tokensServed > 0 ? "\(tokensServed.formatted()) tokens" : "\(requestsServed.formatted()) requests") on \(network) while idle in Regents Cloak." },
            filenameStem: "cloak-idle-\(network)"
        )
    }

    static func bounty(platform: String, title: String, rewardLabel: String, networkLabel: String, statusLabel: String, referenceCode: String, publicURL: URL, isProofOfWork: Bool = false) -> CloakShareArtifact {
        CloakShareArtifact(
            sphere: .work, eyebrow: "\(platform.uppercased()) · \(isProofOfWork ? "PROOF OF WORK" : "OPEN BOUNTY")", title: title,
            subtitle: "\(rewardLabel) · \(networkLabel) · \(statusLabel)", footerURLDisplay: publicURL.host() ?? "regents.sh/cloak", canonicalURL: publicURL,
            visual: .receiptGrid(rows: [.init("plat", "Platform", platform), .init("reward", "Escrow Reward", rewardLabel), .init("net", "Network", networkLabel), .init("ref", "Reference", referenceCode), .init("state", "Status", statusLabel)], sealTitle: isProofOfWork ? "Public Bounty Verified" : "Claim on Cloak", sealSubtitle: "Human-approved escrow · local isolated brief"),
            stripItems: [.init("rew", "REWARD", rewardLabel), .init("net", "CHAIN", networkLabel), .init("ref", "ID", String(referenceCode.prefix(14))), .init("st", "STATUS", statusLabel)],
            defaultPostText: isProofOfWork ? "Completed \(platform) bounty “\(title)” (\(rewardLabel) on \(networkLabel)) using Regents Cloak." : "Open \(platform) bounty: “\(title)” — \(rewardLabel) on \(networkLabel). Inspect or work locally in Regents Cloak:",
            filenameStem: "cloak-\(platform)-\(referenceCode)"
        )
    }

    static func yukonClimb(trackTitle: String, hostLabel: String, measureLabel: String, scores: [Double], bestScoreLabel: String, publicURL: URL) -> CloakShareArtifact {
        let pts = scores.filter(\.isFinite)
        return CloakShareArtifact(
            sphere: .work, eyebrow: "YUKON BENCHMARK · FRONTIER CLIMB", title: trackTitle,
            subtitle: "\(hostLabel) · \(measureLabel)", footerURLDisplay: "yukon.org · regents.sh/cloak", canonicalURL: publicURL,
            visual: .curve(points: pts, unitSuffix: "", highlightValue: bestScoreLabel, redactedHighlightValue: bestScoreLabel, highlightCaption: pts.isEmpty ? "Public frontier · ready" : "Public frontier · \(pts.count) milestones", goldStyle: false),
            stripItems: [.init("best", "FRONTIER", bestScoreLabel), .init("host", "HOST", hostLabel), .init("pts", "POINTS", "\(pts.count)"), .init("mode", "INSPECT", "LOCAL ZERO-TRACE")],
            defaultPostText: "Tracking the \(trackTitle) frontier (\(bestScoreLabel)) in Regents Cloak — local pre-flight inspection with Privacy Shield before submitting.",
            filenameStem: "cloak-yukon-\(trackTitle)"
        )
    }

    static func autolaunch(title: String, detail: String, publicURLString: String, publicWalletAddress: String? = nil) -> CloakShareArtifact {
        let parsedWeb = URL(string: publicURLString).flatMap { $0.scheme != nil ? $0 : nil } ?? CloakSharePrivacyGuard.fallbackAutolaunchURL
        let webURL = CloakSharePrivacyGuard.cleanShareURL(parsedWeb)
        let rawSlug = webURL.pathComponents.last(where: { !$0.isEmpty && $0 != "/" }) ?? "live"
        let slug = CloakSharePrivacyGuard.safeSlug(rawSlug, fallback: "live")
        var vidComps = URLComponents()
        vidComps.scheme = "https"
        vidComps.host = "regents.sh"
        vidComps.path = "/autolaunch/share/auctions/\(slug)/video.mp4"
        let publicVideo = vidComps.url ?? CloakSharePrivacyGuard.fallbackAutolaunchURL
        let cleanWallet = publicWalletAddress?.trimmingCharacters(in: .whitespacesAndNewlines)
        let validWallet = (cleanWallet?.hasPrefix("0x") == true && cleanWallet?.count == 42) ? cleanWallet : nil
        let personalVideo: URL? = validWallet.flatMap { w in
            var c = vidComps
            c.queryItems = [URLQueryItem(name: "wallet", value: w)]
            return c.url
        }
        let personalWeb: URL? = validWallet.flatMap { w in
            guard var c = URLComponents(url: webURL, resolvingAgainstBaseURL: false) else { return nil }
            c.queryItems = (c.queryItems ?? []) + [URLQueryItem(name: "wallet", value: w)]
            return c.url
        }
        let shortWallet = validWallet.map { "\($0.prefix(6))…\($0.suffix(4))" }
        return CloakShareArtifact(
            sphere: .regents, eyebrow: "REGENTS AUTOLAUNCH · PUBLIC AUCTION", title: title,
            subtitle: detail.split(separator: "\n").first.map(String.init) ?? "Public market replay from regents.sh/autolaunch",
            footerURLDisplay: "regents.sh/autolaunch", canonicalURL: webURL,
            visual: .remoteAutolaunchVideo(.init(
                publicVideoURL: publicVideo, publicWebURL: webURL, personalVideoURL: personalVideo, personalWebURL: personalWeb,
                ticker: slug.uppercased(),
                summaryRows: [.init("item", "Market", title), .init("scope", "Privacy Scope", "Public Autolaunch data only"), .init("film", "Replay Format", "1080×1350 H.264 MP4")]
            )),
            availableToggles: validWallet != nil ? [.includePublicWallet] : [],
            stripItems: [.init("prod", "PRODUCT", "Autolaunch"), .init("mode", "DATA", "PUBLIC MARKET"), .init("addr", "WALLET", shortWallet ?? "Not attached", redacted: "Not attached", redactionGate: .wallet), .init("app", "CLIENT", "Regents Cloak")],
            defaultPostText: "Watching \(title) on Regents Autolaunch inside Cloak:",
            postWithWalletText: shortWallet.map { "My public Autolaunch replay for \(title) (\($0)) via Regents Cloak:" },
            filenameStem: "cloak-autolaunch-\(slug)"
        )
    }

    static func regentsHighlight(slug: String, title: String, detail: String, kind: String, publicURLString: String) -> CloakShareArtifact {
        let webURL = URL(string: publicURLString).flatMap { $0.scheme != nil ? $0 : nil } ?? regentsURL("/")
        let summary = detail.split(separator: "\n").first.map(String.init) ?? kind
        let visual: CloakShareVisual = (slug == "techtree" || slug == "protocol")
            ? .curve(points: [0.38, 0.44, 0.51, 0.59, 0.67, 0.74, 0.83, 0.89], unitSuffix: "", highlightValue: kind.capitalized, redactedHighlightValue: kind.capitalized, highlightCaption: "Public Regents \(slug.capitalized) record", goldStyle: slug == "protocol")
            : .receiptGrid(rows: [.init("app", "Regents App", slug.capitalized), .init("kind", "Record", kind.capitalized), .init("note", "Summary", String(summary.prefix(54)))], sealTitle: "Public Regents Record", sealSubtitle: "Read via Cloak · zero account required")
        return CloakShareArtifact(
            sphere: .regents, eyebrow: "REGENTS · \(slug.uppercased())", title: title, subtitle: summary,
            footerURLDisplay: "regents.sh/\(slug)", canonicalURL: webURL, visual: visual,
            stripItems: [.init("app", "APP", slug.capitalized), .init("kind", "KIND", kind.capitalized), .init("client", "CLIENT", "Cloak Desktop")],
            defaultPostText: "\(title) on Regents \(slug.capitalized) — inspected locally in Cloak:", filenameStem: "cloak-regents-\(slug)"
        )
    }

    static func shieldSummary(totalRequests: Int, localRequests: Int, cloudRequests: Int, entitiesMasked: Int, secretsBlocked: Int, placeholdersRestored: Int, connectedAppCount: Int) -> CloakShareArtifact {
        CloakShareArtifact(
            sphere: .connectedApps, eyebrow: "CLOAK PRIVACY SHIELD · AGGREGATE STATS",
            title: "\(secretsBlocked.formatted()) secrets blocked · \(entitiesMasked.formatted()) entities masked",
            subtitle: "\(connectedAppCount.formatted()) connected agents · \(localRequests.formatted()) local · \(cloudRequests.formatted()) cloud requests guarded",
            footerURLDisplay: "regents.sh/cloak/for/claude-code", canonicalURL: regentsURL("/cloak/for/claude-code"),
            visual: .receiptGrid(rows: [.init("blk", "Secrets Blocked", "\(secretsBlocked.formatted()) caught before network"), .init("msk", "PII Entities Masked", "\(entitiesMasked.formatted()) rewritten locally"), .init("rst", "Placeholders Restored", "\(placeholdersRestored.formatted()) restored on Mac"), .init("req", "Guarded Requests", "\(totalRequests.formatted()) total (\(localRequests.formatted()) local)")], sealTitle: "Zero Secrets Disclosed", sealSubtitle: "Aggregate counters only — no prompt or file text"),
            stripItems: [.init("blk", "BLOCKED", "\(secretsBlocked.formatted())"), .init("msk", "MASKED", "\(entitiesMasked.formatted())"), .init("loc", "LOCAL", "\(localRequests.formatted())"), .init("apps", "AGENTS", "\(connectedAppCount.formatted())")],
            defaultPostText: "Cloak Privacy Shield guarded \(totalRequests.formatted()) coding-agent requests on my Mac: \(secretsBlocked.formatted()) secrets blocked and \(entitiesMasked.formatted()) sensitive entities masked locally before leaving the device.",
            filenameStem: "cloak-privacy-shield"
        )
    }

    static func cloudReceipt(destination: String, transport: String, rewrittenLocally: Bool, replacementCount: Int, restoredCount: Int, teeVerified: Bool, teeLabel: String?, paymentMethod: String, costFormatted: String?, fingerprint: String) -> CloakShareArtifact {
        let shortPrint = String(fingerprint.prefix(12))
        var rows: [CloakShareReceiptRow] = [
            .init("dest", "Route", destination), .init("tx", "Transport", transport),
            .init("rw", "Local Privacy Rewrite", rewrittenLocally ? "\(replacementCount) masked · \(restoredCount) restored" : "Direct (0 rewrites)"),
            .init("pay", "Payment Rail", paymentMethod),
        ]
        if let teeLabel, !teeLabel.isEmpty { rows.append(.init("tee", "Attestation", teeLabel)) }
        if let costFormatted, !costFormatted.isEmpty { rows.append(.init("cost", "Request Cost", costFormatted, sensitiveCost: true)) }
        return CloakShareArtifact(
            sphere: .cloud, eyebrow: "PRIVATE CLOUD · VERIFIED RECEIPT", title: destination,
            subtitle: "\(transport) · \(teeVerified ? "Hardware attested" : "Proof fingerprint \(shortPrint)") · zero prompt text included",
            footerURLDisplay: "regents.sh/cloak/for/anon-ai", canonicalURL: regentsURL("/cloak/for/anon-ai"),
            visual: .receiptGrid(rows: rows, sealTitle: teeVerified ? "Hardware TEE Verified" : "Cryptographic Receipt", sealSubtitle: "Fingerprint \(shortPrint) · prompt & aliases omitted"),
            availableToggles: !(costFormatted ?? "").isEmpty ? [.includeCostDetails] : [],
            stripItems: [.init("tx", "TRANSPORT", String(transport.prefix(18))), .init("rw", "REDACTED", "\(replacementCount) items"), .init("pay", "RAIL", String(paymentMethod.prefix(14))), .init("fp", "DIGEST", String(shortPrint.prefix(8)))],
            defaultPostText: "Sent a private cloud inference request to \(destination) over \(transport) via Regents Cloak (\(replacementCount) local redactions, \(paymentMethod), zero account tracking).",
            filenameStem: "cloak-cloud-receipt-\(shortPrint)"
        )
    }

    static func swarmImpact(seedingCount: Int, verifiedCount: Int, totalBytesLabel: String, engineLabel: String) -> CloakShareArtifact {
        let total = max(verifiedCount, seedingCount, 1)
        return CloakShareArtifact(
            sphere: .local, eyebrow: "OPENFACE SWARM · OPEN-WEIGHTS SEEDING",
            title: "Seeding \(seedingCount.formatted()) verified open-weight \(seedingCount == 1 ? "model" : "models")",
            subtitle: "\(verifiedCount.formatted()) SHA-256 verified archives · \(totalBytesLabel) preserved · \(engineLabel)",
            footerURLDisplay: "regents.sh/cloak", canonicalURL: CloakSharePrivacyGuard.fallbackCloakURL,
            visual: .bars(metrics: [.init("seed", label: "Active Seeding Swarms", valueText: "\(seedingCount.formatted())", fraction: Double(seedingCount) / Double(total), accent: true), .init("ver", label: "SHA-256 Verified Bundles", valueText: "\(verifiedCount.formatted())", fraction: Double(verifiedCount) / Double(total)), .init("vol", label: "Preserved Footprint", valueText: totalBytesLabel, fraction: 0.82)], badge: "Confined P2P · SHA-256 Verified", highlightValue: totalBytesLabel, highlightCaption: "Keeping open-weight models alive"),
            stripItems: [.init("seed", "SEEDING", "\(seedingCount.formatted())"), .init("ver", "VERIFIED", "\(verifiedCount.formatted())"), .init("size", "FOOTPRINT", totalBytesLabel), .init("eng", "ENGINE", engineLabel)],
            defaultPostText: "Seeding \(seedingCount.formatted()) SHA-256 verified open-weight models (\(totalBytesLabel)) on OpenFace Swarm via Regents Cloak.",
            filenameStem: "cloak-swarm-seeding"
        )
    }

    static func cloudProvider(providerID: String, providerName: String, domain: String, privacyTier: String, websiteURL: URL?, stats: CloudProviderLifetimeStats, logoPNGData: Data? = nil, platform: CloakSharePlatform = .current) -> CloakShareArtifact {
        let total = stats.totalTokens, compact = CloudProviderTokenLedger.formatCompactTokens(total)
        let payload = CloakShareCloudProviderPayload(
            providerID: providerID, providerName: providerName, domain: domain, privacyTierLabel: privacyTier,
            storageNote: "Saved locally on this device only", lifetimeTotalTokens: total,
            inputTokens: stats.inputTokens, outputTokens: stats.outputTokens, cachedTokens: stats.cachedTokens,
            requestCount: stats.requestCount, dailyTrend: stats.cumulativeTrendSeries(), logoPNGData: logoPNGData
        )
        let postLine = total > 0
            ? "Routed \(compact) lifetime tokens through \(providerName) via Cloak on \(platform.rawValue) (\(privacyTier) · counted locally on-device only)."
            : "Using \(providerName) (\(privacyTier)) inside Regents Cloak on \(platform.rawValue) — private local firewall & routing."
        return CloakShareArtifact(
            sphere: .cloud, platform: platform, eyebrow: "CLOUD AI · LIFETIME TOKENS", title: providerName,
            subtitle: "\(privacyTier) · \(domain.isEmpty ? (websiteURL?.host() ?? "regents.sh/cloak") : domain)",
            footerURLDisplay: "regents.sh/cloak", canonicalURL: regentsURL("/cloak/for/anon-ai"), visual: .cloudProvider(payload),
            stripItems: [.init("in", "INPUT", CloudProviderTokenLedger.formatCompactTokens(stats.inputTokens)), .init("out", "OUTPUT", CloudProviderTokenLedger.formatCompactTokens(stats.outputTokens)), .init("req", "REQUESTS", stats.requestCount.formatted()), .init("loc", "TRACKING", "LOCAL ONLY")],
            defaultPostText: postLine, filenameStem: "cloak-cloud-\(providerID)"
        )
    }

    static func pqaiWhirLab(numVariables: UInt8, committedWords: UInt64, commitMs: Double, openMs: Double, verifyMs: Double, wireBytes: UInt64, peakRssMB: Double, evidenceLevel: String, backendRevision: String?, platform: CloakSharePlatform = .current) -> CloakShareArtifact {
        let revShort = (backendRevision ?? "").trimmingCharacters(in: .whitespacesAndNewlines), maxTime = max(commitMs, openMs, verifyMs, 1.0)
        return CloakShareArtifact(
            sphere: .pqai, platform: platform, eyebrow: "PQAI LAB · LEANPCS WHIR", title: "WHIR pcs_claim (n=\(numVariables))",
            subtitle: "\(committedWords.formatted()) words · \(wireBytes.formatted()) B wire · synthetic data only (zero wallet state)",
            footerURLDisplay: "regents.sh/cloak", canonicalURL: CloakSharePrivacyGuard.fallbackCloakURL,
            visual: .bars(metrics: [.init("commit", label: "WHIR Commit", valueText: String(format: "%.2f ms", commitMs), fraction: commitMs / maxTime, accent: true), .init("open", label: "WHIR Open", valueText: String(format: "%.2f ms", openMs), fraction: openMs / maxTime), .init("verify", label: "WHIR Verify", valueText: String(format: "%.2f ms", verifyMs), fraction: max(0.08, verifyMs / maxTime))], badge: revShort.isEmpty ? "Synthetic PQAI Fixture" : "WHIR · rev \(revShort.prefix(8))", highlightValue: String(format: "%.2f ms", verifyMs), highlightCaption: "Verify time · \(evidenceLevel)"),
            stripItems: [.init("n", "VARS", "2^\(numVariables)"), .init("wire", "PROOF", "\(wireBytes.formatted()) B"), .init("rss", "PEAK RSS", String(format: "%.1f MB", peakRssMB)), .init("data", "WITNESS", "SYNTHETIC")],
            defaultPostText: "Ran a local post-quantum leanPCS WHIR benchmark (n=\(numVariables), verify \(String(format: "%.2f", verifyMs)) ms, \(wireBytes.formatted()) B) in Cloak on \(platform.rawValue) — 100% synthetic fixture, zero wallet data.",
            filenameStem: "cloak-pqai-whir-n\(numVariables)"
        )
    }

    #if CLOAK_DEV_PRIVATE_FUNDS
    static func pqaiStarfish(chainLabel: String, zirenLegLabel: String, verifiedBlocks: Int?, verifiedMoves: Int?, platform: CloakSharePlatform = .current) -> CloakShareArtifact {
        var rows: [CloakShareReceiptRow] = [.init("leg", "Hash-Based Leg", zirenLegLabel), .init("net", "Network Scope", chainLabel), .init("tx", "Transport", "Isolated Tor · On-Demand")]
        if let verifiedBlocks { rows.append(.init("blk", "Verified Blocks", verifiedBlocks.formatted())) }
        if let verifiedMoves { rows.append(.init("mov", "Verified Moves", verifiedMoves.formatted())) }
        return CloakShareArtifact(
            sphere: .pqai, platform: platform, eyebrow: "PQAI · POST-QUANTUM VERIFIER", title: "STARFISH V2 · Hash / WHIR",
            subtitle: "Public post-quantum state & offline archive verification · zero balances included",
            footerURLDisplay: "regents.sh/cloak", canonicalURL: CloakSharePrivacyGuard.fallbackCloakURL,
            visual: .receiptGrid(rows: rows, sealTitle: "PQAI Verification Check", sealSubtitle: "Public protocol metadata only · zero personal notes"),
            stripItems: [.init("leg", "PQ LEG", "ZIREN / WHIR"), .init("chain", "CHAIN", String(chainLabel.prefix(14))), .init("scope", "DATA", "PUBLIC ONLY")],
            defaultPostText: "Verified public STARFISH V2 post-quantum state (\(zirenLegLabel)) locally in Cloak on \(platform.rawValue) over isolated Tor.",
            filenameStem: "cloak-pqai-starfish"
        )
    }
    #endif
}

// MARK: - Local-Only Cloud Provider Lifetime Token Ledger

public struct CloudProviderLifetimeStats: Codable, Sendable, Equatable {
    public var inputTokens, outputTokens, cachedTokens, requestCount: UInt64
    public var dailyTokens: [String: UInt64]
    public var updatedAt: Date
    public var totalTokens: UInt64 { inputTokens.saturatingAdd(outputTokens) }

    public init(inputTokens: UInt64 = 0, outputTokens: UInt64 = 0, cachedTokens: UInt64 = 0, requestCount: UInt64 = 0, dailyTokens: [String: UInt64] = [:], updatedAt: Date = .now) {
        self.inputTokens = inputTokens
        self.outputTokens = outputTokens
        self.cachedTokens = cachedTokens
        self.requestCount = requestCount
        self.dailyTokens = dailyTokens
        self.updatedAt = updatedAt
    }

    public func cumulativeTrendSeries() -> [Double] {
        let sorted = dailyTokens.keys.sorted().suffix(24)
        guard !sorted.isEmpty else {
            guard totalTokens > 0 else { return [] }
            let total = Double(totalTokens)
            return (0..<12).map { total * (0.12 + 0.88 * pow(Double($0) / 11.0, 1.25)) }
        }
        var running = 0.0
        let out = sorted.map { day -> Double in
            running += Double(dailyTokens[day] ?? 0)
            return running
        }
        return out.count == 1 ? [max(0, out[0] * 0.25), out[0]] : out
    }
}

/// Strictly local, owner-only (0600) lifetime token counter per Cloud AI provider.
public final class CloudProviderTokenLedger: Sendable {
    public static let shared = CloudProviderTokenLedger()
    public static let localOnlyTooltip = "Lifetime tokens are counted locally on this device only and never leave your Mac unless you choose to share."
    private struct DiskModel: Codable {
        var schemaVersion: Int = 1
        var providers: [String: CloudProviderLifetimeStats] = [:]
    }
    private let fileURL: URL
    private let state: OSAllocatedUnfairLock<DiskModel>

    public init(fileURL: URL? = nil) {
        let resolved = fileURL ?? Places.support.appendingPathComponent("cloud_provider_lifetime_tokens.json")
        self.fileURL = resolved
        let loaded = (try? Data(contentsOf: resolved)).flatMap { try? JSONDecoder().decode(DiskModel.self, from: $0) } ?? DiskModel()
        self.state = OSAllocatedUnfairLock(initialState: loaded)
    }

    public static func canonicalProviderID(_ raw: String?) -> String {
        let matched = CloudSpendAnalytics.matchProvider(raw, fallback: (raw ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased(), matchAnon: true)
        switch matched {
        case "orbio_incognito", "orbio_gateway": return "orbio"
        case "opengradient_private", "opengradient_verified": return "opengradient"
        default: return matched
        }
    }

    public func record(providerID rawProviderID: String?, inputTokens: Int?, outputTokens: Int?, cachedTokens: Int? = nil, at date: Date = .now) {
        let pid = Self.canonicalProviderID(rawProviderID)
        let inTok = UInt64(max(0, inputTokens ?? 0)), outTok = UInt64(max(0, outputTokens ?? 0)), cacheTok = UInt64(max(0, cachedTokens ?? 0))
        guard !pid.isEmpty, inTok > 0 || outTok > 0 else { return }
        let dayKey = Self.dayKey(for: date)
        let snapshot: DiskModel = state.withLock { model in
            var entry = model.providers[pid] ?? CloudProviderLifetimeStats()
            entry.inputTokens = entry.inputTokens.saturatingAdd(inTok)
            entry.outputTokens = entry.outputTokens.saturatingAdd(outTok)
            entry.cachedTokens = entry.cachedTokens.saturatingAdd(cacheTok)
            entry.requestCount = entry.requestCount.saturatingAdd(1)
            entry.dailyTokens[dayKey] = (entry.dailyTokens[dayKey] ?? 0).saturatingAdd(inTok.saturatingAdd(outTok))
            if entry.dailyTokens.count > 60 {
                let keep = Set(entry.dailyTokens.keys.sorted().suffix(60))
                entry.dailyTokens = entry.dailyTokens.filter { keep.contains($0.key) }
            }
            entry.updatedAt = date
            model.providers[pid] = entry
            return model
        }
        let enc = JSONEncoder()
        enc.outputFormatting = [.sortedKeys]
        if let data = try? enc.encode(snapshot) { try? Places.writeOwnerOnlyAtomically(data, to: fileURL) }
    }

    public func stats(for rawProviderID: String, conversations: [Conversation] = [], spendReceipts: [SpendReceipt] = []) -> CloudProviderLifetimeStats {
        let pid = Self.canonicalProviderID(rawProviderID)
        let persisted = state.withLock { $0.providers[pid] } ?? CloudProviderLifetimeStats()
        guard !conversations.isEmpty || !spendReceipts.isEmpty else { return persisted }
        let allTime = CloudSpendAnalytics.summarize(conversations: conversations, spendReceipts: spendReceipts, timeframe: .allTime, provider: .all)
        var histIn: UInt64 = 0, histOut: UInt64 = 0, histReq: UInt64 = 0, histDaily: [String: UInt64] = [:]
        for ev in allTime.events where !ev.isNonChargeOutcome && Self.canonicalProviderID(ev.providerID) == pid {
            let i = UInt64(max(0, ev.promptTokens ?? 0)), o = UInt64(max(0, ev.answerTokens ?? 0))
            histIn = histIn.saturatingAdd(i)
            histOut = histOut.saturatingAdd(o)
            histReq = histReq.saturatingAdd(1)
            let day = Self.dayKey(for: ev.timestamp)
            histDaily[day] = (histDaily[day] ?? 0).saturatingAdd(i.saturatingAdd(o))
        }
        var mergedDaily = persisted.dailyTokens
        for (day, val) in histDaily { mergedDaily[day] = max(mergedDaily[day] ?? 0, val) }
        return CloudProviderLifetimeStats(
            inputTokens: max(persisted.inputTokens, histIn), outputTokens: max(persisted.outputTokens, histOut),
            cachedTokens: persisted.cachedTokens, requestCount: max(persisted.requestCount, histReq),
            dailyTokens: mergedDaily, updatedAt: persisted.updatedAt
        )
    }

    public static func formatCompactTokens(_ count: UInt64) -> String {
        switch count {
        case 1_000_000_000...: String(format: "%.2fB", Double(count) / 1_000_000_000.0)
        case 1_000_000...: String(format: "%.2fM", Double(count) / 1_000_000.0)
        case 1_000...: String(format: "%.1fK", Double(count) / 1_000.0)
        default: count.formatted()
        }
    }

    private static func dayKey(for date: Date) -> String {
        var cal = Calendar(identifier: .gregorian)
        cal.timeZone = TimeZone(secondsFromGMT: 0) ?? .current
        let c = cal.dateComponents([.year, .month, .day], from: date)
        return String(format: "%04d-%02d-%02d", c.year ?? 2026, c.month ?? 1, c.day ?? 1)
    }
}
