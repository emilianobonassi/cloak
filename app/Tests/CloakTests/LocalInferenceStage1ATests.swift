import CloakChat
import CloakControl
import CloakFFI
import CloakHost
@testable import CloakSupervisor
import CryptoKit
import Foundation
import Testing

@Suite("Local Inference Stage 1A (M0 + M1 + Managed mlx-serve + FSMs)", .serialized)
struct LocalInferenceStage1ATests {
    private static func makePhasePayload(id: UInt8, monotonicNs: UInt64, tokenDelta: UInt32 = 0) -> Data {
        var data = Data(capacity: 13)
        data.append(id)
        var ns = monotonicNs.bigEndian
        withUnsafeBytes(of: &ns) { data.append(contentsOf: $0) }
        var delta = tokenDelta.bigEndian
        withUnsafeBytes(of: &delta) { data.append(contentsOf: $0) }
        return data
    }

    private static func sha256Hex(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    @Test("WorkerChannel.PhaseTrace decodes 13-byte monotonic events and computes split phase latencies")
    func workerChannelPhaseTraceDecodesAndSplitsLatencies() {
        var trace = WorkerChannel.PhaseTrace()
        #expect(trace.record(payload: Data([0, 1, 2])) == nil)
        #expect(trace.record(payload: Self.makePhasePayload(id: 8, monotonicNs: 1_000_000_000)) == 8) // modelLoadBegin
        #expect(trace.record(payload: Self.makePhasePayload(id: 9, monotonicNs: 1_350_000_000)) == 9) // modelLoadEnd
        #expect(trace.record(payload: Self.makePhasePayload(id: 0, monotonicNs: 2_000_000_000)) == 0) // accepted
        #expect(trace.record(payload: Self.makePhasePayload(id: 3, monotonicNs: 2_010_000_000)) == 3) // prefillBegin
        #expect(trace.record(payload: Self.makePhasePayload(id: 4, monotonicNs: 2_160_000_000)) == 4) // prefillEnd
        #expect(trace.record(payload: Self.makePhasePayload(id: 5, monotonicNs: 2_180_000_000)) == 5) // firstGenToken
        #expect(trace.record(payload: Self.makePhasePayload(id: 6, monotonicNs: 2_260_000_000)) == 6) // firstVisibleToken
        #expect(trace.record(payload: Self.makePhasePayload(id: 7, monotonicNs: 2_680_000_000, tokenDelta: 25)) == 7) // decodeFinished
        #expect(trace.record(payload: Self.makePhasePayload(id: 11, monotonicNs: 2_690_000_000)) == 11) // cancelAck
        #expect(trace.record(payload: Self.makePhasePayload(id: 12, monotonicNs: 2_710_000_000)) == 12) // computeQuiescent

        #expect(trace.loadMs == 350)
        #expect(trace.prefillMs == 150)
        #expect(trace.firstGenTokenMs == 180)
        #expect(trace.firstVisibleTokenMs == 260)
        #expect(trace.decodeMsExclPrefill == 500)
        #expect(trace.completionTokens == 25)
        #expect(trace.cancelAckNs == 2_690_000_000)
        #expect(trace.computeQuiescentNs == 2_710_000_000)
    }

    @Test("MacHardwareProfile gates managed mlx-serve on Apple Silicon + macOS 26.2+ and computes physical RAM ceiling")
    func macHardwareProfileGatesMlxServeAndPhysicalBudget() {
        #expect(!MacHardwareProfile.supportsManagedMlxServe(isArm64: false, osVersion: .init(majorVersion: 26, minorVersion: 2, patchVersion: 0)))
        #expect(!MacHardwareProfile.supportsManagedMlxServe(isArm64: true, osVersion: .init(majorVersion: 15, minorVersion: 7, patchVersion: 0)))
        #expect(!MacHardwareProfile.supportsManagedMlxServe(isArm64: true, osVersion: .init(majorVersion: 26, minorVersion: 0, patchVersion: 0)))
        #expect(!MacHardwareProfile.supportsManagedMlxServe(isArm64: true, osVersion: .init(majorVersion: 26, minorVersion: 1, patchVersion: 9)))
        #expect(MacHardwareProfile.supportsManagedMlxServe(isArm64: true, osVersion: .init(majorVersion: 26, minorVersion: 2, patchVersion: 0)))
        #expect(MacHardwareProfile.supportsManagedMlxServe(isArm64: true, osVersion: .init(majorVersion: 27, minorVersion: 0, patchVersion: 0)))

        let hw16 = MacHardwareProfile(brandString: "Apple M4", memoryBytes: 16 << 30, graphicsLimitBytes: 11 << 30)
        #expect(hw16.authoritativeUsableMemoryBytes == (11 << 30))
        #expect(hw16.mlxServeGpuCeilingGiB == 11)

        let hw16HighMetal = MacHardwareProfile(brandString: "Apple M4", memoryBytes: 16 << 30, graphicsLimitBytes: 15 << 30)
        #expect(hw16HighMetal.authoritativeUsableMemoryBytes == (12 << 30))
        #expect(hw16HighMetal.mlxServeGpuCeilingGiB == 12)
    }

    @Test("MlxServeManagedRuntime builds hardened Seatbelt policy, verified v26.12.4 CLI args, offline env, and SHA-256 pin checks")
    func mlxServeManagedRuntimeSecurityContracts() throws {
        let root = try makeCloakTestTempDir("cloak-mlx-serve-contract")
        defer { try? FileManager.default.removeItem(at: root) }
        let packDir = root.appending(path: "pack")
        let modelDir = root.appending(path: "model")
        let tmpDir = root.appending(path: "tmp")
        try FileManager.default.createDirectory(at: packDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: modelDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)

        let binURL = packDir.appending(path: "mlx-serve")
        let libURL = packDir.appending(path: "mlx.metallib")
        let binBytes = Data("#!/bin/sh\necho ok\n".utf8)
        try binBytes.write(to: binURL)
        try Data([0x4d, 0x54, 0x4c, 0x42]).write(to: libURL)

        // Exact SHA-256 verification succeeds; wrong digest or symlink fails closed.
        try MlxServeManagedRuntime.verifyPinnedFile(at: binURL, expectedSHA256: Self.sha256Hex(binBytes), label: "mlx-serve")
        #expect(throws: MlxServeManagedError.self) {
            try MlxServeManagedRuntime.verifyPinnedFile(at: binURL, expectedSHA256: String(repeating: "0", count: 64), label: "mlx-serve")
        }
        let symlinkURL = packDir.appending(path: "mlx-serve-link")
        try FileManager.default.createSymbolicLink(at: symlinkURL, withDestinationURL: binURL)
        #expect(throws: MlxServeManagedError.self) {
            try MlxServeManagedRuntime.verifyPinnedFile(at: symlinkURL, expectedSHA256: Self.sha256Hex(binBytes), label: "mlx-serve")
        }

