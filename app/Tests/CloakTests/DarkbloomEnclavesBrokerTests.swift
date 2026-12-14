@testable import CloakChat
@testable import CloakControl
@testable import CloakDarkbloom
import Darwin
import Foundation
import Testing

@Suite("Darkbloom, Enclaves & Secrets Broker Phase 2 Hardening")
struct DarkbloomEnclavesBrokerTests {
    @MainActor
    private static func makeDarkbloomParts(
        client: DarkbloomControlClient,
        snapshot: @escaping @Sendable () -> DarkbloomSnapshot,
        isDaemonAlive: @escaping @Sendable () -> Bool = { false },
        run: @escaping @Sendable (URL, [String], String) async throws(DarkbloomFailure) -> Void = { _, _, _ throws(DarkbloomFailure) in },
        capture: @escaping @Sendable (URL, [String]) async -> String = { _, _ in "" },
        readSetup: @escaping @Sendable (Bool) async -> DarkbloomSetup = { _ in DarkbloomSetup() },
        qosPolicy: @escaping @MainActor @Sendable () -> ServingQoSPolicy = { .default },
        hostCondition: @escaping @Sendable () -> ServingHostCondition = {
            ServingHostCondition(onBattery: false, lowPowerMode: false, thermal: .nominal, hour: 14)
        }
    ) -> DarkbloomMode.Parts {
        let find: @Sendable () async throws(DarkbloomFailure) -> Darkbloom.Lookup = {
            .ready(
                Darkbloom.Found(
                    binary: URL(filePath: "/tmp/darkbloom"),
                    version: "0.10.19",
                    flags: ["--local", "--me-first", "--route", "--bind", "--model"],
                    control: client,
                    snapshot: snapshot()
                )
            )
        }
        return DarkbloomMode.Parts(
            systemFits: { true },
            cloakMemory: { 8 * 1_073_741_824 },
            find: find,
            discoverControl: { () throws(DarkbloomFailure) in client },
            isDaemonAlive: isDaemonAlive,
            run: run,
            install: { _ throws(DarkbloomFailure) in },
            capture: capture,
            readSetup: readSetup,
            fetchPricing: { nil },
            fetchCapabilities: { _ in [:] },
            hostSupports: { _ in true },
            openURL: { _ in },
            loadChosenModel: { nil },
            saveChosenModel: { _ in },
            qosPolicy: qosPolicy,
            hostCondition: hostCondition,
            pollInterval: .milliseconds(20),
            reconnectDelay: .milliseconds(20)
        )
    }

    @MainActor
    private static func waitUntil(_ condition: @MainActor () async -> Bool) async {
        for _ in 0..<200 {
            if await condition() { return }
            try? await Task.sleep(for: .milliseconds(10))
        }
    }

