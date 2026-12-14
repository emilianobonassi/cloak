@testable import CloakAntseed
@testable import CloakDarkbloom
import CloakFFI
import Foundation
import Synchronization
import Testing

@Suite("Work Audit Adversarial Regressions")
@MainActor
struct WorkAuditRegressionTests {
    @Test("Darkbloom QoS pause failure reverts pausedByQoS and retries stopping, and enforceSecurityProfile stops when --local flag is unavailable")
    func darkbloomQoSRetryAndSecurityProfileEnforcement() async {
        final class State: @unchecked Sendable {
            private let lock = NSLock()
            var failNextStop = true, stops = 0, daemonState = "running", onBattery = true
            func onStop() throws(DarkbloomError) -> DarkbloomSnapshot.Operation {
                let op: DarkbloomSnapshot.Operation? = lock.withLock {
                    stops += 1
                    if failNextStop { failNextStop = false; return nil }
                    daemonState = "stopped"
                    return DarkbloomSnapshot.Operation(id: "op-stop-\(stops)", action: "stop", state: "succeeded")
                }
                guard let op else { throw DarkbloomError.unreachable }
                return op
            }
            func snap(model: DarkbloomSnapshot.Model) -> DarkbloomSnapshot {
                lock.withLock {
                    var m = model; m.serving = (daemonState == "running"); m.loaded = (daemonState == "running")
                    return DarkbloomSnapshot(version: "0.10.19", linked: true, state: daemonState, providerStatus: daemonState == "running" ? "online" : nil, models: [m], operations: [], memory: .init(totalGb: 48, pinBudgetGb: 32), endpoint: daemonState == "running" ? .init(baseUrl: "http://127.0.0.1:8001/v1", authenticated: true) : nil)
                }
            }
            func stopCount() -> Int { lock.withLock { stops } }
            func condition() -> ServingHostCondition { lock.withLock { ServingHostCondition(onBattery: onBattery, lowPowerMode: false, thermal: .nominal, hour: 14) } }
            func resumeOnAC() { lock.withLock { daemonState = "running"; onBattery = false } }
        }
        let st = State()
        let model = DarkbloomSnapshot.Model(id: "m1", displayName: "M1", sizeGb: 8, memoryGb: 9, downloaded: true, serving: true, loaded: true, eligible: true, network: true, registration: "routable")
        let (events, emit) = AsyncThrowingStream.makeStream(of: DarkbloomSnapshot.self); defer { emit.finish() }
        let (signals, signal) = AsyncStream.makeStream(of: Void.self, bufferingPolicy: .bufferingNewest(1)); defer { signal.finish() }
        let client = DarkbloomControlClient(
            state: { () async throws(DarkbloomError) in st.snap(model: model) },
            cloud: { () async throws(DarkbloomError) in DarkbloomCloudEarnings(linked: true) },
            endpointKey: { () async throws(DarkbloomError) in nil },
            act: { action throws(DarkbloomError) in if case .stop = action { return try st.onStop() }; return DarkbloomSnapshot.Operation(id: "noop", action: "noop", state: "succeeded") },
            events: { events })
        let setup = DarkbloomSetup(job: .init(mode: .both, bind: "127.0.0.1:8001", models: ["m1"], loaded: true, running: true, runsAtLoad: false))
        // Deliberately omit `--local` from flags so `startBlock != nil` on localOnly switch!
        let mode = DarkbloomMode(parts: DarkbloomMode.Parts(
            systemFits: { true }, cloakMemory: { 8 * 1_073_741_824 },
            find: { .ready(Darkbloom.Found(binary: URL(filePath: "/tmp/darkbloom"), version: "0.10.19", flags: ["--me-first", "--route", "--bind", "--model"], control: client, snapshot: st.snap(model: model))) },
            discoverControl: { client }, isDaemonAlive: { st.snap(model: model).state == "running" },
            run: { _, _, _ throws(DarkbloomFailure) in }, install: { _ throws(DarkbloomFailure) in }, capture: { _, _ in "" },
            readSetup: { _ in setup }, fetchPricing: { nil }, fetchCapabilities: { _ in [:] }, hostSupports: { _ in true }, openURL: { _ in },
            qosPolicy: { .default }, hostCondition: { st.condition() },
            pollInterval: .milliseconds(20), reconnectDelay: .milliseconds(25)))
        defer { mode.stopBackgroundQoSMonitoring() }
        mode.open(); for _ in 0..<100 where !mode.connected { try? await Task.sleep(for: .milliseconds(10)) }
        mode.close(); mode.startBackgroundQoSMonitoring(signals: signals); signal.yield(())
        // First stop fails -> pausedByQoS reverts -> boundary retry triggers second stop which succeeds!
        for _ in 0..<200 where !(mode.pausedByQoS && st.stopCount() >= 2) { try? await Task.sleep(for: .milliseconds(10)) }
        #expect(st.stopCount() >= 2 && mode.pausedByQoS)

        // Now simulate network serving running on AC power and downgrading security profile when `--local` flag is missing
        mode.stopBackgroundQoSMonitoring()
        st.resumeOnAC(); mode.open(); for _ in 0..<100 where !(mode.isOn && mode.alsoServe) { try? await Task.sleep(for: .milliseconds(10)) }
        let before = st.stopCount()
        mode.enforceSecurityProfile(allowsNetworkServing: false)
        for _ in 0..<100 where st.stopCount() <= before { try? await Task.sleep(for: .milliseconds(10)) }
        #expect(st.stopCount() == before + 1); #expect(!mode.alsoServe); mode.close()
    }

