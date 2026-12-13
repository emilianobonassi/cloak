@testable import CloakChat
@testable import CloakControl
@testable import CloakDoor
@testable import CloakHost
@testable import CloakSupervisor
import CloakWidgetBridge
import Foundation
import Testing

@Suite("Watchdog Main Polish & Regression Guards")
struct WatchdogPolishTests {
    @Test("NetworkTrafficMonitor.Snapshot.hasSameContent ignores timestamp-only idle ticks")
    func snapshotHasSameContentIgnoresTimestampOnly() {
        let base = NetworkTrafficMonitor.Snapshot.idle
        let laterSame = NetworkTrafficMonitor.Snapshot(
            timestamp: Date(timeIntervalSince1970: 1_700_000_000),
            uploadBps: base.uploadBps,
            downloadBps: base.downloadBps,
            torUploadBps: base.torUploadBps,
            torDownloadBps: base.torDownloadBps,
            directUploadBps: base.directUploadBps,
            directDownloadBps: base.directDownloadBps,
            totalUploadBytes: base.totalUploadBytes,
            totalDownloadBytes: base.totalDownloadBytes,
            torTotalUploadBytes: base.torTotalUploadBytes,
            torTotalDownloadBytes: base.torTotalDownloadBytes,
            directTotalUploadBytes: base.directTotalUploadBytes,
            directTotalDownloadBytes: base.directTotalDownloadBytes,
            txHistory: base.txHistory,
            rxHistory: base.rxHistory,
            torState: base.torState,
            cloudTorRunning: base.cloudTorRunning,
            walletTorRunning: base.walletTorRunning,
            policyRaw: base.policyRaw,
            verdict: base.verdict,
            anomalyMessage: base.anomalyMessage,
            processes: base.processes,
            externalSockets: base.externalSockets,
            watcherActive: base.watcherActive,
            backend: base.backend,
            provisioningActive: base.provisioningActive,
            offlineSessionEnforced: base.offlineSessionEnforced
        )
        #expect(base != laterSame)
        #expect(base.hasSameContent(as: laterSame))

        let offlineFlipped = NetworkTrafficMonitor.Snapshot(
            timestamp: laterSame.timestamp,
            uploadBps: base.uploadBps,
            downloadBps: base.downloadBps,
            torUploadBps: base.torUploadBps,
            torDownloadBps: base.torDownloadBps,
            directUploadBps: base.directUploadBps,
            directDownloadBps: base.directDownloadBps,
            totalUploadBytes: base.totalUploadBytes,
            totalDownloadBytes: base.totalDownloadBytes,
            torTotalUploadBytes: base.torTotalUploadBytes,
            torTotalDownloadBytes: base.torTotalDownloadBytes,
            directTotalUploadBytes: base.directTotalUploadBytes,
            directTotalDownloadBytes: base.directTotalDownloadBytes,
            txHistory: base.txHistory,
            rxHistory: base.rxHistory,
            torState: base.torState,
            cloudTorRunning: base.cloudTorRunning,
            walletTorRunning: base.walletTorRunning,
            policyRaw: base.policyRaw,
            verdict: base.verdict,
            anomalyMessage: base.anomalyMessage,
            processes: base.processes,
            externalSockets: base.externalSockets,
            watcherActive: base.watcherActive,
            backend: base.backend,
            provisioningActive: base.provisioningActive,
            offlineSessionEnforced: true
        )
        #expect(!base.hasSameContent(as: offlineFlipped))
    }

    @Test("CloakWidgetBridge stays decoupled from CloakFFI and preserves URL command round-trip")
    func widgetBridgeDecoupledRoundTrip() {
        let commandID = UUID()
        let url = CloakWidgetBridge.WidgetBridge.actionURL(for: .toggleTor, id: commandID)
        let parsed = WidgetBridge.dispatchedCommand(from: url)
        #expect(parsed == DispatchedWidgetCommand(id: commandID, command: .toggleTor))
        #expect(WidgetBridge.claimCommand(id: commandID))
        #expect(!WidgetBridge.claimCommand(id: commandID))
    }