    @Test("Darkbloom keeps unrelated failure across steady-state SSE ticks and cancels diagnostics on close")
    @MainActor
    func darkbloomFailurePersistenceAndDiagnosticCancellation() async {
        let (events, emit) = AsyncThrowingStream.makeStream(of: DarkbloomSnapshot.self)
        defer { emit.finish() }
        let model = DarkbloomSnapshot.Model(
            id: "bonsai-27b",
            displayName: "Bonsai 27B",
            sizeGb: 9.0,
            memoryGb: 10.0,
            downloaded: true,
            serving: true,
            loaded: true,
            eligible: true,
            network: true,
            registration: "routable"
        )
        let runningSnap = DarkbloomSnapshot(
            version: "0.10.19",
            linked: true,
            state: "running",
            providerStatus: "online",
            models: [model],
            operations: [],
            memory: .init(totalGb: 48, pinBudgetGb: 32),
            endpoint: .init(baseUrl: "http://127.0.0.1:8001/v1", authenticated: true)
        )
        let setup = DarkbloomSetup(
            job: .init(mode: .both, bind: "127.0.0.1:8001", models: ["bonsai-27b"], loaded: true, running: true, runsAtLoad: false)
        )
        let client = DarkbloomControlClient(
            state: { () async throws(DarkbloomError) in runningSnap },
            cloud: { () async throws(DarkbloomError) in DarkbloomCloudEarnings(linked: true) },
            endpointKey: { () async throws(DarkbloomError) in nil },
            act: { action throws(DarkbloomError) in
                if case .remove(let m) = action {
                    return DarkbloomSnapshot.Operation(id: "op-rm-1", action: "remove", state: "running", model: m)
                }
                return DarkbloomSnapshot.Operation(id: "op-other", action: "stop", state: "succeeded")
            },
            events: { events }
        )
        let mode = DarkbloomMode(
            parts: Self.makeDarkbloomParts(
                client: client,
                snapshot: { runningSnap },
                isDaemonAlive: { true },
                capture: { _, _ in
                    try? await Task.sleep(for: .milliseconds(250))
                    return "late-diagnostic-output"
                },
                readSetup: { _ in setup }
            )
        )
        mode.open()
        await Self.waitUntil { mode.connected && mode.state == .serving }

        mode.removeModel("bonsai-27b")
        try? await Task.sleep(for: .milliseconds(20))
        var failedRemove = runningSnap
        failedRemove.operations = [
            DarkbloomSnapshot.Operation(id: "op-rm-1", action: "remove", state: "failed", message: "Model is busy", model: "bonsai-27b"),
        ]
        emit.yield(failedRemove)
        await Self.waitUntil { mode.state == .failed(DarkbloomFailure("Couldn't remove", detail: "Model is busy")) }

        // A steady-state heartbeat tick while already running must not wipe the remove failure.
        emit.yield(runningSnap)
        try? await Task.sleep(for: .milliseconds(40))
        #expect(mode.state == .failed(DarkbloomFailure("Couldn't remove", detail: "Model is busy")))

        // Starting diagnostics then closing cancels the diagnostic task and prevents stale output.
        mode.runDiagnostic("doctor")
        #expect(mode.runningDiagnostic == true)
        mode.close()
        #expect(mode.runningDiagnostic == false)
        try? await Task.sleep(for: .milliseconds(300))
        #expect(mode.diagnosticOutput == nil)
    }

    @Test("Darkbloom enforceSecurityProfile blocks Earn across ticks and stops active network serving")
    @MainActor
    func darkbloomSecurityProfileBlocksEarn() async {
        let (events, emit) = AsyncThrowingStream.makeStream(of: DarkbloomSnapshot.self)
        defer { emit.finish() }
        actor StopCounter {
            var stops = 0
            func inc() { stops += 1 }
            func value() -> Int { stops }
        }
        let counter = StopCounter()
        let model = DarkbloomSnapshot.Model(
            id: "bonsai-27b",
            displayName: "Bonsai 27B",
            sizeGb: 9.0,
            memoryGb: 10.0,
            downloaded: false,
            serving: true,
            loaded: true,
            eligible: true,
            network: true,
            registration: "routable"
        )
        let runningSnap = DarkbloomSnapshot(
            version: "0.10.19",
            linked: true,
            state: "running",
            providerStatus: "online",
            models: [model],
            operations: [],
            memory: .init(totalGb: 48, pinBudgetGb: 32)
        )
        let setup = DarkbloomSetup(
            job: .init(mode: .both, bind: "127.0.0.1:8001", models: ["bonsai-27b"], loaded: true, running: true, runsAtLoad: false)
        )
        let client = DarkbloomControlClient(
            state: { () async throws(DarkbloomError) in runningSnap },
            cloud: { () async throws(DarkbloomError) in DarkbloomCloudEarnings(linked: true) },
            endpointKey: { () async throws(DarkbloomError) in nil },
            act: { action throws(DarkbloomError) in
                if case .stop = action { await counter.inc() }
                return DarkbloomSnapshot.Operation(id: "op-stop", action: "stop", state: "running")
            },
            events: { events }
        )
        let mode = DarkbloomMode(
            parts: Self.makeDarkbloomParts(
                client: client,
                snapshot: { runningSnap },
                isDaemonAlive: { true },
                readSetup: { _ in setup }
            )
        )
        mode.open()
        await Self.waitUntil { mode.connected && mode.alsoServe }

        mode.enforceSecurityProfile(allowsNetworkServing: false)
        await Self.waitUntil { await counter.value() == 1 }
        #expect(mode.alsoServe == false)

        // Subsequent SSE tick while daemon is still draining must not re-enable alsoServe.
        emit.yield(runningSnap)
        try? await Task.sleep(for: .milliseconds(40))
        #expect(mode.alsoServe == false)

        // Explicit attempt to select Earn stays blocked while networkServingAllowed == false.
        mode.setServingMode(.network)
        #expect(mode.alsoServe == false)
        mode.close()
    }

