import AVFoundation
import CloakChat
import CoreGraphics
import Foundation
import ImageIO
import Testing

@Suite("Cloak Share Films & Privacy Guard")
struct CloakShareTests {
    @Test("Privacy defaults are OFF and sanitizer blocks secrets, home paths, nested payloads, and Private Funds terms")
    func privacyDefaultsAndSanitizer() {
        let defaults = CloakSharePrivacyOptions()
        #expect(!defaults.showDollarAmounts && !defaults.includePublicWallet && !defaults.includeCostDetails)
        #expect(!CloakShareSphere.allCases.map(\.rawValue).contains("privateFunds"))

        let dirty = "Key sk-test_1234567890abcdef and ghp_abcdefghijklmnopqrstuvwxyz1234 and xoxb-1234567890-abcdef at /Users/sean/secrets.env with RAILGUN Privacy Pools seed phrase"
        let clean = CloakSharePrivacyGuard.sanitize(dirty)
        for leaked in ["sk-test_1234567890abcdef", "ghp_abcdefghijklmnopqrstuvwxyz1234", "xoxb-1234567890-abcdef", "/Users/sean/", "railgun", "privacy pools", "seed phrase"] {
            #expect(!clean.lowercased().contains(leaked))
        }

        // Verify nested stripItems, receiptGrid rows, bars, and protein3D structureLabel are all sanitized.
        let nested = CloakShareArtifact(
            sphere: .cloud, eyebrow: "TEST", title: "Title", subtitle: "Sub", footerURLDisplay: "regents.sh/cloak",
            canonicalURL: URL(string: "http://regents.sh/cloak/for/bio?utm_source=x&ref=123&keep=ok")!,
            visual: .receiptGrid(rows: [.init("k", "Key", "sk-secret_1234567890abcd at /Users/sean/a")], sealTitle: "RAILGUN", sealSubtitle: "seed phrase"),
            stripItems: [.init("s", "PATH", "/Users/sean/private.env")],
            defaultPostText: "Safe",
            filenameStem: "nested-test"
        )
        #expect(nested.canonicalURL.scheme == "https")
        #expect(!nested.canonicalURL.absoluteString.contains("utm_"))
        #expect(!nested.canonicalURL.absoluteString.contains("ref="))
        #expect(nested.canonicalURL.absoluteString.contains("keep=ok"))
        #expect(!nested.stripItems[0].value.contains("/Users/sean/"))
        if case .receiptGrid(let rows, let seal, let sub) = nested.visual {
            #expect(!rows[0].value.contains("sk-secret_"))
            #expect(!rows[0].value.contains("/Users/sean/"))
            #expect(!seal.lowercased().contains("railgun"))
            #expect(!sub.lowercased().contains("seed phrase"))
        } else {
            Issue.record("Expected receiptGrid visual")
        }
    }

    @Test("Idle earnings hides dollar amounts until opted in and decouples dollar vs wallet strip redaction")
    func idleEarningsDefaultRedaction() {
        let artifact = CloakShareArtifact.idleEarnings(
            network: "Darkbloom", modelName: "Qwen4-35B-A3B", tokensServed: 128_400, requestsServed: 94,
            uptimeLabel: "4h 12m", throughputTPS: 68.4, earnedUSDFormatted: "$14.82"
        )
        #expect(artifact.availableToggles.contains(.showDollarAmounts))
        let defaultPost = CloakSharePrivacyGuard.resolvedPostText(for: artifact, options: .init())
        #expect(!defaultPost.contains("$14.82") && defaultPost.contains("128,400"))
        #expect(CloakSharePrivacyGuard.resolvedPostText(for: artifact, options: .init(showDollarAmounts: true)).contains("$14.82"))

        // Enabling public wallet must NOT un-redact dollar strip cell, and vice versa.
        let dollarStrip = artifact.stripItems.first(where: { $0.id == "settled" })
        #expect(dollarStrip?.resolvedValue(for: .init(includePublicWallet: true)) == "Hidden")
        #expect(dollarStrip?.resolvedValue(for: .init(showDollarAmounts: true)) == "$14.82")
    }