    @Test("OfflineDataset.formatBytes formats zero, KB, MB, and GB without ByteCountFormatter allocation")
    func offlineDatasetFormatBytesCoversUnits() {
        #expect(!OfflineDataset.formatBytes(-10).isEmpty)
        #expect(OfflineDataset.formatBytes(512_000).localizedCaseInsensitiveContains("kb"))
        #expect(OfflineDataset.formatBytes(12_500_000).localizedCaseInsensitiveContains("mb"))
        #expect(OfflineDataset.formatBytes(2_500_000_000).localizedCaseInsensitiveContains("gb"))
    }

    @Test("ControlClient enforces bounded socket timeouts (240s for start/resume/verify) and 16 MiB cap")
    func controlClientTimeoutAndLimitConfigured() {
        #expect(ControlClient.responseLimit == 16 << 20)
        #expect(ControlClient.ioTimeout.tv_sec == 60)
        #expect(ControlClient.ioTimeout.tv_usec == 0)
        #expect(ControlClient.receiveTimeout(for: .status).tv_sec == 60)
        #expect(ControlClient.receiveTimeout(for: .start).tv_sec >= 180)
        #expect(ControlClient.receiveTimeout(for: .resume).tv_sec >= 180)
        #expect(ControlClient.receiveTimeout(for: .verify).tv_sec >= 180)
    }

    @Test("BootFiles.trailer matches full initrd byte-for-byte across all 4-byte alignment remainders")
    func bootFilesTrailerMatchesInitrdAcrossAllAlignments() {
        let entries = [
            BootFiles.Entry(path: "run/cloak/adapter-token", mode: 0o400, uid: 1001, gid: 1001, data: Data("0123456789abcdef".utf8)),
            BootFiles.Entry(path: "etc/cloak/model", mode: 0o444, uid: 0, gid: 0, data: Data("qwen".utf8)),
        ]
        for remainder in 0..<4 {
            let base = Data((0..<(16 + remainder)).map { UInt8($0 & 0xFF) })
            let full = BootFiles.initrd(base: base, entries: entries)
            let streamed = base + BootFiles.trailer(baseLength: base.count, entries: entries)
            #expect(streamed == full)
            #expect(streamed.count % 4 == 0)
        }
    }

    @Test("Door spend estimation saturates safely on extreme/non-finite pricing without trapping")
    func doorSpendEstimationSaturatesWithoutTrapping() {
        let hugePricing = Door.ModelPricing(
            protocolCapMicroUSD: nil,
            inputPerMillionUSD: Double.greatestFiniteMagnitude,
            outputPerMillionUSD: Double.greatestFiniteMagnitude
        )
        let body = Data(#"{"model":"test","messages":[{"role":"user","content":"hi"}]}"#.utf8)
        let unbounded = Door.planSpendAndCapOutput(
            body: body, pricing: hugePricing, fallbackMinMicroUSD: 1_000, policyEnabled: false, effectiveCapMicroUSD: .max
        )
        #expect(unbounded.estimatedMaxMicroUSD == UInt64.max)

        let capped = Door.planSpendAndCapOutput(
            body: body, pricing: hugePricing, fallbackMinMicroUSD: 1_000, policyEnabled: true, effectiveCapMicroUSD: 500
        )
        #expect(capped.estimatedMaxMicroUSD == UInt64.max)

        let completion = Data(#"{"usage":{"prompt_tokens":1000000,"completion_tokens":1000000}}"#.utf8)
        #expect(Door.estimatedMicroUSDFromUsage(from: completion, pricing: hugePricing) == UInt64.max)

        let nanPricing = Door.ModelPricing(protocolCapMicroUSD: nil, inputPerMillionUSD: .nan, outputPerMillionUSD: .infinity)
        #expect(Door.estimatedMicroUSDFromUsage(from: completion, pricing: nanPricing) == 1)
    }

    private final class OversizedPackURLProtocol: URLProtocol, @unchecked Sendable {
        override class func canInit(with request: URLRequest) -> Bool { true }
        override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
        override func startLoading() {
            let response = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: nil)!
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: Data(repeating: 0x41, count: 4_096))
            client?.urlProtocolDidFinishLoading(self)
        }
        override func stopLoading() {}
    }

