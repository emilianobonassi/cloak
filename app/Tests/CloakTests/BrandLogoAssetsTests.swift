import AppKit
import Foundation
import Testing

@Suite("Brand Logo Assets")
struct BrandLogoAssetsTests {
    private static let prodLogos: [String] = [
        "akashml", "antseed", "arkhai", "aztec", "base", "bio", "blackthorn", "boundless", "chutes",
        "darkbloom", "darkbloom-wordmark", "deepinfra", "engy", "gray", "imd", "malibu",
        "molecule", "monerium", "near", "opengradient-dark", "opengradient-light",
        "openrouter-dark", "openrouter-light", "orbio", "pearl", "phala", "poidh",
        "prime", "privacy-pools", "qwen", "railgun", "seal", "surplus", "tacit",
        "taskmarket", "techtree", "tempo", "thinking-machines", "venice", "visa", "yukon", "zcash",
    ]
    private static let devLogos: [String] = []
    private static let forbiddenProdSubstrings: [String] = []

    private static var repoRoot: URL {
        // app/Tests/CloakTests/BrandLogoAssetsTests.swift -> repo root is 3 levels up
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
    }

    @Test("Every production macOS logo asset exists and decodes cleanly")
    func prodLogosDecode() throws {
        let dir = Self.repoRoot.appendingPathComponent("app/Sources/RegentsCloak/Resources/Logos", isDirectory: true)
        let files = try FileManager.default.contentsOfDirectory(atPath: dir.path).sorted()
        #expect(files == Self.prodLogos.map { "\($0).png" }.sorted())

        for name in Self.prodLogos {
            let url = dir.appendingPathComponent("\(name).png")
            let image = try #require(NSImage(contentsOf: url), "Failed to decode \(name).png")
            #expect(image.size.width >= 64 && image.size.height >= 64, "Logo \(name).png too small: \(image.size)")
            let lower = name.lowercased()
            for forbidden in Self.forbiddenProdSubstrings {
                #expect(!lower.contains(forbidden), "Dev-only preview token '\(forbidden)' leaked into prod logo '\(name)'")
            }
        }
    }

    @Test("Dev-only preview logos remain isolated under Dev/Logos and decode cleanly")
    func devLogosIsolatedAndDecode() throws {
        let dir = Self.repoRoot.appendingPathComponent("app/Sources/RegentsCloak/Dev/Logos", isDirectory: true)
        guard FileManager.default.fileExists(atPath: dir.path) else {
            #expect(Self.devLogos.isEmpty)
            return
        }
        let files = try FileManager.default.contentsOfDirectory(atPath: dir.path).sorted()
        #expect(files == Self.devLogos.map { "\($0).png" })

        for name in Self.devLogos {
            let url = dir.appendingPathComponent("\(name).png")
            let image = try #require(NSImage(contentsOf: url), "Failed to decode dev logo \(name).png")
            #expect(image.size.width >= 64 && image.size.height >= 64, "Dev logo \(name).png too small: \(image.size)")
        }
    }
}