    @Test("Autolaunch sanitizes slug, pins https://regents.sh, and keeps public wallet OFF by default")
    func autolaunchPublicWalletOptIn() {
        let wallet = "0x111122223333444455556666777788889999AAAA"
        let artifact = CloakShareArtifact.autolaunch(
            title: "REGENT Auction #12", detail: "Live clearing curve on Base",
            publicURLString: "https://regents.sh/autolaunch/auctions/regent-12", publicWalletAddress: wallet
        )
        #expect(artifact.availableToggles == [.includePublicWallet])
        let pubVideo = CloakSharePrivacyGuard.resolvedRemoteVideoURL(for: artifact, options: .init())
        #expect(pubVideo.map(CloakSharePrivacyGuard.isPinnedRegentsShareURL) == true)
        #expect(pubVideo?.absoluteString.contains("wallet=") == false)

        let walletStrip = artifact.stripItems.first(where: { $0.id == "addr" })
        #expect(walletStrip?.resolvedValue(for: .init(showDollarAmounts: true)) == "Not attached")
        #expect(walletStrip?.resolvedValue(for: .init(includePublicWallet: true))?.hasPrefix("0x1111") == true)

        let optIn = CloakSharePrivacyOptions(includePublicWallet: true)
        #expect(CloakSharePrivacyGuard.resolvedRemoteVideoURL(for: artifact, options: optIn)?.absoluteString.contains("wallet=\(wallet)") == true)

        // Malicious slug must never crash or escape host/path.
        let hostile = CloakShareArtifact.autolaunch(title: "Test", detail: "", publicURLString: "https://evil.example/../../a b?x=1")
        let hostileVideo = CloakSharePrivacyGuard.resolvedRemoteVideoURL(for: hostile, options: .init())
        #expect(hostileVideo.map(CloakSharePrivacyGuard.isPinnedRegentsShareURL) == true)
        #expect(hostileVideo?.path.contains("..") == false)
    }

