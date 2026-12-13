@testable import CloakChat
import CloakControl
@testable import CloakHost
@testable import CloakSupervisor
import CryptoKit
import Foundation
import Testing

@Suite("macOS Audit Regression Guards", .serialized)
struct MacOSAuditRegressionTests {
    private final class AuditStubURLProtocol: URLProtocol, @unchecked Sendable {
        nonisolated(unsafe) static var handler: (@Sendable (URLRequest) throws -> (HTTPURLResponse, [Data], URL?))?
        override class func canInit(with request: URLRequest) -> Bool { true }
        override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
        override func startLoading() {
            guard let handler = Self.handler else { client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse)); return }
            do {
                let (resp, chunks, redirectURL) = try handler(request)
                if let redirectURL {
                    var redirected = request; redirected.url = redirectURL
                    client?.urlProtocol(self, wasRedirectedTo: redirected, redirectResponse: resp)
                    return
                }
                client?.urlProtocol(self, didReceive: resp, cacheStoragePolicy: .notAllowed)
                for chunk in chunks { client?.urlProtocol(self, didLoad: chunk) }
                client?.urlProtocolDidFinishLoading(self)
            } catch { client?.urlProtocol(self, didFailWithError: error) }
        }
        override func stopLoading() {}
    }

    private static func makeTempDir(_ name: String) throws -> URL { try makeCloakTestTempDir("cloak-macos-audit-\(name)") }
    private static func sha256Hex(_ data: Data) -> String { cloakTestSHA256Hex(data) }
    private static func makeTarGz(files: [(String, Data)], root: URL) throws -> Data {
        try cloakTestMakeTarGz(files: files.map { (relPath: $0.0, data: $0.1) }, root: root)
    }

    @Test("Supervisor.reply handles 0-byte and 1-byte malformed worker answers without crashing")
    @MainActor func supervisorReplyHandlesShortMalformedFramesWithoutCrashing() {
        for short in [Data(), Data([0x00])] {
            #expect(throws: AnswerStop.failed(.workerStopped)) { _ = try Supervisor.reply(of: short, cancelled: false, ending: Supervisor.Ending()) }
            #expect(throws: AnswerStop.interrupted) { _ = try Supervisor.reply(of: short, cancelled: false, ending: nil) }
        }
        #expect(throws: AnswerStop.tooLong) {
            _ = try Supervisor.reply(of: Data([UInt8(LocalLlama.tooLongStatus >> 8), UInt8(LocalLlama.tooLongStatus & 0xff)]), cancelled: false, ending: Supervisor.Ending())
        }
    }

    @Test("WorkerChannel passes child environment without mutating parent process globals")
    func workerChannelPassesChildEnvironmentWithoutMutatingParent() async throws {
        let root = try Self.makeTempDir("worker-env"); defer { try? FileManager.default.removeItem(at: root) }
        let out = root.appending(path: "env.txt"), script = root.appending(path: "worker.sh")
        try Data("#!/bin/sh\nprintf '%s' \"$CLOAK_AUDIT_CHILD_ENV\" > \"$1\"\nprintf '\\131\\000\\000\\000\\000'\ncat >/dev/null\n".utf8).write(to: script)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: script.path)
        let ch = try await WorkerChannel.start(executable: script, arguments: [out.path], environment: ["CLOAK_AUDIT_CHILD_ENV": "isolated-ok"])
        await ch.finish()
        #expect(try String(contentsOf: out, encoding: .utf8) == "isolated-ok")
        #expect(ProcessInfo.processInfo.environment["CLOAK_AUDIT_CHILD_ENV"] == nil)
    }

    @Test("RuntimePackManager streams multi-chunk archives, blocks HTTP downgrade redirects, and preserves .failed on refresh")
    @MainActor func runtimePackStreamingHTTPSDowngradeAndRefreshPreservesFailed() async throws {
        let root = try Self.makeTempDir("rpack-stream"); defer { try? FileManager.default.removeItem(at: root) }
        let bundle = root.appending(path: "bundle"), support = root.appending(path: "support")
        try FileManager.default.createDirectory(at: bundle, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: support, withIntermediateDirectories: true)
        let workerBytes = Data((0..<700_000).map { UInt8(($0 * 31 + 7) & 0xff) })
        let archive = try Self.makeTarGz(files: [("worker/cloak-worker-vmlx", workerBytes)], root: root)
        let pin = Manifest.Pin(part: .vmlxWorker, path: "worker/cloak-worker-vmlx", sha256: Self.sha256Hex(workerBytes))
        let pack = Manifest.RuntimePack(id: .vmlx, title: "vMLX", summary: "Test", archiveURL: URL(string: "https://example.invalid/vmlx.tar.gz")!, archiveSize: archive.count, archiveSHA256: Self.sha256Hex(archive), parts: [.vmlxWorker])
        let manifest = Manifest(release: "0.11.0", build: "audit", cloakMemory: 8 << 30, model: "m", answerModels: [], pins: [pin], runtimePacks: [pack])
        let layout = Layout(bundle: bundle, support: support)
        let cfg = URLSessionConfiguration.ephemeral; cfg.protocolClasses = [AuditStubURLProtocol.self]
        let manager = RuntimePackManager(manifest: manifest, layout: layout, session: URLSession(configuration: cfg))

        // 1. Multi-chunk streaming install (>512 KiB)
        let mid = archive.count / 2
        AuditStubURLProtocol.handler = { req in
            (HTTPURLResponse(url: req.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: ["Content-Length": "\(archive.count)"])!, [archive.prefix(mid), archive.dropFirst(mid)], nil)
        }
        try await manager.ensureInstalled(.vmlx)
        #expect(manager.state(for: .vmlx) == .installed(bytesOnDisk: Int64(workerBytes.count)))
        #expect(try Data(contentsOf: layout.url(pin)) == workerBytes)

        // 2. HTTPS -> HTTP downgrade redirect must fail closed and survive refresh()
        manager.remove(.vmlx)
        AuditStubURLProtocol.handler = { req in
            (HTTPURLResponse(url: req.url!, statusCode: 302, httpVersion: "HTTP/1.1", headerFields: ["Location": "http://insecure.invalid/vmlx.tar.gz"])!, [], URL(string: "http://insecure.invalid/vmlx.tar.gz")!)
        }
        do { try await manager.ensureInstalled(.vmlx); Issue.record("Expected insecure HTTP redirect to fail") }
        catch { #expect(error.detail.contains("refused insecure HTTP redirect")) }
        if case .failed = manager.state(for: .vmlx) {} else { Issue.record("Expected .failed state") }
        manager.refresh()
        if case .failed = manager.state(for: .vmlx) {} else { Issue.record("refresh() must preserve .failed state") }
    }

    @Test("ModelDownload staging preflight accounts for full staging size and remove() cleans stagingFolder")
    @MainActor func modelDownloadStagingPreflightAndRemoveCleansStaging() async throws {
        let root = try Self.makeTempDir("dl-staging"); defer { try? FileManager.default.removeItem(at: root) }
        let bundle = root.appending(path: "bundle"), support = root.appending(path: "support")
        try FileManager.default.createDirectory(at: bundle, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: support, withIntermediateDirectories: true)
        let small = Data("small-installed-file".utf8)
        let f1 = Manifest.Model.File(path: "config.json", size: small.count, sha256: Self.sha256Hex(small), url: URL(string: "https://huggingface.co/ex/m/resolve/main/config.json")!)
        let f2 = Manifest.Model.File(path: "weights.gguf", size: 1 << 50, sha256: String(repeating: "d", count: 64), url: URL(string: "https://huggingface.co/ex/m/resolve/main/weights.gguf")!)
        let model = Manifest.Model(name: "staged-model", label: "Staged", engine: .llama, memory: 0, files: [f1, f2])
        let manifest = Manifest(release: "0.11.0", build: "audit", cloakMemory: 8 << 30, model: "other", answerModels: [model], pins: [])
        let layout = Layout(bundle: bundle, support: support)
        let installedDir = layout.model(model)
        try FileManager.default.createDirectory(at: installedDir, withIntermediateDirectories: true)
        try small.write(to: installedDir.appending(path: "config.json"))
        let dl = ModelDownload(model: model, manifest: manifest, layout: layout)
        dl.refresh()
        if case .disk(let needed, _) = dl.blocked {
            #expect(needed == model.size + ModelDownload.diskSpare)
        } else { Issue.record("Expected full-staging .disk block, got \(String(describing: dl.blocked))") }

        let stagingDir = support.appending(path: "model-updates/\(model.name)")
        try FileManager.default.createDirectory(at: stagingDir, withIntermediateDirectories: true)
        try Data("leftover".utf8).write(to: stagingDir.appending(path: "weights.gguf.part"))
        dl.cancel(); dl.remove(); await dl.waitForWork()
        #expect(!FileManager.default.fileExists(atPath: stagingDir.path))
    }

    @Test("ApprovedFolderSearch rejects symlink escapes and LocalFolderRAGWatcher survives concurrent watch/stop stress")
    func approvedFolderSearchRejectsSymlinkEscapeAndRAGWatcherStress() async throws {
        let root = try Self.makeTempDir("symlink-rag"); defer { try? FileManager.default.removeItem(at: root) }
        let approved = root.appending(path: "approved"), outside = root.appending(path: "outside")
        try FileManager.default.createDirectory(at: approved, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: outside, withIntermediateDirectories: true)
        let secret = outside.appending(path: "secret.txt")
        try Data("audituniqueescape42 secret content".utf8).write(to: secret)
        try FileManager.default.createSymbolicLink(at: approved.appending(path: "escape.txt"), withDestinationURL: secret)
        try Data("audituniqueescape42 legitimate local note".utf8).write(to: approved.appending(path: "legit.txt"))
        let matches = ApprovedFolderSearch.search(query: "audituniqueescape42", folders: [approved.path])
        #expect(matches.count == 1 && matches[0].relativePath.hasSuffix("legit.txt"))

        let watcher = LocalFolderRAGWatcher()
        await withTaskGroup(of: Void.self) { group in
            for i in 0..<6 {
                group.addTask {
                    for j in 0..<6 {
                        if (i + j).isMultiple(of: 2) { watcher.watch(folders: [approved.path]) { _ in } }
                        else { watcher.stop() }
                    }
                }
            }
        }
        watcher.stop()
    }

    @Test("Nested sheet outside-click on grandparent window evaluates against clicked grandparent frame")
    func nestedSheetGrandparentOutsideClickEvaluatesAgainstClickedWindow() {
        let grandparent = CloakModalDismissGuardState.Rect(x: 0, y: 0, width: 1000, height: 800)
        let topSheet = CloakModalDismissGuardState.Rect(x: 250, y: 250, width: 300, height: 200)
        let clean = CloakModalDismissGuardState.evaluateOutsideClick(
            clickX: 50, clickY: 50, topSheetFrame: topSheet, clickedWindowFrame: grandparent,
            isAncestorOfTopSheet: true, isEligibleSwiftUISheet: true, hasInteractiveChildPopover: false, isTopLeftTrafficLight: false, isEditingOrBusy: false)
        let dirty = CloakModalDismissGuardState.evaluateOutsideClick(
            clickX: 50, clickY: 50, topSheetFrame: topSheet, clickedWindowFrame: grandparent,
            isAncestorOfTopSheet: true, isEligibleSwiftUISheet: true, hasInteractiveChildPopover: false, isTopLeftTrafficLight: false, isEditingOrBusy: true)
        #expect(clean == .dismissTopSheet && dirty == .blockedByEditing)
    }
}