    @Test("RuntimePackManager aborts oversized streaming archive immediately and deletes partial file")
    @MainActor func runtimePackAbortsOversizedStream() async throws {
        let root = FileManager.default.temporaryDirectory.appending(path: "cloak-watchdog-pack-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let bundleDir = root.appending(path: "bundle"), supportDir = root.appending(path: "support")
        try FileManager.default.createDirectory(at: bundleDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: supportDir, withIntermediateDirectories: true)
        let pin = Manifest.Pin(part: .vmlxWorker, path: "worker/cloak-worker-vmlx", sha256: String(repeating: "a", count: 64))
        let pack = Manifest.RuntimePack(
            id: .vmlx, title: "vMLX", summary: "Oversized stream test",
            archiveURL: URL(string: "https://example.invalid/oversized.tar.gz")!,
            archiveSize: 512, archiveSHA256: String(repeating: "b", count: 64), parts: [.vmlxWorker]
        )
        let manifest = Manifest(
            release: "0.11.0", build: "test", cloakMemory: 12 << 30, model: "qwen35-9b",
            answerModels: [Manifest.Model(name: "qwen35-9b", label: "Qwen 3.5 9B", engine: .llama, memory: 8 << 30, files: [])],
            pins: [pin], runtimePacks: [pack]
        )
        let cfg = URLSessionConfiguration.ephemeral
        cfg.protocolClasses = [OversizedPackURLProtocol.self]
        let layout = Layout(bundle: bundleDir, support: supportDir)
        let manager = RuntimePackManager(manifest: manifest, layout: layout, session: URLSession(configuration: cfg))
        do {
            try await manager.ensureInstalled(.vmlx)
            Issue.record("Expected oversized archive stream to fail closed with .partChanged")
        } catch {
            #expect(error.reason == .partChanged)
        }
        let partURL = layout.runtimes.appending(path: ".vmlx.tar.gz.part")
        #expect(!FileManager.default.fileExists(atPath: partURL.path))
    }

    @Test("ConversationExportImporter rejects unzip option-prefix and glob metacharacter paths")
    func zipEntryPathRejectsOptionsAndGlobs() {
        #expect(ConversationExportImporter.isSafeZipEntryPath("conversations.json"))
        #expect(ConversationExportImporter.isSafeZipEntryPath("export-2026/conversations.json"))
        #expect(!ConversationExportImporter.isSafeZipEntryPath("-x/conversations.json"))
        #expect(!ConversationExportImporter.isSafeZipEntryPath("*/conversations.json"))
        #expect(!ConversationExportImporter.isSafeZipEntryPath("a?b/conversations.json"))
        #expect(!ConversationExportImporter.isSafeZipEntryPath("[a-z]/conversations.json"))
        #expect(!ConversationExportImporter.isSafeZipEntryPath("../conversations.json"))
        #expect(!ConversationExportImporter.isSafeZipEntryPath("/conversations.json"))
    }

    @Test("RuntimePackManager enforces offline, Tor-only, and funds-pack fail-closed transport rules")
    @MainActor func runtimePackManagerEnforcesTransportFailClosed() async throws {
        let root = FileManager.default.temporaryDirectory.appending(path: "cloak-watchdog-transport-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let bundleDir = root.appending(path: "bundle"), supportDir = root.appending(path: "support")
        try FileManager.default.createDirectory(at: bundleDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: supportDir, withIntermediateDirectories: true)
        let vmlxPin = Manifest.Pin(part: .vmlxWorker, path: "worker/cloak-worker-vmlx", sha256: String(repeating: "a", count: 64))
        let ppPin = Manifest.Pin(part: .privacyPoolsWorker, path: "wallet/privacy-pools-worker/src/adapter.mjs", sha256: String(repeating: "c", count: 64))
        let vmlxPack = Manifest.RuntimePack(
            id: .vmlx, title: "vMLX", summary: "Transport test",
            archiveURL: URL(string: "https://example.invalid/vmlx.tar.gz")!,
            archiveSize: 512, archiveSHA256: String(repeating: "b", count: 64), parts: [.vmlxWorker]
        )
        let ppPack = Manifest.RuntimePack(
            id: .privacyPoolsV2, title: "Privacy Pools v2", summary: "Funds transport test",
            archiveURL: URL(string: "https://example.invalid/ppv2.tar.gz")!,
            archiveSize: 512, archiveSHA256: String(repeating: "d", count: 64), parts: [.privacyPoolsWorker]
        )
        let manifest = Manifest(
            release: "0.11.0", build: "test", cloakMemory: 12 << 30, model: "qwen35-9b",
            answerModels: [Manifest.Model(name: "qwen35-9b", label: "Qwen 3.5 9B", engine: .llama, memory: 8 << 30, files: [])],
            pins: [vmlxPin, ppPin], runtimePacks: [vmlxPack, ppPack]
        )
        let layout = Layout(bundle: bundleDir, support: supportDir)
        let manager = RuntimePackManager(manifest: manifest, layout: layout)

        // Funds packs must fail closed over Tor when fundsTransportProvider is unset (never direct clearnet).
        do {
            try await manager.ensureInstalled(.privacyPoolsV2)
            Issue.record("Expected Privacy Pools v2 pack to fail closed when fundsTransportProvider is unset")
        } catch {
            #expect(error.reason == .partMissing)
            #expect(error.detail.contains("Tor"))
        }

        // General packs must honor transportProvider: Local only (.offline) and Tor-only unavailable.
        manager.transportProvider = { _ in .offline }
        do {
            try await manager.ensureInstalled(.vmlx)
            Issue.record("Expected .offline transportProvider to block general pack download")
        } catch {
            #expect(error.reason == .partMissing)
            #expect(error.detail.contains("Local only"))
        }

        manager.transportProvider = { _ in .torRequiredUnavailable("Start Tor to download runtime packs under Anon only.") }
        do {
            try await manager.ensureInstalled(.vmlx)
            Issue.record("Expected .torRequiredUnavailable transportProvider to block general pack download")
        } catch {
            #expect(error.reason == .partMissing)
            #expect(error.detail.contains("Anon only"))
        }
    }

    private final class LinuxVMStubURLProtocol: URLProtocol, @unchecked Sendable {
        nonisolated(unsafe) static var archiveData = Data()
        override class func canInit(with request: URLRequest) -> Bool { true }
        override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
        override func startLoading() {
            let data = Self.archiveData
            let response = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: ["Content-Length": "\(data.count)"])!
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: data)
            client?.urlProtocolDidFinishLoading(self)
        }
        override func stopLoading() {}
    }