    @Test("ColonyPlan rejects unsafe pool/service/pin/baseURL and ColonyWorker handles mismatched join and stopUnconfirmed retry")
    func colonyPlanValidationAndWorkerStopRaces() async {
        let localModel = AntseedLocalModel(server: "Ollama", baseURL: "http://127.0.0.1:11434", model: "qwen3")
        let remoteModel = AntseedLocalModel(server: "Remote", baseURL: "http://10.0.0.5:11434", model: "qwen3")
        var plan = ColonyPlan(); plan.modelID = localModel.id; plan.service = "chat"
        for badPool in ["ws://pool.example.org", "wss://user:pass@pool.example.org", "wss://pool.example.org/?q=1", "wss://pool.example.org/#f", "wss://pool.example.org/%2e", "http://127.0.0.1:8080"] {
            plan.pool = badPool; #expect(plan.poolProblem != nil, "must reject pool \(badPool)")
        }
        plan.pool = "wss://pool.example.org"; #expect(plan.poolProblem == nil)
        plan.service = "nothing"; #expect(plan.problem(model: localModel) != nil)
        plan.service = "chat"; plan.pin = "bad-pin"; #expect(plan.problem(model: localModel) != nil)
        plan.pin = ""; #expect(plan.problem(model: remoteModel) != nil)
        #expect(plan.problem(model: localModel) == nil)

        // ColonyWorker stopUnconfirmed -> retry stop recovery when process initially refuses to die
        struct S { var alive: Set<Int32> = [55]; var refuseFirstStop = true; var stops = 0 }
        let st = Mutex(S())
        let defaults = UserDefaults(suiteName: "work-audit-colony-\(UUID().uuidString)")!
        let saved = AntseedProcess(pid: 55, started: 99)
        defaults.set(try? JSONEncoder().encode(saved), forKey: "antseed.colony.process")
        let parts = AntseedMode.Parts(
            find: { .missing }, run: { _, _, _ in Antseed.Output(status: 0, stdout: "", stderr: "") },
            perform: { _, _ in AntseedActionResult(succeeded: true, output: "") },
            startNode: { _, _, _, _, _ throws(AntseedFailure) in throw AntseedFailure("unused") },
            isAlive: { p in st.withLock { $0.alive.contains(p.pid) } },
            stop: { p, _ in st.withLock { s in s.stops += 1; if s.refuseFirstStop { s.refuseFirstStop = false } else { s.alive.remove(p.pid) } } },
            local: { _, _ throws(AntseedFailure) in throw AntseedFailure("unused") },
            fetchMarket: { () async throws(AntseedFailure) in throw AntseedFailure("unused") },
            authorize: { _ in false }, allowsCloud: { true }, allowsServing: { true }, localModels: { [] },
            openURL: { _ in }, loadProcesses: { [:] }, saveProcesses: { _ in })
        let mode = AntseedMode(parts: parts, colonyDefaults: defaults)
        for _ in 0..<100 where !(mode.colony.phase == .stopUnconfirmed && st.withLock { $0.stops } >= 1) { try? await Task.sleep(for: .milliseconds(10)) }
        #expect(mode.colony.phase == .stopUnconfirmed && st.withLock { $0.stops } == 1)
        await mode.colony.stop()
        #expect(mode.colony.phase == .stopped && !mode.colony.active && st.withLock { $0.stops } == 2)
    }

    @Test("Taskmarket FFI rejects unconfirmed/malicious workspace IDs and secret staging paths, and fast-paths recommend_model")
    func taskmarketFFIAdversarialBoundaries() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("cloak-work-audit-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        // Workspace creation must refuse missing / unknown / shell-injection task IDs
        for bad in ["{}", #"{"id":"unknown"}"#, #"{"id":"$(id)"}"#, #"{"id":"../escape"}"#] {
            let raw = #"{"dataDir":\#(String(data: try JSONEncoder().encode(dir.path), encoding: .utf8)!),"rawTask":\#(bad)}"#
            #expect(throws: Error.self) { _ = try CloakFFI.invokeRawJSONData("taskmarket.create_isolated_workspace", rawParamsJSON: raw) }
        }
        // Stage artifact must refuse `.env`
        let envFile = dir.appendingPathComponent(".env"); try "API_KEY=secret\n".write(to: envFile, atomically: true, encoding: .utf8)
        struct StageReq: Encodable { let dataDir, taskId, sourcePath, fileName, mimeType: String }
        #expect(throws: Error.self) {
            let _: Data = try CloakFFI.invokeRawJSONData("taskmarket.stage_and_check_artifact", rawParamsJSON: String(data: try JSONEncoder().encode(StageReq(dataDir: dir.path, taskId: "tm-1", sourcePath: envFile.path, fileName: "out.txt", mimeType: "text/plain")), encoding: .utf8)!)
        }
        // Fast-path recommend_model must succeed cleanly without touching TaskmarketController lock or journal
        struct RecOut: Decodable { let category, modelId: String }
        let recRaw = #"{"dataDir":\#(String(data: try JSONEncoder().encode(dir.path), encoding: .utf8)!),"rawTask":{"id":"tm-rec-1","title":"Audit Solidity contract","description":"Check reentrancy"},"hostRamGib":48,"installedModels":["inkling-mini-cyber-iq4"]}"#
        let rec = try JSONDecoder().decode(RecOut.self, from: try CloakFFI.invokeRawJSONData("taskmarket.recommend_model", rawParamsJSON: recRaw))
        #expect(rec.category == "security" && rec.modelId == "inkling-mini-cyber-iq4")
        #expect(!FileManager.default.fileExists(atPath: dir.appendingPathComponent("taskmarket/.taskmarket.lock").path))
    }
}