    @Test("SecretsBroker addKnownHostLine pins, replaces, and removes hosts via Rust FFI with 0600 permissions")
    func secretsBrokerAddKnownHostLineFFI() throws {
        let dir = FileManager.default.temporaryDirectory
            .appending(path: "cloak-sb-kh-\(UUID().uuidString.prefix(8))", directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let broker = SecretsBroker(baseDir: dir, approver: { _, _ in (false, "denied") })
        let keyA = Data("host-key-alpha-0123456789abcdef".utf8).base64EncodedString()
        let keyB = Data("host-key-bravo-0123456789abcdef".utf8).base64EncodedString()

        try broker.addKnownHostLine(alias: "devbox", line: "devbox ssh-ed25519 \(keyA)", replace: false)
        let first = broker.listKnownHosts()
        #expect(first.count == 1)
        #expect(first.first?.alias == "devbox")
        let fpA = first.first?.fingerprint

        let attrs = try FileManager.default.attributesOfItem(atPath: broker.knownHostsURL.path)
        let perms = (attrs[.posixPermissions] as? NSNumber)?.intValue
        #expect(perms == 0o600)

        try broker.addKnownHostLine(alias: "devbox", line: "devbox ssh-ed25519 \(keyB)", replace: true)
        let replaced = broker.listKnownHosts()
        #expect(replaced.count == 1)
        #expect(replaced.first?.fingerprint != fpA)

        try broker.removeKnownHost(alias: "devbox")
        #expect(broker.listKnownHosts().isEmpty)

        // Anon-only profile allows Tor cloud routes but must NOT allow clearnet cloud integrations.
        #expect(SecurityProfile.anonCloud.allowsAnyCloud == true)
        #expect(SecurityProfile.anonCloud.allowsCloudIntegrations == false)
        #expect(SecurityProfile.privateCloud.allowsCloudIntegrations == true)
        #expect(SecurityProfile.localOnly.allowsCloudIntegrations == false)
    }

    @Test("CloudReceiptBundle serializes PhalaSummary and detects tampering")
    func cloudReceiptBundleIncludesPhalaEvidenceAndVerifiesDigest() throws {
        let proofJSON = Data(#"{"passed_at":1795125440,"keyset_digest":"aa","not_after":1795211840,"tls_key_sha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","app_id":"app-phala-1","compose_sha256":"cc","repo_url":"https://github.com/phala/gw","repo_commit":"0123456789abcdef","tls_protocol":"TLSv1.3","tls_key_exchange":"X25519"}"#.utf8)
        let receiptJSON = Data(#"{"id":"rcpt-42","served_at":1795125441,"key_id":"kid-7","request_sha256":"11aa","response_sha256":"22bb","upstream":[{"session_id":"s1","model_id":"qwen/qwen3.8-27b","host":"gpu01.phala.example","tee_source":"intel-tdx"}]}"#.utf8)
        let dec = JSONDecoder()
        dec.keyDecodingStrategy = .convertFromSnakeCase
        dec.dateDecodingStrategy = .secondsSince1970
        let proof = try dec.decode(PhalaProof.self, from: proofJSON)
        let phalaReceipt = try dec.decode(PhalaReceipt.self, from: receiptJSON)

        let prepared = PreparedCloudRequest(
            conversationID: UUID(),
            turnID: UUID(),
            providerName: "Phala",
            modelName: "qwen/qwen3.8-27b",
            destination: "inference.phala.com",
            transport: "Tor + TLS 1.3",
            outgoingText: "hello",
            wireMessages: [CloudWireMessage(index: 0, role: "user", content: "hello")],
            replacements: [],
            replacementCount: 0,
            includedContext: CloudIncludedContext(priorTurnCount: 0),
            spending: CloudSpendingSummary(method: "Phala Key", detail: "Confidential Gateway"),
            rewrittenLocally: false,
            restoresInReply: false
        )
        var sent = SentCloudReceipt(from: prepared, sentAt: Date(timeIntervalSince1970: 1_795_125_442))
        sent.phala = PhalaEvidence(proof: proof, receipt: phalaReceipt)

        let bundle = CloudReceiptBundleExporter.makeBundle(
            receipts: [sent],
            build: CloudReceiptBundle.BuildPosture(release: "0.11.0-985", securityProfile: "All modes"),
            exportedAt: Date(timeIntervalSince1970: 1_795_125_450)
        )
        let encoded = try CloudReceiptBundleExporter.encodeJSON(bundle)
        let verified = try CloudReceiptBundleExporter.decodeAndVerify(data: encoded)
        #expect(verified.isValid == true)
        #expect(verified.bundle.entries.count == 1)
        let phala = try #require(verified.bundle.entries.first?.phala)
        #expect(phala.appId == "app-phala-1")
        #expect(phala.repoCommit == "0123456789abcdef")
        #expect(phala.receiptId == "rcpt-42")
        #expect(phala.upstreamHosts == ["gpu01.phala.example"])

        let tampered = Data(String(decoding: encoded, as: UTF8.self).replacingOccurrences(of: "rcpt-42", with: "rcpt-99").utf8)
        let tamperedResult = try CloudReceiptBundleExporter.decodeAndVerify(data: tampered)
        #expect(tamperedResult.isValid == false)
    }

    @Test("NearTraceExporter.scan rejects symlinks and files exceeding 64 MiB while reading regular traces")
    func nearTraceExporterSkipsSymlinksAndOversizedFiles() throws {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appending(path: "cloak-trace-sec-\(UUID().uuidString.prefix(8))", directoryHint: .isDirectory)
        let tracesDir = root.appending(path: "Traces", directoryHint: .isDirectory)
        try fm.createDirectory(at: tracesDir, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: root) }

        let validJSON = Data(#"[{"role":"meta","source":"cloak"},{"role":"user","content":"hi"},{"role":"assistant","content":"hello"}]"#.utf8)
        let regularID = UUID()
        try validJSON.write(to: NearTraceExporter.fileURL(for: regularID, in: tracesDir))

        // Symlink inside Traces/ pointing to a valid JSON file outside Traces/ must be ignored.
        let outsideFile = root.appending(path: "outside.json")
        try validJSON.write(to: outsideFile)
        let symlinkID = UUID()
        try fm.createSymbolicLink(at: NearTraceExporter.fileURL(for: symlinkID, in: tracesDir), withDestinationURL: outsideFile)

        // Sparse regular file larger than maxTraceReadBytes must be ignored without reading into RAM.
        let oversizedID = UUID()
        let oversizedURL = NearTraceExporter.fileURL(for: oversizedID, in: tracesDir)
        let fd = Darwin.open(oversizedURL.path, O_WRONLY | O_CREAT | O_TRUNC, 0o600)
        #expect(fd >= 0)
        if fd >= 0 {
            defer { Darwin.close(fd) }
            let rc = Darwin.ftruncate(fd, off_t(NearTraceExporter.maxTraceReadBytes) + 1)
            #expect(rc == 0)
        }

        let scanned = NearTraceExporter.scan(in: tracesDir)
        #expect(scanned.count == 1)
        #expect(scanned[regularID]?.turnCount == 1)
        #expect(scanned[symlinkID] == nil)
        #expect(scanned[oversizedID] == nil)

        // Whitespace-only turns must not count as eligible.
        var conv = Conversation(turns: [
            Turn(original: "   ", reworded: nil, answer: "reply"),
            Turn(original: "q1", reworded: nil, answer: "   "),
            Turn(original: "q2", reworded: nil, answer: "real answer"),
        ])
        conv.near = true
        #expect(NearTraceExporter.eligibleTurns(in: conv).count == 1)
    }
}