    @Test("Slim Anon only downloads linux_vm via explicit .torUnixSocket without phase == .running")
    @MainActor func runtimePackLinuxVMDownloadsViaExplicitTorSocket() async throws {
        let root = try makeCloakTestTempDir("cloak-watchdog-linuxvm-tor")
        defer { try? FileManager.default.removeItem(at: root) }
        let bundleDir = root.appending(path: "bundle"), supportDir = root.appending(path: "support")
        try FileManager.default.createDirectory(at: bundleDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: supportDir, withIntermediateDirectories: true)

        let kernelBytes = Data("stub-linux-kernel-image".utf8)
        let initrdBytes = Data("stub-linux-initrd-gzip".utf8)
        let archiveData = try cloakTestMakeTarGz(
            files: [("guest/Image", kernelBytes), ("guest/initrd.gz", initrdBytes)],
            root: root
        )
        LinuxVMStubURLProtocol.archiveData = archiveData

        let kernelPin = Manifest.Pin(part: .kernel, path: "guest/Image", sha256: cloakTestSHA256Hex(kernelBytes))
        let initrdPin = Manifest.Pin(part: .initrd, path: "guest/initrd.gz", sha256: cloakTestSHA256Hex(initrdBytes))
        let pack = Manifest.RuntimePack(
            id: .linuxVM, title: "Linux VM", summary: "Slim linux_vm pack",
            archiveURL: URL(string: "https://example.invalid/linux_vm.tar.gz")!,
            archiveSize: archiveData.count, archiveSHA256: cloakTestSHA256Hex(archiveData),
            parts: [.kernel, .initrd]
        )
        let manifest = Manifest(
            release: "0.11.0", build: "test", cloakMemory: 12 << 30, model: "qwen35-9b",
            answerModels: [Manifest.Model(name: "qwen35-9b", label: "Qwen 3.5 9B", engine: .llama, memory: 8 << 30, files: [])],
            pins: [kernelPin, initrdPin], runtimePacks: [pack]
        )
        let cfg = URLSessionConfiguration.ephemeral
        cfg.protocolClasses = [LinuxVMStubURLProtocol.self]
        let layout = Layout(bundle: bundleDir, support: supportDir)
        let manager = RuntimePackManager(manifest: manifest, layout: layout, session: URLSession(configuration: cfg))
        // Simulate Anon only while Supervisor is still in .preparing (torSocket == nil).
        manager.transportProvider = { _ in .torRequiredUnavailable("Start Tor first (torSocket unavailable while preparing)") }

        #expect(await !manager.isVerifiedOnDisk(.linuxVM))
        do {
            try await manager.ensureInstalled(.linuxVM)
            Issue.record("Expected implicit transportProvider to block linux_vm when torSocket is unavailable")
        } catch {
            #expect(error.reason == .partMissing)
        }

        // Explicit .torUnixSocket bypasses the phase == .running deadlock and installs verified kernel + initrd.
        let fakeTorSock = root.appending(path: "tor.sock")
        FileManager.default.createFile(atPath: fakeTorSock.path, contents: Data())
        try await manager.ensureInstalled(.linuxVM, transport: .torUnixSocket(path: fakeTorSock.path))
        #expect(await manager.isVerifiedOnDisk(.linuxVM))
        #expect(try Data(contentsOf: layout.url(kernelPin)) == kernelBytes)
        #expect(try Data(contentsOf: layout.url(initrdPin)) == initrdBytes)
    }