    @Test("CloudProviderTokenLedger persists owner-only 0600 tokens and avoids fake curve at 0 tokens")
    func cloudProviderLifetimeLedger() throws {
        let emptyStats = CloudProviderLifetimeStats()
        #expect(emptyStats.cumulativeTrendSeries().isEmpty)

        let tmpDir = FileManager.default.temporaryDirectory.appendingPathComponent("cloak-token-ledger-test-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmpDir) }

        let ledgerURL = tmpDir.appendingPathComponent("tokens.json")
        let ledger = CloudProviderTokenLedger(fileURL: ledgerURL)
        ledger.record(providerID: "orbio_incognito", inputTokens: 12_000, outputTokens: 3_500, cachedTokens: 4_000)
        ledger.record(providerID: "orbio_gateway", inputTokens: 8_000, outputTokens: 1_500, cachedTokens: 0)

        let stats = ledger.stats(for: "orbio")
        #expect(stats.totalTokens == 25_000 && stats.cachedTokens == 4_000 && stats.requestCount == 2)
        let attrs = try FileManager.default.attributesOfItem(atPath: ledgerURL.path)
        #expect((attrs[.posixPermissions] as? NSNumber)?.intValue == 0o600)
        #expect(CloudProviderTokenLedger(fileURL: ledgerURL).stats(for: "orbio").totalTokens == 25_000)
        #expect(CloudProviderTokenLedger.formatCompactTokens(42_500) == "42.5K")
        #expect(CloudProviderTokenLedger.formatCompactTokens(1_250_000) == "1.25M")

        for platform in CloakSharePlatform.allCases {
            let art = CloakShareArtifact.cloudProvider(providerID: "venice", providerName: "Venice", domain: "venice.ai", privacyTier: "Private ZDR", websiteURL: URL(string: "https://venice.ai"), stats: stats, platform: platform)
            #expect(art.platform.footerLabel == "Cloak app on \(platform.rawValue)")
        }
    }

    @Test("Renders valid 1200×630 PNG cards across templates including zero-activity and NaN-guarded inputs")
    func rendersAllCardPNGTemplates() throws {
        let stats = CloudProviderLifetimeStats(inputTokens: 1_100_000, outputTokens: 320_000, cachedTokens: 250_000, requestCount: 412)
        var artifacts: [CloakShareArtifact] = [
            .bioProtein(preset: .ubiquitin, loadedPDB: nil, rmsdSeries: [0.5, .nan, 1.8, .infinity], isLocalOnly: true),
            .idleEarnings(network: "Darkbloom", modelName: "Qwen4-35B-A3B", tokensServed: 0, requestsServed: 0, uptimeLabel: "0m", throughputTPS: nil, earnedUSDFormatted: nil),
            .shieldSummary(totalRequests: 142, localRequests: 118, cloudRequests: 24, entitiesMasked: 39, secretsBlocked: 7, placeholdersRestored: 39, connectedAppCount: 4),
            .cloudProvider(providerID: "venice", providerName: "Venice", domain: "venice.ai", privacyTier: "Zero-Retention", websiteURL: URL(string: "https://venice.ai"), stats: stats, platform: .macOS),
            .cloudProvider(providerID: "near", providerName: "NEAR AI", domain: "cloud.near.ai", privacyTier: "Hardware TEE", websiteURL: URL(string: "https://cloud.near.ai"), stats: CloudProviderLifetimeStats(), platform: .linux),
            .pqaiWhirLab(numVariables: 16, committedWords: 65_536, commitMs: 42.3, openMs: 18.7, verifyMs: 3.1, wireBytes: 14_208, peakRssMB: 128.4, evidenceLevel: "pcs_opening_verified", backendRevision: "abcdef123456"),
        ]
        #if CLOAK_DEV_PRIVATE_FUNDS
        artifacts.append(.pqaiStarfish(chainLabel: "Ethereum · Tor", zirenLegLabel: "Ziren (Hash / WHIR)", verifiedBlocks: 128, verifiedMoves: 42))
        #endif

        for artifact in artifacts {
            let png = try CloakShareRenderer.renderCardPNG(artifact: artifact)
            #expect(png.count > 4_000 && Array(png.prefix(4)) == [0x89, 0x50, 0x4E, 0x47])
            let img = CGImageSourceCreateWithData(png as CFData, nil).flatMap { CGImageSourceCreateImageAtIndex($0, 0, nil) }
            #expect(img?.width == 1200 && img?.height == 630)
        }
    }

    @Test("Renders valid 1080×1350 H.264 MP4 Cloak Films for Bio 3D turntable, Cloud Provider, and Idle Earnings")
    func rendersReal1080x1350MP4Films() async throws {
        let stats = CloudProviderLifetimeStats(inputTokens: 420_000, outputTokens: 115_000, cachedTokens: 80_000, requestCount: 155)
        let samples: [CloakShareArtifact] = [
            .bioProtein(preset: .ubiquitin, loadedPDB: nil, rmsdSeries: [0.6, 1.3, 2.0, 1.4, 0.9], isLocalOnly: true),
            .cloudProvider(providerID: "phala", providerName: "Phala", domain: "phala.com", privacyTier: "Hardware TEE", websiteURL: URL(string: "https://phala.com"), stats: stats, platform: .windows),
            .idleEarnings(network: "Antseed", modelName: "Qwen4-35B-A3B", tokensServed: 94_000, requestsServed: 51, uptimeLabel: "2h 10m", throughputTPS: 49.2, earnedUSDFormatted: "$2.10"),
        ]
        for artifact in samples {
            let url = try await CloakShareRenderer.renderFilmMP4(artifact: artifact, durationSeconds: 0.4, fps: 15)
            defer { try? FileManager.default.removeItem(at: url) }
            let fileSize = (try FileManager.default.attributesOfItem(atPath: url.path)[.size] as? NSNumber)?.intValue ?? 0
            #expect(fileSize > 10_000)
            let asset = AVURLAsset(url: url)
            let tracks = try await asset.loadTracks(withMediaType: .video)
            #expect(tracks.count == 1)
            #expect(try await tracks[0].load(.naturalSize) == CGSize(width: 1080, height: 1350))
            #expect(CMTimeGetSeconds(try await asset.load(.duration)) >= 0.3)
        }
    }

    @Test("Private Funds balance and rail views contain zero share UI references")
    func privateFundsZeroShareBoundary() throws {
        let appSources = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("Sources/RegentsCloak")
        for file in ["ShieldedWalletView.swift", "ShieldedPrivacyPoolsView.swift", "ShieldedWalletPoolView.swift", "ZcashWalletView.swift", "AztecWorkspaceView.swift", "SealWorkspaceView.swift"] {
            let path = appSources.appendingPathComponent(file)
            guard FileManager.default.fileExists(atPath: path.path) else { continue }
            let src = try String(contentsOf: path, encoding: .utf8)
            #expect(!src.contains("CloakShareSheet") && !src.contains("CloakShareTriggerButton"), "Unexpected share UI in \(file)")
        }
    }
}
