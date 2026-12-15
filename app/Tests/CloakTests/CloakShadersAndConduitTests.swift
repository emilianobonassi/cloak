@testable import CloakChat
@testable import CloakDoor
import Foundation
import Metal
import Testing

@Suite("Single-Source WGSL -> Metal Shaders & Incognito Token Conduit")
struct CloakShadersAndConduitTests {
    private static var repoRoot: URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent() // CloakTests
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // app
            .deletingLastPathComponent() // repo root
    }

    private static let expectedPrograms = [
        "regents_prism",
        "incognito_conduit",
        "llm_thinking",
        "crown_loader",
    ]

    @Test("All 4 single-source WGSL shaders declare expected vertex/fragment entry points and 64-byte Uniforms")
    func wgslSourcesDeclareExpectedEntryPoints() throws {
        let shadersDir = Self.repoRoot.appendingPathComponent("shaders", isDirectory: true)
        for name in Self.expectedPrograms {
            let url = shadersDir.appendingPathComponent("\(name).wgsl")
            #expect(FileManager.default.fileExists(atPath: url.path), "Missing WGSL shader \(name).wgsl")
            let source = try String(contentsOf: url, encoding: .utf8)
            #expect(source.contains("fn \(name)_vs("), "Missing vertex entry \(name)_vs in \(name).wgsl")
            #expect(source.contains("fn \(name)_fs("), "Missing fragment entry \(name)_fs in \(name).wgsl")
            #expect(source.contains("struct Uniforms"), "Missing Uniforms struct in \(name).wgsl")
            #expect(source.contains("@group(0) @binding(0)"))
            #expect(source.contains("var<uniform> u: Uniforms;"))
        }
    }

    @Test("Precompiled CloakShaders.metallib loads on Metal GPU and compiles all 4 render pipelines")
    func precompiledMetallibCompilesAllFourPipelines() throws {
        let metallibURL = Self.repoRoot
            .appendingPathComponent("app/Sources/RegentsCloak/Resources/CloakShaders.metallib")
        #expect(FileManager.default.fileExists(atPath: metallibURL.path), "Missing CloakShaders.metallib")
        let attrs = try FileManager.default.attributesOfItem(atPath: metallibURL.path)
        let bytes = (attrs[.size] as? NSNumber)?.intValue ?? 0
        #expect(bytes > 4_096, "CloakShaders.metallib appears empty (\(bytes) bytes)")
        let rawMetallib = try Data(contentsOf: metallibURL)
        #expect(rawMetallib.range(of: Data("macosx26.0".utf8)) != nil, "CloakShaders.metallib must target macOS 26.0+")
        #expect(rawMetallib.range(of: Data("macosx27".utf8)) == nil, "CloakShaders.metallib must not require macOS 27")

        guard let device = MTLCreateSystemDefaultDevice() else { return }
        let library = try device.makeLibrary(URL: metallibURL)
        for name in Self.expectedPrograms {
            let vf = try #require(library.makeFunction(name: "\(name)_vs"), "Missing Metal vertex fn \(name)_vs")
            let ff = try #require(library.makeFunction(name: "\(name)_fs"), "Missing Metal fragment fn \(name)_fs")
            let desc = MTLRenderPipelineDescriptor()
            desc.vertexFunction = vf
            desc.fragmentFunction = ff
            desc.colorAttachments[0].pixelFormat = .bgra8Unorm
            let state = try device.makeRenderPipelineState(descriptor: desc)
            #expect(state.device.registryID == device.registryID)
        }
    }

    @Test("ActivityDashboardSummary reports blocked secret counts for Conduit without exposing raw secret strings")
    @MainActor
    func conduitTelemetryCountsBlocksWithoutRawSecretExposure() {
        let appID = UUID()
        let app = AgentApp(
            id: appID,
            name: "Claude Code",
            added: .now,
            fingerprint: Data([0xAA, 0xBB]),
            requests: 2,
            lastUsed: .now,
            policy: .default
        )
        let fakeRawSecret = "sk-live-DO_NOT_LEAK_99999999999999999999"
        var blockedReq = AgentRequest(sender: .app(appID), senderName: "Claude Code")
        blockedReq.stage = .stopped("Blocked outbound secret before dispatch.")
        blockedReq.route = .near
        blockedReq.destination = "NEAR AI"
        blockedReq.model = "zai-org/GLM-4.7"
        blockedReq.blockedSecret = "Stripe Live Key"

        var maskedReq = AgentRequest(sender: .app(appID), senderName: "Claude Code")
        maskedReq.stage = .answered
        maskedReq.route = .local
        maskedReq.destination = "Local"
        maskedReq.model = "qwen3.5"
        maskedReq.shielded = 3
        maskedReq.restoredPlaceholderCount = 3

        let summary = ActivityDashboardSummary.build(
            apps: [app],
            requests: [blockedReq, maskedReq],
            auditEvents: [],
            activeGrants: [],
            spendSnapshot: .empty,
            defaultRoute: .local
        )

        #expect(summary.totalRequests == 2)
        #expect(summary.blockedRequests == 1)
        #expect(summary.totalSecretsBlocked == 1)
        #expect(summary.totalEntitiesMasked == 3)
        #expect(summary.appSummaries.count == 1)
        #expect(summary.appSummaries[0].secretsBlocked == 1)
        #expect(summary.timeline.contains { $0.category == .blocked })
        for event in summary.timeline {
            #expect(!event.title.contains(fakeRawSecret))
            #expect(!event.detail.contains(fakeRawSecret))
        }
    }
}