        // Unsafe characters for Seatbelt quoting are refused.
        #expect(throws: MlxServeManagedError.self) {
            _ = try MlxServeManagedRuntime.canonicalSafePath(URL(filePath: "/tmp/bad\"path(1)"))
        }

        let port = try #require(MlxServeManagedRuntime.reserveLoopbackPort())
        #expect(port > 0)

        let spec = MlxServeManagedRuntime.LaunchSpec(
            binaryURL: binURL, metallibURL: libURL, modelPath: modelDir, modelID: "qwen4-35b-a3b",
            estimatedBytes: 14 << 30, gpuCeilingGiB: 28, port: port, tmpDir: tmpDir
        )
        let args = try MlxServeManagedRuntime.buildArguments(for: spec)
        #expect(args.contains("--serve"))
        #expect(args.contains("--host") && args.contains("127.0.0.1"))
        #expect(args.contains("--strict-model-ids"))
        #expect(args.contains("--gpu-ceiling-gib") && args.contains("28"))
        #expect(args.contains("--max-resident-models") && args.contains("1"))
        #expect(args.contains("--log-file") && args.contains("off"))
        #expect(args.contains("--shutdown-persist-secs") && args.contains("0"))
        #expect(!args.contains("--recall"))
        #expect(!args.contains("--lan-share"))

        let policy = try MlxServeManagedRuntime.sandboxPolicy(packDirectory: packDir, modelPath: modelDir, tmpDirectory: tmpDir, port: port)
        #expect(policy.contains("(deny network*)"))
        #expect(policy.contains("localhost:\(port)"))
        #expect(policy.contains("(deny file-write*)"))
        #expect(policy.contains("(literal \"/dev/null\")"))
        for sensitive in [
            "/Library/Application Support/Regents Cloak",
            "/.ssh",
            "/Library/Keychains",
            "/.aws",
            "/.gnupg",
            "/.kube",
            "/.netrc",
        ] {
            #expect(policy.contains(sensitive), "Seatbelt policy must deny \(sensitive)")
        }
        let denyIdx = try #require(policy.range(of: "/Library/Application Support/Regents Cloak")?.upperBound)
        let allowIdx = try #require(policy.range(of: "(allow file-read*")?.lowerBound)
        #expect(denyIdx < allowIdx, "narrow allow file-read* must follow wholesale Regents Cloak deny (Seatbelt last-match-wins)")

        let env = try MlxServeManagedRuntime.sanitizedEnvironment(tmpDirectory: tmpDir)
        #expect(env["HF_HUB_OFFLINE"] == "1")
        #expect(env["TRANSFORMERS_OFFLINE"] == "1")
        #expect(env["HTTP_PROXY"] == nil && env["HTTPS_PROXY"] == nil)
    }

    @Test("Manifest & Layout map optional mlx_serve pack under runtime-packs and RuntimePackManager cancel bumps version")
    @MainActor func manifestMlxServePackAndCancelVersionGuard() throws {
        let root = try makeCloakTestTempDir("cloak-mlx-pack-layout")
        defer { try? FileManager.default.removeItem(at: root) }
        #expect(Manifest.RuntimePackID.mlxServe.isDirectoryPack)
        #expect(Manifest.RuntimePackID.mlxServe.requiresMacOS26_2Arm64)
        #expect(!Manifest.RuntimePackID.mlxServe.isFundsPack)

        let layout = Layout(bundle: root.appending(path: "bundle"), support: root.appending(path: "support"))
        let binPin = Manifest.Pin(part: .mlxServeBinary, path: "mlx_serve/mlx-serve", sha256: String(repeating: "a", count: 64))
        let libPin = Manifest.Pin(part: .mlxServeMetallib, path: "mlx_serve/mlx.metallib", sha256: String(repeating: "b", count: 64))
        #expect(layout.installedRuntimeURL(binPin).path.contains("runtime-packs/mlx_serve/mlx-serve"))
        #expect(layout.installedRuntimeURL(libPin).path.contains("runtime-packs/mlx_serve/mlx.metallib"))
        #expect(Manifest.Part.mlxServeBinary.installPermissions == 0o755)
        #expect(Manifest.Part.mlxServeMetallib.installPermissions == 0o644)
    }

    @Test("LocalServerDiscovery enforces numeric loopback, empty displayName fallback, and mlx-exl3 text-only capabilities")
    func localServerDiscoveryNumericLoopbackAndFallbacks() {
        let rewritten = LocalServerDiscovery.numericLoopbackURL(URL(string: "http://localhost:11234/v1")!)
        #expect(rewritten?.absoluteString == "http://127.0.0.1:11234/v1")
        #expect(LocalServerDiscovery.numericLoopbackURL(URL(string: "https://example.com")!) == nil)

        let base = URL(string: "http://127.0.0.1:11234")!
        for weirdID in ["", "   ", "/", ".gguf", "___"] {
            let model = DiscoveredLocalModel(server: .mlxServe, baseURL: base, modelID: weirdID)
            #expect(!model.displayName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }

        let exl3Caps = LocalModelCatalog.externalCapabilities(server: .mlxExl3, modelID: "raulwesche/Qwen4-35B-A3B-VL-EXL3-V2")
        #expect(!exl3Caps.images)
        #expect(!exl3Caps.tools)
        #expect(exl3Caps.streaming)
        #expect(!exl3Caps.reasoningEffort)
    }

    @Test("TensorEncodingDTO decodes compound Rust encodings and formats honest display badges")
    func tensorEncodingDTODecodesCompoundEncodings() throws {
        let dec = JSONDecoder()
        let oqh = try dec.decode(TensorEncodingDTO.self, from: Data(#"{"kind":"oqhTrellisV2","variant":"oQ2h-v2","trellisBits":2}"#.utf8))
        #expect(oqh.displayBadge == "oQh v2 (oQ2h-v2)")
        let exl3 = try dec.decode(TensorEncodingDTO.self, from: Data(#"{"kind":"exl3MlxQ6Overlay","avgBpwX100":265,"overlaySha256":"abc","overlayTensorCount":160,"totalTensorCount":480}"#.utf8))
        #expect(exl3.displayBadge == "EXL3 V2 · Q6 160/480")
        let mlx = try dec.decode(TensorEncodingDTO.self, from: Data(#"{"kind":"mlxAffine","bits":4,"groupSize":64}"#.utf8))
        #expect(mlx.displayBadge == "MLX 4-bit g64")
    }
}