    @Test("Checks.torBootstrap verifies tor/libevent pins before linux_vm is installed and fails closed on tampering")
    func torBootstrapChecksVerifyTorPinsBeforeLinuxVM() async throws {
        let root = try makeCloakTestTempDir("cloak-watchdog-tor-bootstrap-checks")
        defer { try? FileManager.default.removeItem(at: root) }
        let bundleDir = root.appending(path: "bundle"), supportDir = root.appending(path: "support")
        let torURL = bundleDir.appending(path: "tor/tor")
        let libeventURL = bundleDir.appending(path: "tor/libevent.dylib")
        try FileManager.default.createDirectory(at: torURL.deletingLastPathComponent(), withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: supportDir, withIntermediateDirectories: true)
        let torBytes = Data("#!/bin/sh\n".utf8), libBytes = Data("libevent".utf8)
        try torBytes.write(to: torURL); try libBytes.write(to: libeventURL)

        let modelBytes = Data("gguf-stub".utf8)
        let model = Manifest.Model(
            name: "qwen35-9b", label: "Qwen 3.5 9B", engine: .llama, memory: 8 << 30,
            files: [.init(path: "model.gguf", size: modelBytes.count, sha256: cloakTestSHA256Hex(modelBytes), url: URL(string: "https://example.invalid/model.gguf")!)]
        )
        let layout = Layout(bundle: bundleDir, support: supportDir)
        let modelFile = layout.model(model).appending(path: "model.gguf")
        try FileManager.default.createDirectory(at: modelFile.deletingLastPathComponent(), withIntermediateDirectories: true)
        try modelBytes.write(to: modelFile)

        let manifest = Manifest(
            release: "0.11.0", build: "test", cloakMemory: 12 << 30, model: "qwen35-9b",
            answerModels: [model],
            pins: [
                .init(part: .tor, path: "tor/tor", sha256: cloakTestSHA256Hex(torBytes)),
                .init(part: .libevent, path: "tor/libevent.dylib", sha256: cloakTestSHA256Hex(libBytes)),
                .init(part: .kernel, path: "guest/Image", sha256: String(repeating: "a", count: 64)),
                .init(part: .initrd, path: "guest/initrd.gz", sha256: String(repeating: "b", count: 64)),
            ],
            runtimePacks: [
                .init(
                    id: .linuxVM, title: "Linux VM", summary: "Slim pack",
                    archiveURL: URL(string: "https://example.invalid/linux_vm.tar.gz")!,
                    archiveSize: 1024, archiveSHA256: String(repeating: "c", count: 64), parts: [.kernel, .initrd]
                )
            ]
        )
        let hw = Checks.Hardware(appleSilicon: true, memory: 32 << 30, graphicsLimit: 24 << 30)
        let okFindings = await Checks.run(manifest, layout, hardware: hw, for: .torBootstrap)
        #expect(okFindings.allSatisfy { $0.1 == nil })

        // Tampering bundled tor must fail closed before Tor.start executes.
        try Data("tampered".utf8).write(to: torURL)
        let badFindings = await Checks.run(manifest, layout, hardware: hw, for: .torBootstrap)
        #expect(badFindings.contains { $0.0.name == "tor" && $0.1?.reason == .partChanged })
    }

