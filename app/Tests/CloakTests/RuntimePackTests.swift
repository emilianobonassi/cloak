@testable import CloakControl
@testable import CloakSupervisor
import CryptoKit
import Foundation
import Testing
@Suite("On-Demand Runtime Packs (#1)", .serialized)
struct RuntimePackTests {
    private final class StubURLProtocol: URLProtocol, @unchecked Sendable {
        nonisolated(unsafe) static var handler: (@Sendable (URLRequest) throws -> (HTTPURLResponse, Data))?
        override class func canInit(with request: URLRequest) -> Bool { true }
        override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
        override func startLoading() {
            guard let handler = Self.handler else { client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse)); return }
            do {
                let (response, data) = try handler(request)
                client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
                client?.urlProtocol(self, didLoad: data); client?.urlProtocolDidFinishLoading(self)
            } catch { client?.urlProtocol(self, didFailWithError: error) }
        }
        override func stopLoading() {}
    }
    private static func sha256Hex(_ data: Data) -> String { cloakTestSHA256Hex(data) }
    private static func makeTempDir() throws -> URL { try makeCloakTestTempDir("cloak-runtime-pack-test") }
    private static func makeTarGz(files: [(relPath: String, data: Data)], root: URL, tarArgs: [String]? = nil) throws -> Data {
        try cloakTestMakeTarGz(files: files, root: root, tarArgs: tarArgs)
    }
    private static func stubSession(returning data: Data) -> URLSession {
        StubURLProtocol.handler = { req in
            (HTTPURLResponse(url: req.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: ["Content-Length": "\(data.count)"])!, data)
        }
        let cfg = URLSessionConfiguration.ephemeral; cfg.protocolClasses = [StubURLProtocol.self]
        return URLSession(configuration: cfg)
    }
    private static func sampleManifest(pins: [Manifest.Pin], packs: [Manifest.RuntimePack]) -> Manifest {
        Manifest(release: "0.9.2", build: "test", cloakMemory: 12 << 30, model: "qwen35-9b",
                 answerModels: [Manifest.Model(name: "qwen35-9b", label: "Qwen 3.5 9B", engine: .llama, memory: 8 << 30, files: [])],
                 pins: pins, runtimePacks: packs)
    }
    @Test("Manifest decodes legacy JSON without runtime_packs and slim JSON with runtime_packs")
    func manifestDecodesWithAndWithoutRuntimePacks() throws {
        let legacyJSON = #"{"release":"0.5.5","build":"abc1234","cloak_memory":12884901888,"model":"qwen35-9b","answer_models":[{"name":"qwen35-9b","label":"Qwen 3.5 9B","engine":"llama","memory":8589934592,"files":[]}],"pins":[]}"#
        #expect(try JSONDecoder.snakeCase.decode(Manifest.self, from: Data(legacyJSON.utf8)).runtimePacks.isEmpty)
        let slimJSON = #"{"release":"0.9.2","build":"abc1234","cloak_memory":12884901888,"model":"qwen35-9b","answer_models":[{"name":"qwen35-9b","label":"Qwen 3.5 9B","engine":"llama","memory":8589934592,"files":[]}],"pins":[{"part":"vmlx_worker","path":"worker/cloak-worker-vmlx","sha256":"aaa"},{"part":"vmlx_metallib","path":"worker/mlx-swift_Cmlx.bundle/Contents/Resources/default.metallib","sha256":"bbb"},{"part":"ppv2_node","path":"anon_funds_ppv2/node","sha256":"ccc"},{"part":"ppv2_worker","path":"anon_funds_ppv2/worker/src/worker.mjs","sha256":"ddd"}],"runtime_packs":[{"id":"vmlx","title":"Apple Silicon MLX Engine (vMLX)","summary":"Fast local MLX engine.","archive_url":"https://example.invalid/Cloak-Runtime-vmlx-12345678.tar.gz","archive_size":1024,"archive_sha256":"deadbeef","parts":["vmlx_worker","vmlx_metallib"]},{"id":"anon_funds_ppv2","title":"Privacy Pools v2 Runtime","summary":"Sandboxed Node worker.","archive_url":"https://example.invalid/Cloak-Runtime-anon-funds-ppv2-87654321.tar.gz","archive_size":2048,"archive_sha256":"cafebabe","parts":["ppv2_node","ppv2_worker"]}]}"#
        let slim = try JSONDecoder.snakeCase.decode(Manifest.self, from: Data(slimJSON.utf8))
        #expect(slim.runtimePacks.count == 2)
        #expect(slim.pack(.vmlx)?.archiveSize == 1024)
        #expect(slim.pack(.privacyPoolsV2)?.archiveSize == 2048)
        #expect(slim.pack(for: .vmlxWorker)?.id == .vmlx)
        #expect(slim.pack(for: .privacyPoolsNode)?.id == .privacyPoolsV2)
        #expect(slim.pack(for: .worker) == nil)
    }
    @Test("RuntimePackManager downloads, SHA-256 verifies, installs, and removes vmlx pack cleanly")
    @MainActor func downloadVerifyInstallAndRemovePack() async throws {
        let root = try Self.makeTempDir(); defer { try? FileManager.default.removeItem(at: root) }
        let bundleDir = root.appending(path: "bundle"), supportDir = root.appending(path: "support")
        try FileManager.default.createDirectory(at: bundleDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: supportDir, withIntermediateDirectories: true)
        let workerBytes = Data("#!/bin/sh\necho vmlx-worker\n".utf8), metalBytes = Data([0x4d, 0x54, 0x4c, 0x42, 0x01, 0x02, 0x03, 0x04])
        let archiveData = try Self.makeTarGz(files: [("worker/cloak-worker-vmlx", workerBytes), ("worker/mlx-swift_Cmlx.bundle/Contents/Resources/default.metallib", metalBytes)], root: root)
        let workerPin = Manifest.Pin(part: .vmlxWorker, path: "worker/cloak-worker-vmlx", sha256: Self.sha256Hex(workerBytes))
        let metalPin = Manifest.Pin(part: .vmlxMetallib, path: "worker/mlx-swift_Cmlx.bundle/Contents/Resources/default.metallib", sha256: Self.sha256Hex(metalBytes))
        let pack = Manifest.RuntimePack(id: .vmlx, title: "vMLX", summary: "Test vMLX pack", archiveURL: URL(string: "https://example.invalid/Cloak-Runtime-vmlx-test.tar.gz")!, archiveSize: archiveData.count, archiveSHA256: Self.sha256Hex(archiveData), parts: [.vmlxWorker, .vmlxMetallib])
        let layout = Layout(bundle: bundleDir, support: supportDir)
        let manager = RuntimePackManager(manifest: Self.sampleManifest(pins: [workerPin, metalPin], packs: [pack]), layout: layout, session: Self.stubSession(returning: archiveData))
        #expect(manager.state(for: .vmlx) == .notInstalled)
        try await manager.ensureInstalled(.vmlx)
        #expect(manager.state(for: .vmlx) == .installed(bytesOnDisk: Int64(workerBytes.count + metalBytes.count)))
        #expect(layout.url(workerPin) == layout.installedRuntimeURL(workerPin))
        #expect(try Data(contentsOf: layout.url(workerPin)) == workerBytes)
        #expect(try Data(contentsOf: layout.url(metalPin)) == metalBytes)
        #expect((try FileManager.default.attributesOfItem(atPath: layout.url(workerPin).path)[.posixPermissions] as? NSNumber)?.intValue == 0o755)
        manager.remove(.vmlx)
        #expect(manager.state(for: .vmlx) == .notInstalled)
        #expect(!FileManager.default.fileExists(atPath: layout.installedRuntimeURL(workerPin).path))
    }
    @Test("RuntimePackManager detects stale pins after app update and repairs via ensureInstalled")
    @MainActor func stalePinDetectedAndRepaired() async throws {
        let root = try Self.makeTempDir(); defer { try? FileManager.default.removeItem(at: root) }
        let bundleDir = root.appending(path: "bundle"), supportDir = root.appending(path: "support")
        try FileManager.default.createDirectory(at: bundleDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: supportDir, withIntermediateDirectories: true)
        let freshBytes = Data("#!/bin/sh\necho vmlx-new\n".utf8), staleBytes = Data("#!/bin/sh\necho vmlx-old\n".utf8)
        let archiveData = try Self.makeTarGz(files: [("worker/cloak-worker-vmlx", freshBytes)], root: root)
        let workerPin = Manifest.Pin(part: .vmlxWorker, path: "worker/cloak-worker-vmlx", sha256: Self.sha256Hex(freshBytes))
        let pack = Manifest.RuntimePack(id: .vmlx, title: "vMLX", summary: "Test", archiveURL: URL(string: "https://example.invalid/vmlx-new.tar.gz")!, archiveSize: archiveData.count, archiveSHA256: Self.sha256Hex(archiveData), parts: [.vmlxWorker])
        let layout = Layout(bundle: bundleDir, support: supportDir)
        let installedURL = layout.installedRuntimeURL(workerPin)
        try FileManager.default.createDirectory(at: installedURL.deletingLastPathComponent(), withIntermediateDirectories: true)
        try staleBytes.write(to: installedURL)
        let manager = RuntimePackManager(manifest: Self.sampleManifest(pins: [workerPin], packs: [pack]), layout: layout, session: Self.stubSession(returning: archiveData))
        await manager.refreshVerified()
        #expect(manager.state(for: .vmlx) == .stalePin(bytesOnDisk: Int64(staleBytes.count)))
        #expect(!manager.state(for: .vmlx).isReady)
        try await manager.ensureInstalled(.vmlx)
        #expect(manager.state(for: .vmlx) == .installed(bytesOnDisk: Int64(freshBytes.count)))
        #expect(try Data(contentsOf: installedURL) == freshBytes)
    }
    @Test("RuntimePackManager installs, upgrades, and removes anon_funds_ppv2 directory pack under runtime-packs")
    @MainActor func privacyPoolsV2DirectoryPackLifecycle() async throws {
        let root = try Self.makeTempDir(); defer { try? FileManager.default.removeItem(at: root) }
        let bundleDir = root.appending(path: "bundle"), supportDir = root.appending(path: "support")
        try FileManager.default.createDirectory(at: bundleDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: supportDir, withIntermediateDirectories: true)
        let nodeBytes = Data("#!/bin/sh\necho node-arm64\n".utf8)
        let workerBytes = Data("export const ok = true;\n".utf8)
        let adapterBytes = Data("export const adapter = 1;\n".utf8)
        let depBytes = Data("export default 42;\n".utf8)
        let files: [(String, Data)] = [
            ("anon_funds_ppv2/node", nodeBytes),
            ("anon_funds_ppv2/worker/src/worker.mjs", workerBytes),
            ("anon_funds_ppv2/worker/src/adapter.mjs", adapterBytes),
            ("anon_funds_ppv2/worker/node_modules/pkg/index.mjs", depBytes),
        ]
        let archiveData = try Self.makeTarGz(files: files, root: root, tarArgs: ["anon_funds_ppv2"])
        let nodePin = Manifest.Pin(part: .privacyPoolsNode, path: "anon_funds_ppv2/node", sha256: Self.sha256Hex(nodeBytes))
        let workerPin = Manifest.Pin(part: .privacyPoolsWorker, path: "anon_funds_ppv2/worker/src/worker.mjs", sha256: Self.sha256Hex(workerBytes))
        let pack = Manifest.RuntimePack(id: .privacyPoolsV2, title: "Privacy Pools v2 Runtime", summary: "Sandboxed worker", archiveURL: URL(string: "https://example.invalid/Cloak-Runtime-anon-funds-ppv2-test.tar.gz")!, archiveSize: archiveData.count, archiveSHA256: Self.sha256Hex(archiveData), parts: [.privacyPoolsNode, .privacyPoolsWorker])
        let layout = Layout(bundle: bundleDir, support: supportDir)
        let manager = RuntimePackManager(manifest: Self.sampleManifest(pins: [nodePin, workerPin], packs: [pack]), layout: layout, session: Self.stubSession(returning: archiveData))
        #expect(manager.state(for: .privacyPoolsV2) == .notInstalled)
        try await manager.ensureInstalled(.privacyPoolsV2)
        let expectedRoot = supportDir.appending(path: "runtime-packs/anon_funds_ppv2")
        #expect(layout.installedRuntimeURL(nodePin) == expectedRoot.appending(path: "node"))
        #expect(layout.installedRuntimeURL(workerPin) == expectedRoot.appending(path: "worker/src/worker.mjs"))
        #expect(try Data(contentsOf: expectedRoot.appending(path: "worker/src/adapter.mjs")) == adapterBytes)
        #expect(try Data(contentsOf: expectedRoot.appending(path: "worker/node_modules/pkg/index.mjs")) == depBytes)
        #expect((try FileManager.default.attributesOfItem(atPath: expectedRoot.appending(path: "node").path)[.posixPermissions] as? NSNumber)?.intValue == 0o755)
        await manager.refreshVerified()
        #expect(manager.state(for: .privacyPoolsV2).isReady)
        // Mutate node binary to verify stale-pin detection on directory packs
        try Data("drifted".utf8).write(to: expectedRoot.appending(path: "node"))
        await manager.refreshVerified()
        if case .stalePin = manager.state(for: .privacyPoolsV2) {} else { Issue.record("Expected stalePin after modifying installed node binary") }
        try await manager.ensureInstalled(.privacyPoolsV2)
        #expect(try Data(contentsOf: expectedRoot.appending(path: "node")) == nodeBytes)
        manager.remove(.privacyPoolsV2)
        #expect(manager.state(for: .privacyPoolsV2) == .notInstalled)
        #expect(!FileManager.default.fileExists(atPath: expectedRoot.path))
    }
    @Test("RuntimePackManager fails closed on tampered archive SHA-256")
    @MainActor func tamperedArchiveFailsClosed() async throws {
        let root = try Self.makeTempDir(); defer { try? FileManager.default.removeItem(at: root) }
        let bundleDir = root.appending(path: "bundle"), supportDir = root.appending(path: "support")
        try FileManager.default.createDirectory(at: bundleDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: supportDir, withIntermediateDirectories: true)
        let workerBytes = Data("legit".utf8)
        let archiveData = try Self.makeTarGz(files: [("worker/cloak-worker-vmlx", workerBytes)], root: root)
        var tampered = archiveData; tampered[tampered.count - 1] ^= 0xff
        let workerPin = Manifest.Pin(part: .vmlxWorker, path: "worker/cloak-worker-vmlx", sha256: Self.sha256Hex(workerBytes))
        let pack = Manifest.RuntimePack(id: .vmlx, title: "vMLX", summary: "Test", archiveURL: URL(string: "https://example.invalid/tampered.tar.gz")!, archiveSize: archiveData.count, archiveSHA256: Self.sha256Hex(archiveData), parts: [.vmlxWorker])
        let layout = Layout(bundle: bundleDir, support: supportDir)
        let manager = RuntimePackManager(manifest: Self.sampleManifest(pins: [workerPin], packs: [pack]), layout: layout, session: Self.stubSession(returning: tampered))
        do { try await manager.ensureInstalled(.vmlx); Issue.record("Expected tampered archive to throw Failure(.partChanged)") }
        catch { #expect(error.reason == .partChanged) }
        #expect(!FileManager.default.fileExists(atPath: layout.installedRuntimeURL(workerPin).path))
    }
    @Test("RuntimePackManager detects bundled parts with zero download")
    @MainActor func bundledPartsNeedNoDownload() async throws {
        let root = try Self.makeTempDir(); defer { try? FileManager.default.removeItem(at: root) }
        let bundleDir = root.appending(path: "bundle"), supportDir = root.appending(path: "support")
        let kernelURL = bundleDir.appending(path: "guest/Image")
        try FileManager.default.createDirectory(at: kernelURL.deletingLastPathComponent(), withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: supportDir, withIntermediateDirectories: true)
        let kernelBytes = Data("kernel-image".utf8); try kernelBytes.write(to: kernelURL)
        let pin = Manifest.Pin(part: .kernel, path: "guest/Image", sha256: Self.sha256Hex(kernelBytes))
        let pack = Manifest.RuntimePack(id: .linuxVM, title: "Linux VM", summary: "Test", archiveURL: URL(string: "https://example.invalid/unreachable.tar.gz")!, archiveSize: 999, archiveSHA256: "0000", parts: [.kernel])
        let layout = Layout(bundle: bundleDir, support: supportDir)
        let manager = RuntimePackManager(manifest: Self.sampleManifest(pins: [pin], packs: [pack]), layout: layout)
        #expect(manager.state(for: .linuxVM) == .bundled)
        #expect(layout.url(pin) == kernelURL)
        try await manager.ensureInstalled(.linuxVM)
    }
    @Test("RuntimePackManager version-token guard ignores stale failure after newer install starts")
    @MainActor func versionTokenGuardIgnoresStaleFailureAfterNewerInstallStarts() async throws {
        let root = try Self.makeTempDir(); defer { try? FileManager.default.removeItem(at: root) }
        let bundleDir = root.appending(path: "bundle"), supportDir = root.appending(path: "support")
        try FileManager.default.createDirectory(at: bundleDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: supportDir, withIntermediateDirectories: true)
        let workerBytes = Data("#!/bin/sh\necho vmlx-v2\n".utf8)
        let archiveData = try Self.makeTarGz(files: [("worker/cloak-worker-vmlx", workerBytes)], root: root)
        let workerPin = Manifest.Pin(part: .vmlxWorker, path: "worker/cloak-worker-vmlx", sha256: Self.sha256Hex(workerBytes))
        let pack = Manifest.RuntimePack(id: .vmlx, title: "vMLX", summary: "Test", archiveURL: URL(string: "https://example.invalid/vmlx-race.tar.gz")!, archiveSize: archiveData.count, archiveSHA256: Self.sha256Hex(archiveData), parts: [.vmlxWorker])
        final class RaceBox: @unchecked Sendable {
            let lock = NSLock(); var calls = 0
            let releaseFirst = DispatchSemaphore(value: 0)
        }
        let box = RaceBox()
        let (enteredStream, enteredCont) = AsyncStream<Void>.makeStream()
        StubURLProtocol.handler = { req in
            let n: Int = { box.lock.lock(); defer { box.lock.unlock() }; box.calls += 1; return box.calls }()
            if n == 1 {
                enteredCont.yield(); enteredCont.finish()
                _ = box.releaseFirst.wait(timeout: .now() + 5)
                throw URLError(.timedOut)
            }
            return (HTTPURLResponse(url: req.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: ["Content-Length": "\(archiveData.count)"])!, archiveData)
        }
        let cfg = URLSessionConfiguration.ephemeral; cfg.protocolClasses = [StubURLProtocol.self]
        let layout = Layout(bundle: bundleDir, support: supportDir)
        let manager = RuntimePackManager(manifest: Self.sampleManifest(pins: [workerPin], packs: [pack]), layout: layout, session: URLSession(configuration: cfg))
        let first = Task { try? await manager.ensureInstalled(.vmlx) }
        var enteredIt = enteredStream.makeAsyncIterator()
        #expect(await enteredIt.next() != nil)
        manager.cancel(.vmlx)
        let second = Task { try await manager.ensureInstalled(.vmlx) }
        box.releaseFirst.signal()
        _ = await first.value
        try await second.value
        #expect(manager.state(for: .vmlx) == .installed(bytesOnDisk: Int64(workerBytes.count)))
        #expect(try Data(contentsOf: layout.url(workerPin)) == workerBytes)
    }

    @Test("RuntimePackID grouping and copy delineate Local AI, Private Cloud & Sealed Sandbox, and Private Money")
    func runtimePackGroupsAndPublicCopy() {
        #expect(Manifest.RuntimePackID.vmlx.packGroup == .localAI)
        #expect(Manifest.RuntimePackID.mlxServe.packGroup == .localAI)
        #expect(Manifest.RuntimePackID.linuxVM.packGroup == .privateCloudSandbox)
        #expect(Manifest.RuntimePackID.orbioIncognito.packGroup == .privateCloudSandbox)
        #expect(Manifest.RuntimePackID.privacyPoolsV2.packGroup == .privateMoney)
        #expect(Manifest.RuntimePackID.zcash.packGroup == .privateMoney)
        #expect(Manifest.RuntimePackID.aztec.packGroup == .privateMoney)
        for group in Manifest.RuntimePackID.PackGroup.allCases {
            #expect(!group.title.localizedCaseInsensitiveContains("fail-closed"))
            #expect(!group.subtitle.localizedCaseInsensitiveContains("fail-closed"))
            #expect(!group.subtitle.localizedCaseInsensitiveContains("fail closed"))
        }
        #expect(Manifest.RuntimePackID.PackGroup.privateMoney.subtitle.contains("Downloads over Tor"))
    }

    @Test("Passive Tor-unavailable pack becomes waitingForTor instead of failed, and explicit allowTorAutoStart downloads cleanly")
    @MainActor func waitingForTorVsExplicitAutoStartAndRemoval() async throws {
        let root = try Self.makeTempDir(); defer { try? FileManager.default.removeItem(at: root) }
        let bundleDir = root.appending(path: "bundle"), supportDir = root.appending(path: "support")
        try FileManager.default.createDirectory(at: bundleDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: supportDir, withIntermediateDirectories: true)
        let workerBytes = Data("export const ok = true;\n".utf8)
        let archiveData = try Self.makeTarGz(files: [("anon_funds_ppv2/worker/src/worker.mjs", workerBytes)], root: root, tarArgs: ["anon_funds_ppv2"])
        let pin = Manifest.Pin(part: .privacyPoolsWorker, path: "anon_funds_ppv2/worker/src/worker.mjs", sha256: Self.sha256Hex(workerBytes))
        let pack = Manifest.RuntimePack(
            id: .privacyPoolsV2, title: "Privacy Pools v2 Runtime", summary: "Opt-in worker",
            archiveURL: URL(string: "https://example.invalid/ppv2.tar.gz")!,
            archiveSize: archiveData.count, archiveSHA256: Self.sha256Hex(archiveData), parts: [.privacyPoolsWorker]
        )
        let layout = Layout(bundle: bundleDir, support: supportDir)
        let existing = layout.installedRuntimeURL(pin)
        try FileManager.default.createDirectory(at: existing.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data("old-version".utf8).write(to: existing)

        let manager = RuntimePackManager(manifest: Self.sampleManifest(pins: [pin], packs: [pack]), layout: layout, session: Self.stubSession(returning: archiveData))
        var seenAutoStartFlags: [Bool] = []
        var finishedIDs: [Manifest.RuntimePackID] = []
        manager.fundsTransportResolver = { _, allowTorAutoStart in
            seenAutoStartFlags.append(allowTorAutoStart)
            if !allowTorAutoStart {
                return .torRequiredUnavailable("Downloads over Tor so GitHub and your ISP don’t log Private Money opt-in.")
            }
            return .direct
        }
        manager.onPackInstallFinished = { id in finishedIDs.append(id) }

        await manager.refreshVerified()
        #expect(manager.state(for: .privacyPoolsV2).isStale)
        #expect(manager.hasInstalledFilesOnDisk(.privacyPoolsV2))

        // Passive update without Tor must mark .waitingForTor (NOT .failed), while still throwing for ensureInstalled callers.
        do {
            try await manager.ensureInstalled(.privacyPoolsV2, allowTorAutoStart: false)
            Issue.record("Expected passive ensureInstalled without Tor to throw")
        } catch {
            #expect(error.reason == .partMissing)
        }
        #expect(manager.state(for: .privacyPoolsV2).isWaitingForTor)
        #expect(!manager.state(for: .privacyPoolsV2).isFailed)
        #expect(manager.hasInstalledFilesOnDisk(.privacyPoolsV2))
        #expect(seenAutoStartFlags == [false])

        // Explicit Start Tor & Update (allowTorAutoStart: true) succeeds and invokes cleanup callback.
        try await manager.ensureInstalled(.privacyPoolsV2, allowTorAutoStart: true)
        #expect(manager.state(for: .privacyPoolsV2).isReady)
        #expect(seenAutoStartFlags == [false, true])
        #expect(finishedIDs == [.privacyPoolsV2, .privacyPoolsV2])

        // Remove clears files from disk cleanly.
        manager.remove(.privacyPoolsV2)
        #expect(manager.state(for: .privacyPoolsV2) == .notInstalled)
        #expect(!manager.hasInstalledFilesOnDisk(.privacyPoolsV2))
    }

    @Test("RuntimePackPresentation classifies Tor-gated optional packs calmly and auto-expands only actionable groups")
    func runtimePackPresentationSmartExpansionAndClassification() {
        let mkPack: (Manifest.RuntimePackID) -> Manifest.RuntimePack = { id in
            Manifest.RuntimePack(id: id, title: id.rawValue, summary: "", archiveURL: URL(string: "https://example.invalid/\(id.rawValue).tar.gz")!, archiveSize: 100, archiveSHA256: "0", parts: [])
        }
        let packs = [mkPack(.vmlx), mkPack(.linuxVM), mkPack(.privacyPoolsV2), mkPack(.zcash)]
        let states: [Manifest.RuntimePackID: RuntimePackManager.PackState] = [
            .vmlx: .notInstalled,
            .linuxVM: .installed(bytesOnDisk: 100),
            .privacyPoolsV2: .waitingForTor("Downloads over Tor"),
            .zcash: .stalePin(bytesOnDisk: 50),
        ]
        let overview = RuntimePackPresentation.buildOverview(
            packs: packs,
            stateFor: { states[$0] ?? .notInstalled },
            isEligible: { _ in true },
            torConnected: false,
            torOnlyProfile: false
        )
        #expect(overview.failedPacks.isEmpty)
        #expect(overview.readyToUpdatePacks.isEmpty)
        #expect(overview.torOptInStalePacks.map(\.id) == [.zcash])
        #expect(overview.waitingForTorPacks.map(\.id) == [.privacyPoolsV2])

        let byGroup = Dictionary(uniqueKeysWithValues: overview.groups.map { ($0.group, $0) })
        #expect(byGroup[.localAI]?.shouldAutoExpand == false)
        #expect(byGroup[.privateCloudSandbox]?.shouldAutoExpand == false)
        #expect(byGroup[.privateMoney]?.shouldAutoExpand == true)

        // When Tor IS connected, stale Private Money pack becomes readyToUpdatePacks cleanly.
        let torOverview = RuntimePackPresentation.buildOverview(
            packs: packs,
            stateFor: { states[$0] ?? .notInstalled },
            isEligible: { _ in true },
            torConnected: true,
            torOnlyProfile: false
        )
        #expect(torOverview.readyToUpdatePacks.map(\.id) == [.zcash])
        #expect(torOverview.torOptInStalePacks.isEmpty)
        #expect(torOverview.failedPacks.isEmpty)
    }

    @Test("Cancelling an active Tor-bootstrapping pack invokes onPackInstallFinished cleanup and restores prior state")
    @MainActor func cancelInvokesTemporaryTorCleanup() async throws {
        let root = try Self.makeTempDir(); defer { try? FileManager.default.removeItem(at: root) }
        let bundleDir = root.appending(path: "bundle"), supportDir = root.appending(path: "support")
        try FileManager.default.createDirectory(at: bundleDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: supportDir, withIntermediateDirectories: true)
        let pin = Manifest.Pin(part: .privacyPoolsWorker, path: "anon_funds_ppv2/worker/src/worker.mjs", sha256: String(repeating: "a", count: 64))
        let pack = Manifest.RuntimePack(
            id: .privacyPoolsV2, title: "Privacy Pools v2 Runtime", summary: "Opt-in worker",
            archiveURL: URL(string: "https://example.invalid/ppv2-cancel.tar.gz")!,
            archiveSize: 512, archiveSHA256: String(repeating: "b", count: 64), parts: [.privacyPoolsWorker]
        )
        let layout = Layout(bundle: bundleDir, support: supportDir)
        let manager = RuntimePackManager(manifest: Self.sampleManifest(pins: [pin], packs: [pack]), layout: layout)
        let (enteredStream, enteredCont) = AsyncStream<Void>.makeStream()
        var cleanupCalls = 0
        manager.needsTorBeforeDownload = { $0 == .privacyPoolsV2 }
        manager.fundsTransportResolver = { _, _ in
            enteredCont.yield(); enteredCont.finish()
            try await Task.sleep(for: .seconds(30))
            return .direct
        }
        manager.onPackInstallFinished = { id in
            if id == .privacyPoolsV2 { cleanupCalls += 1 }
        }

        let installTask = Task { try? await manager.ensureInstalled(.privacyPoolsV2, allowTorAutoStart: true) }
        var it = enteredStream.makeAsyncIterator()
        #expect(await it.next() != nil)
        #expect(manager.state(for: .privacyPoolsV2) == .startingTor)

        manager.cancel(.privacyPoolsV2)
        #expect(manager.state(for: .privacyPoolsV2) == .notInstalled)
        #expect(cleanupCalls >= 1)
        _ = await installTask.value
        #expect(cleanupCalls >= 1)
    }
}