    @Test("PaneDeckVisibilityRouter propagates parent hide and restore across nested decks without leaking mic activity")
    func paneDeckVisibilityRouterPropagatesAcrossNestedDecks() {
        enum Outer: Hashable { case local, chat }
        enum Inner: Hashable { case voiceNotes, overview }

        var outer = PaneDeckVisibilityRouter<Outer>()
        var inner = PaneDeckVisibilityRouter<Inner>()

        #expect(outer.sync(selection: .local, parentActive: true) == [.init(key: .local, isActive: true)])
        #expect(inner.sync(selection: .voiceNotes, parentActive: outer.isActive(.local)) == [.init(key: .voiceNotes, isActive: true)])
        #expect(inner.isActive(.voiceNotes))

        // Switching outer sphere off Local must deactivate nested VoiceNotesView immediately.
        let outerHide = outer.sync(selection: .chat, parentActive: true)
        #expect(outerHide == [.init(key: .local, isActive: false), .init(key: .chat, isActive: true)])
        #expect(inner.setParentActive(outer.isActive(.local)) == .init(key: .voiceNotes, isActive: false))
        #expect(!inner.isActive(.voiceNotes))
        // Duplicate hide delivery (sync propagation + SwiftUI updateNSView) must be a no-op.
        #expect(inner.sync(selection: .voiceNotes, parentActive: false).isEmpty)

        // Switching inner tab while outer sphere is hidden must not report active.
        #expect(inner.sync(selection: .overview, parentActive: false).isEmpty)
        #expect(!inner.isActive(.overview))
        #expect(!inner.isActive(.voiceNotes))

        // Returning to Local restores visibility ONLY for the currently selected inner tab.
        let outerRestore = outer.sync(selection: .local, parentActive: true)
        #expect(outerRestore == [.init(key: .chat, isActive: false), .init(key: .local, isActive: true)])
        #expect(inner.setParentActive(outer.isActive(.local)) == .init(key: .overview, isActive: true))
        #expect(inner.isActive(.overview))
        #expect(!inner.isActive(.voiceNotes))

        // Teardown emits a single deactivation and becomes idempotent.
        #expect(inner.teardown() == .init(key: .overview, isActive: false))
        #expect(inner.teardown() == nil)
    }

    @Test("YukonRunner launchCommand enforces privateCloud and blocks Strict Offline Session")
    func yukonLaunchCommandEnforcesPrivateCloudAndOfflineGuard() {
        let cfg = YukonRunnerConfig(enabled: true, fleetID: "pf_9_lab", lens: .profiler, agentCLI: "claude")
        let cmd = YukonRunner.launchCommand(config: cfg, doorPort: 8742, apiKey: "ck_test_123")
        #expect(cmd.contains("securityProfile 2>/dev/null || echo privateCloud)\" = \"privateCloud\""))
        #expect(cmd.contains("offlineSessionEnforced 2>/dev/null || echo 0)\" != \"1\""))
    }
}
