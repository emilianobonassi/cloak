@testable import CloakDarkbloom
import Foundation
import Testing
@Suite
@MainActor
struct DarkbloomTests {
    private static func makeParts(
        client: DarkbloomControlClient,
        snapshot: @escaping @Sendable () -> DarkbloomSnapshot,
        find: (@Sendable () async throws(DarkbloomFailure) -> Darkbloom.Lookup)? = nil,
        isDaemonAlive: @escaping @Sendable () -> Bool = { false },
        run: @escaping @Sendable (URL, [String], String) async throws(DarkbloomFailure) -> Void = { _, _, _ throws(DarkbloomFailure) in },
        capture: @escaping @Sendable (URL, [String]) async -> String = { _, _ in "" },
        readSetup: @escaping @Sendable (Bool) async -> DarkbloomSetup = { _ in DarkbloomSetup() },
        loadChosenModel: @escaping @MainActor () -> String? = { nil },
        saveChosenModel: @escaping @MainActor (String?) -> Void = { _ in },
        qosPolicy: (@Sendable () -> ServingQoSPolicy)? = nil,
        hostCondition: (@Sendable () -> ServingHostCondition)? = nil,
        reconnectDelay: Duration = .milliseconds(20)
    ) -> DarkbloomMode.Parts {
        let defaultFind: @Sendable () async throws(DarkbloomFailure) -> Darkbloom.Lookup = {
            .ready(Darkbloom.Found(binary: URL(filePath: "/tmp/darkbloom"), version: "0.10.19", flags: ["--local", "--me-first", "--route", "--bind", "--model"], control: client, snapshot: snapshot()))
        }
        return DarkbloomMode.Parts(
            systemFits: { true }, cloakMemory: { 8 * 1_073_741_824 },
            find: find ?? defaultFind,
            discoverControl: { () throws(DarkbloomFailure) in client }, isDaemonAlive: isDaemonAlive,
            run: run, install: { _ throws(DarkbloomFailure) in }, capture: capture, readSetup: readSetup,
            fetchPricing: { nil }, fetchCapabilities: { _ in [:] }, hostSupports: { _ in true }, openURL: { _ in },
            loadChosenModel: loadChosenModel, saveChosenModel: saveChosenModel,
            qosPolicy: qosPolicy ?? { .default }, hostCondition: hostCondition ?? { ServingHostCondition(onBattery: false, lowPowerMode: false, thermal: .nominal, hour: 14) },
            pollInterval: .milliseconds(20), reconnectDelay: reconnectDelay
        )
    }
    @Test func cloudEarningsDecodesLivePayloadsAndFormatsMicroUSDExactly() throws {
        let cloudJSON = Data(#"{"linked":true,"earnings_complete":true,"account_id":"acct_redacted","earnings_since":1795219200,"local_day_micro_usd":null,"observed_at":1795741958.025741,"settled_records":"8802","balance_micro_usd":"15921027","local_earnings_micro_usd":null,"lifetime_micro_usd":"4921027","week_micro_usd":"12888","local_lifetime_micro_usd":null}"#.utf8)
        let decoded = try JSONDecoder.darkbloom.decode(DarkbloomCloudEarnings.self, from: cloudJSON)
        #expect(decoded.linked == true); #expect(decoded.balanceMicroUsd == 15_921_027); #expect(decoded.lifetimeMicroUsd == 4_921_027)
        #expect(decoded.weekMicroUsd == 12_888); #expect(decoded.settledRecords == 8_802); #expect(decoded.earningsComplete == true); #expect(decoded.localDayMicroUsd == nil)
        #expect(DarkbloomCloudEarnings.formatMicroUSD(0) == "$0.00"); #expect(DarkbloomCloudEarnings.formatMicroUSD(1) == "<$0.0001")
        #expect(DarkbloomCloudEarnings.formatMicroUSD(50) == "$0.0001"); #expect(DarkbloomCloudEarnings.formatMicroUSD(12_888) == "$0.0129")
        #expect(DarkbloomCloudEarnings.formatMicroUSD(50_000) == "$0.05"); #expect(DarkbloomCloudEarnings.formatMicroUSD(99_950) == "$0.10")
        #expect(DarkbloomCloudEarnings.formatMicroUSD(100_000) == "$0.10"); #expect(DarkbloomCloudEarnings.formatMicroUSD(4_921_027) == "$4.92")
        #expect(DarkbloomCloudEarnings.formatMicroUSD(15_921_027) == "$15.92")
        let activity = try JSONDecoder.darkbloom.decode(DarkbloomSnapshot.Activity.self, from: Data(#"{"started_at":1795740000,"requests":"42","processed_output_tokens":"12500","earnings_micro_usd":"245000"}"#.utf8))
        #expect(activity.resolvedRequests == 42); #expect(activity.resolvedTokens == 12_500); #expect(activity.earningsMicroUsd == 245_000)
    }
    @Test func hostSupportsEnforcesM5GLM5NextAndFailsClosedOnUnknownTags() {
        let gib: UInt64 = 1_073_741_824
        #expect(Darkbloom.hostSupports(requiredCapabilities: [], cpuBrand: "Apple M4 Max", physicalMemoryBytes: 48 * gib))
        #expect(Darkbloom.hostSupports(requiredCapabilities: ["model_revisions_v1", "cache_policy_v1"], cpuBrand: "Apple M4 Max", physicalMemoryBytes: 48 * gib))
        #expect(!Darkbloom.hostSupports(requiredCapabilities: ["apple_m5", "mlx_nax"], cpuBrand: "Apple M4 Max", physicalMemoryBytes: 128 * gib))
        #expect(Darkbloom.hostSupports(requiredCapabilities: ["apple_m5", "mlx_nax"], cpuBrand: "Apple M5", physicalMemoryBytes: 32 * gib))
        #expect(!Darkbloom.hostSupports(requiredCapabilities: ["apple_m5", "mlx_nax", "glm5_next_v1"], cpuBrand: "Apple M5", physicalMemoryBytes: 64 * gib))
        #expect(!Darkbloom.hostSupports(requiredCapabilities: ["apple_m5", "mlx_nax", "glm5_next_v1"], cpuBrand: "Apple M5 Max", physicalMemoryBytes: 128 * gib))
        #expect(Darkbloom.hostSupports(requiredCapabilities: ["apple_m5", "mlx_nax", "glm5_next_v1"], cpuBrand: "Apple M5 Max", physicalMemoryBytes: 256 * gib))
        #expect(Darkbloom.hostSupports(requiredCapabilities: ["apple_m5", "mlx_nax", "glm5_next_v1"], cpuBrand: "Apple M5 Ultra", physicalMemoryBytes: 512 * gib))
        #expect(!Darkbloom.hostSupports(requiredCapabilities: ["future_neural_v2"], cpuBrand: "Apple M5 Ultra", physicalMemoryBytes: 512 * gib))
    }
    @Test func setupRouteReleaseVersionAndReasonsRedaction() {
        let toml = "[network]\nroute = \"ignored\"\n\n[local]\nbind = \"127.0.0.1\"\nroute = \"this-mac\" # keep local"
        #expect(DarkbloomSetup.route(in: toml) == "this-mac")
        #expect(DarkbloomSetup.loopback("127.0.0.1")); #expect(DarkbloomSetup.loopback("::1")); #expect(!DarkbloomSetup.loopback("0.0.0.0"))
        #expect(Darkbloom.release("0.10.19") == [0, 10, 19]); #expect(Darkbloom.release("v0.10.19") == nil); #expect(Darkbloom.release("0.10") == nil)
        let syntheticStripe = "sk_" + "live_" + "supersecret1234567890abcdef"
        var reasons = DarkbloomReasons()
        reasons.hear("Starting...")
        reasons.hear("✗ Auth failed: Bearer \(syntheticStripe) token=abcdef123456 https://api.darkbloom.dev/auth?code=secret")
        reasons.hear("Trailing info line")
        let cleaned = reasons.reason ?? ""
        #expect(!cleaned.contains("sk_" + "live_")); #expect(!cleaned.contains("abcdef123456"))
        #expect(!cleaned.contains("code=secret")); #expect(cleaned.contains("https://api.darkbloom.dev/auth"))
    }
    @Test(.timeLimit(.minutes(1)))
    func modeLinkToServeConcurrentActionsAndAccountSignIn() async throws {
        let (events, emit) = AsyncThrowingStream.makeStream(of: DarkbloomSnapshot.self); defer { emit.finish() }
        actor Recorder {
            var actions: [DarkbloomAction] = [], startedArgs: [[String]] = [], cloudCalls = 0
            var cloudResult: Result<DarkbloomCloudEarnings, DarkbloomError> = .success(DarkbloomCloudEarnings(linked: true, balanceMicroUsd: 15_921_027, lifetimeMicroUsd: 4_921_027, weekMicroUsd: 12_888, settledRecords: 8_802, earningsComplete: true))
            func recordAction(_ a: DarkbloomAction) -> DarkbloomSnapshot.Operation {
                actions.append(a)
                return switch a {
                case .link: DarkbloomSnapshot.Operation(id: "op-link", action: "link", state: "running")
                case .stop: DarkbloomSnapshot.Operation(id: "op-stop", action: "stop", state: "running")
                case .update: DarkbloomSnapshot.Operation(id: "op-update", action: "update", state: "running")
                case .switchModels: DarkbloomSnapshot.Operation(id: "op-switch", action: "switch", state: "running")
                case .autopilotPause: DarkbloomSnapshot.Operation(id: "op-ap-pause", action: "autopilot_pause", state: "running")
                case .autopilotResume: DarkbloomSnapshot.Operation(id: "op-ap-resume", action: "autopilot_resume", state: "running")
                case .cancel: DarkbloomSnapshot.Operation(id: "op-cancel", action: "cancel", state: "running")
                case .accountSignIn: DarkbloomSnapshot.Operation(id: "op-signin", action: "account-signin", state: "running")
                case .download(let m): DarkbloomSnapshot.Operation(id: "op-dl", action: "download", state: "running", model: m)
                case .remove(let m): DarkbloomSnapshot.Operation(id: "op-rm", action: "remove", state: "running", model: m)
                }
            }
            func recordRun(_ args: [String]) { startedArgs.append(args) }
            func readCloud() throws(DarkbloomError) -> DarkbloomCloudEarnings { cloudCalls += 1; switch cloudResult { case .success(let v): return v; case .failure(let e): throw e } }
            func setCloudResult(_ r: Result<DarkbloomCloudEarnings, DarkbloomError>) { cloudResult = r }
        }
        let rec = Recorder()
        let model = DarkbloomSnapshot.Model(id: "ternary-bonsai-2-27b", displayName: "Ternary Bonsai 2 27B", sizeGb: 9.0, memoryGb: 10.0, downloaded: true, serving: false, loaded: false, eligible: true, network: true)
        let initial = DarkbloomSnapshot(version: "0.10.19", linked: false, accountRevision: "rev-1", state: "stopped", models: [model], operations: [], memory: .init(totalGb: 48, pinBudgetGb: 32))
        let client = DarkbloomControlClient(
            state: { () async throws(DarkbloomError) in initial }, cloud: { () async throws(DarkbloomError) in try await rec.readCloud() },
            endpointKey: { () async throws(DarkbloomError) in "local-secret-key" }, act: { action throws(DarkbloomError) in await rec.recordAction(action) }, events: { events })
        let mode = DarkbloomMode(parts: Self.makeParts(client: client, snapshot: { initial }, run: { _, args, _ throws(DarkbloomFailure) in await rec.recordRun(args) }, capture: { _, _ in "ok" }))
        mode.open(); await Self.until { mode.connected && mode.state == .stopped }; #expect(mode.state == .stopped)
        mode.setServingMode(.network); await Self.until { await rec.actions.contains(.link) }; #expect(mode.alsoServe == true)
        var linkedSnap = initial; linkedSnap.linked = true; linkedSnap.accountRevision = "rev-2"
        linkedSnap.operations = [DarkbloomSnapshot.Operation(id: "op-link", action: "link", state: "succeeded")]; emit.yield(linkedSnap)
        await Self.until { mode.cloudEarnings?.balanceMicroUsd == 15_921_027 }; await Self.until { !(await rec.startedArgs.isEmpty) }
        #expect(await rec.startedArgs.first == ["start", "--me-first", "--route", "this-mac", "--bind", "127.0.0.1", "--model", "ternary-bonsai-2-27b"])
        var runningLinkAndServe = linkedSnap; runningLinkAndServe.state = "running"
        runningLinkAndServe.operations = [DarkbloomSnapshot.Operation(id: "op-link-2", action: "link", state: "running")]; emit.yield(runningLinkAndServe)
        await Self.until { mode.snapshot?.state == "running" }
        mode.setServingMode(.off)
        await Self.until { let acts = await rec.actions; return acts.contains(.cancel(operation: "op-link-2")) && acts.contains(.stop) }
        var stopFailedSnap = linkedSnap; stopFailedSnap.state = "running"
        stopFailedSnap.operations = [DarkbloomSnapshot.Operation(id: "op-cancel", action: "cancel", state: "succeeded"), DarkbloomSnapshot.Operation(id: "op-stop", action: "stop", state: "failed", message: "Daemon busy")]
        emit.yield(stopFailedSnap)
        await Self.until { mode.state == .failed(DarkbloomFailure("Couldn't stop", detail: "Daemon busy")) }
        await rec.setCloudResult(.failure(.refused("Sign in to view account earnings"))); mode.refreshEarnings(force: true)
        await Self.until { mode.cloudEarningsError == "Sign in to view account earnings" }
        await rec.setCloudResult(.success(DarkbloomCloudEarnings(linked: true, balanceMicroUsd: 20_000_000))); mode.signInAccount()
        await Self.until { await rec.actions.contains(.accountSignIn) }
        var signedInSnap = linkedSnap; signedInSnap.accountRevision = "rev-3"
        signedInSnap.operations = [DarkbloomSnapshot.Operation(id: "op-signin", action: "account-signin", state: "succeeded")]; emit.yield(signedInSnap)
        await Self.until { mode.cloudEarningsError == nil && mode.cloudEarnings?.balanceMicroUsd == 20_000_000 }
        mode.close()
    }
    @Test(.timeLimit(.minutes(1)))
    func modeRejectsIneligibleModelAndClearsKeyOnClose() async {
        let (events, emit) = AsyncThrowingStream.makeStream(of: DarkbloomSnapshot.self); defer { emit.finish() }
        let badModel = DarkbloomSnapshot.Model(id: "m5-only-model", displayName: "M5 Only", sizeGb: 8, memoryGb: 9, downloaded: false, eligible: true, network: true)
        let goodModel = DarkbloomSnapshot.Model(id: "good-model", displayName: "Good Model", sizeGb: 8, memoryGb: 9, downloaded: true, eligible: true, network: true)
        let initial = DarkbloomSnapshot(version: "0.10.19", linked: false, state: "stopped", models: [badModel, goodModel], operations: [], memory: .init(totalGb: 48, pinBudgetGb: 32))
        var savedChoice: String? = "m5-only-model"
        let client = DarkbloomControlClient(
            state: { () async throws(DarkbloomError) in initial }, cloud: { () async throws(DarkbloomError) in DarkbloomCloudEarnings(linked: false) },
            endpointKey: { () async throws(DarkbloomError) in "db-local-key-123" },
            act: { action throws(DarkbloomError) in if case .download(let m) = action { return DarkbloomSnapshot.Operation(id: "op-dl-bad", action: "download", state: "running", model: m) }; return DarkbloomSnapshot.Operation(id: "op-other", action: "stop", state: "succeeded") },
            events: { events })
        let mode = DarkbloomMode(parts: Self.makeParts(client: client, snapshot: { initial }, loadChosenModel: { savedChoice }, saveChosenModel: { savedChoice = $0 }))
        mode.open(); await Self.until { mode.connected }
        await mode.showKey(); #expect(mode.shownKey == "db-local-key-123")
        mode.downloadModel("m5-only-model"); try? await Task.sleep(for: .milliseconds(20))
        var failedDownload = initial
        failedDownload.operations = [DarkbloomSnapshot.Operation(id: "op-dl-bad", action: "download", state: "failed", message: "Model is permanently ineligible (missing runtime capabilities)", model: "m5-only-model")]
        emit.yield(failedDownload)
        await Self.until { mode.rejectedModelIDs.contains("m5-only-model") }
        #expect(mode.chosenModelID == nil); #expect(savedChoice == nil); #expect(mode.eligibleModels.map(\.id) == ["good-model"])
        mode.close(); #expect(mode.shownKey == nil); await mode.showKey(); #expect(mode.shownKey == nil)
    }
    @Test("On-demand routable Darkbloom model reports .serving rather than staying stuck on .loading")
    @MainActor
    func onDemandRoutableModelReportsServingNotLoading() async {
        let (events, emit) = AsyncThrowingStream.makeStream(of: DarkbloomSnapshot.self); defer { emit.finish() }
        let routableOnDemand = DarkbloomSnapshot.Model(id: "ternary-bonsai-2-27b", displayName: "PrismML Bonsai 2 27B", sizeGb: 8.6, memoryGb: 10.0, downloaded: true, serving: true, loaded: false, eligible: true, network: true, registration: "routable")
        let initial = DarkbloomSnapshot(version: "0.10.19", linked: true, state: "running", providerStatus: "online", models: [routableOnDemand], operations: [], memory: .init(totalGb: 48, pinBudgetGb: 32), endpoint: .init(baseUrl: "http://127.0.0.1:8001/v1", authenticated: true))
        let client = DarkbloomControlClient(state: { () async throws(DarkbloomError) in initial }, cloud: { () async throws(DarkbloomError) in DarkbloomCloudEarnings(linked: true) }, endpointKey: { () async throws(DarkbloomError) in nil }, act: { _ throws(DarkbloomError) in DarkbloomSnapshot.Operation(id: "noop", action: "noop", state: "succeeded") }, events: { events })
        let setup = DarkbloomSetup(job: .init(mode: .both, bind: "127.0.0.1:8001", models: ["ternary-bonsai-2-27b"], loaded: true, running: true, runsAtLoad: false))
        let mode = DarkbloomMode(parts: Self.makeParts(client: client, snapshot: { initial }, isDaemonAlive: { true }, readSetup: { _ in setup }))
        mode.open(); await Self.until { mode.connected }; #expect(mode.state == .serving)
        var warming = initial; warming.providerStatus = "offline"; warming.models[0].registration = "none"; emit.yield(warming)
        await Self.until { mode.state == .loading }; #expect(mode.state == .loading); mode.close()
    }
    @Test("Background QoS pauses and resumes Darkbloom on battery/Low Power Mode even when Settings is closed")
    @MainActor
    func backgroundQoSPausesAndResumesWhileSettingsClosedAndHandlesDrain() async {
        final class FakeHostState: @unchecked Sendable {
            private let lock = NSLock()
            var condition = ServingHostCondition(onBattery: false, lowPowerMode: false, thermal: .nominal, hour: 14), daemonState = "running", jobRunning = true, stopCount = 0, startCount = 0
            func readCondition() -> ServingHostCondition { lock.withLock { condition } }
            func setCondition(_ c: ServingHostCondition) { lock.withLock { condition = c } }
            func setDaemon(state: String, jobRunning: Bool) { lock.withLock { self.daemonState = state; self.jobRunning = jobRunning } }
            func recordStop() { lock.withLock { stopCount += 1 } }
            func recordStart() { lock.withLock { startCount += 1 } }
            func snapshotAndSetup(model: DarkbloomSnapshot.Model) -> (DarkbloomSnapshot, DarkbloomSetup, Bool) {
                lock.withLock {
                    var m = model; m.serving = (daemonState == "running"); m.loaded = (daemonState == "running")
                    let snap = DarkbloomSnapshot(version: "0.10.19", linked: true, state: daemonState, providerStatus: daemonState == "running" ? "online" : nil, models: [m], operations: [], memory: .init(totalGb: 48, pinBudgetGb: 32), endpoint: daemonState == "running" ? .init(baseUrl: "http://127.0.0.1:8001/v1", authenticated: true) : nil)
                    let setup = DarkbloomSetup(job: .init(mode: .both, bind: "127.0.0.1:8001", models: [model.id], loaded: true, running: jobRunning, runsAtLoad: false))
                    return (snap, setup, jobRunning || daemonState == "running" || daemonState == "draining")
                }
            }
            func counts() -> (stops: Int, starts: Int) { lock.withLock { (stopCount, startCount) } }
        }
        let host = FakeHostState()
        let model = DarkbloomSnapshot.Model(id: "ternary-bonsai-2-27b", displayName: "Bonsai 2 27B", sizeGb: 8.6, memoryGb: 10.0, downloaded: true, serving: true, loaded: true, eligible: true, network: true, registration: "routable")
        let (events, emit) = AsyncThrowingStream.makeStream(of: DarkbloomSnapshot.self); defer { emit.finish() }
        let (signals, signal) = AsyncStream.makeStream(of: Void.self, bufferingPolicy: .bufferingNewest(1)); defer { signal.finish() }
        let client = DarkbloomControlClient(
            state: { () async throws(DarkbloomError) in host.snapshotAndSetup(model: model).0 }, cloud: { () async throws(DarkbloomError) in DarkbloomCloudEarnings(linked: true) },
            endpointKey: { () async throws(DarkbloomError) in nil },
            act: { action throws(DarkbloomError) in
                if case .stop = action { host.recordStop(); host.setDaemon(state: "draining", jobRunning: true); return DarkbloomSnapshot.Operation(id: "op-stop", action: "stop", state: "running") }
                return DarkbloomSnapshot.Operation(id: "op-other", action: "noop", state: "succeeded")
            }, events: { events })
        let mode = DarkbloomMode(parts: Self.makeParts(
            client: client, snapshot: { host.snapshotAndSetup(model: model).0 }, isDaemonAlive: { host.snapshotAndSetup(model: model).2 },
            run: { _, args, _ throws(DarkbloomFailure) in if args.first == "start" { host.recordStart(); host.setDaemon(state: "running", jobRunning: true) } },
            readSetup: { _ in host.snapshotAndSetup(model: model).1 }, qosPolicy: { .default }, hostCondition: { host.readCondition() }, reconnectDelay: .milliseconds(30)))
        defer { mode.stopBackgroundQoSMonitoring() }
        mode.open(); await Self.until { mode.connected && mode.alsoServe && mode.isOn }
        mode.startBackgroundQoSMonitoring(signals: signals); mode.close()
        host.setCondition(ServingHostCondition(onBattery: true, lowPowerMode: false, thermal: .nominal, hour: 14)); signal.yield(())
        await Self.until { mode.pausedByQoS && host.counts().stops == 1 }; #expect(mode.qosDecision == .pause(reason: .onBattery))
        host.setCondition(ServingHostCondition(onBattery: false, lowPowerMode: false, thermal: .nominal, hour: 14)); signal.yield(())
        try? await Task.sleep(for: .milliseconds(20)); #expect(mode.pausedByQoS == true); #expect(host.counts().starts == 0)
        host.setDaemon(state: "stopped", jobRunning: false)
        await Self.until { !mode.pausedByQoS && host.counts().starts == 1 }; #expect(mode.qosDecision == .allow)
        host.setCondition(ServingHostCondition(onBattery: false, lowPowerMode: true, thermal: .nominal, hour: 14)); signal.yield(())
        await Self.until { mode.pausedByQoS && host.counts().stops == 2 }; #expect(mode.qosDecision == .pause(reason: .lowPowerMode))
        host.setDaemon(state: "stopped", jobRunning: false)
        host.setCondition(ServingHostCondition(onBattery: false, lowPowerMode: false, thermal: .nominal, hour: 14)); signal.yield(())
        await Self.until { !mode.pausedByQoS && host.counts().starts == 2 }
    }
    @Test("Background QoS does zero control API or binary probes when Darkbloom is not alive")
    @MainActor
    func backgroundQoSDoesZeroControlCallsWhenDaemonIsNotAlive() async {
        final class Counter: @unchecked Sendable {
            private let lock = NSLock(); var findCalls = 0, stateCalls = 0
            func incFind() { lock.withLock { findCalls += 1 } }; func incState() { lock.withLock { stateCalls += 1 } }
            func read() -> (find: Int, state: Int) { lock.withLock { (findCalls, stateCalls) } }
        }
        let counter = Counter()
        let (signals, signal) = AsyncStream.makeStream(of: Void.self, bufferingPolicy: .bufferingNewest(1)); defer { signal.finish() }
        let client = DarkbloomControlClient(
            state: { () async throws(DarkbloomError) in counter.incState(); throw .unreachable },
            cloud: { () async throws(DarkbloomError) in DarkbloomCloudEarnings(linked: false) }, endpointKey: { () async throws(DarkbloomError) in nil },
            act: { _ throws(DarkbloomError) in DarkbloomSnapshot.Operation(id: "noop", action: "noop", state: "succeeded") }, events: { AsyncThrowingStream { $0.finish() } })
        let dummy = DarkbloomSnapshot(version: "0.10.19", linked: false, state: "stopped", models: [], operations: [], memory: .init(totalGb: 48, pinBudgetGb: 32))
        let mode = DarkbloomMode(parts: Self.makeParts(
            client: client, snapshot: { dummy }, find: { () async throws(DarkbloomFailure) in counter.incFind(); return .missing },
            hostCondition: { ServingHostCondition(onBattery: true, thermal: .nominal, hour: 14) }))
        defer { mode.stopBackgroundQoSMonitoring() }
        mode.startBackgroundQoSMonitoring(signals: signals); signal.yield(()); signal.yield(())
        await Self.until { mode.qosDecision == .pause(reason: .onBattery) }
        #expect(mode.qosDecision == .pause(reason: .onBattery)); #expect(counter.read().find == 0); #expect(counter.read().state == 0)
    }
    @Test("Darkbloom.install fails closed instead of executing remote install.sh")
    func installFailsClosedWithoutRemoteShellExecution() async {
        do {
            try await Darkbloom.install { _ in }
            Issue.record("Darkbloom.install must fail closed instead of running remote shell scripts")
        } catch {
            #expect(error.words == "Manual install required")
            #expect(error.detail?.contains("Apple-signed") == true)
            #expect(error.detail?.contains("darkbloom.dev") == true)
        }
    }

    @Test("Decodes Darkbloom 0.10.25/0.10.26 state and release payloads including pair, autopilot, GPU memory, and activity.models")
    func decodesLatest01026ControlSnapshotAndRelease() throws {
        let stateJSON = Data(#"""
        {
          "protocol": 1,
          "version": "0.10.26",
          "linked": true,
          "state": "running",
          "provider_status": "online",
          "readiness": "Provider connected",
          "capabilities": ["account-signin", "account-signout", "request-history", "autopilot"],
          "pair": {"model": "glm-5.3-flash", "state": "serving", "leads": true},
          "autopilot": {"configured": true, "enabled": true, "paused": false, "selected": ["gemma-4-26b-qat-4bit"], "pinned": ["gemma-4-26b-qat-4bit"], "phase": "active"},
          "models": [
            {"id": "qwen4-35b-a3b", "display_name": "Qwen4 35B A3B", "size_gb": 22.0, "memory_gb": 24.5, "downloaded": false, "serving": false, "loaded": false, "eligible": false, "network": true, "registration": null, "reason": "Needs 96 GB of unified memory", "family": "qwen4"}
          ],
          "operations": [],
          "memory": {"total_gb": 48, "pin_budget_gb": 36.7, "active_gb": 11.2, "cache_gb": 2.4, "free_for_load_gb": 23.1, "max_model_slots": 3},
          "activity": {
            "started_at": 1797300000,
            "requests": "18",
            "prompt_tokens": "42000",
            "cached_input_tokens": "19500",
            "reasoning_tokens": "3100",
            "processed_output_tokens": "8400",
            "sampled_at": 1797305454.5,
            "models": [
              {"model": "gemma-4-26b-qat-4bit", "state": "running", "running": 2, "waiting": 1}
            ]
          },
          "settings": {"name": "studio-m5", "auto_update": true, "idle_minutes": 60, "startup_preload": true}
        }
        """#.utf8)
        let snap = try JSONDecoder.darkbloom.decode(DarkbloomSnapshot.self, from: stateJSON)
        #expect(snap.version == "0.10.26")
        #expect(snap.readiness == "Provider connected")
        #expect(snap.pair == DarkbloomSnapshot.Pair(model: "glm-5.3-flash", state: "serving", leads: true))
        #expect(snap.autopilot == DarkbloomSnapshot.Autopilot(enabled: true, paused: false, selected: ["gemma-4-26b-qat-4bit"], pinned: ["gemma-4-26b-qat-4bit"], phase: "active"))
        #expect(snap.memory.activeGb == 11.2)
        #expect(snap.activity?.cachedInputTokens == 19_500)
        #expect(snap.activity?.activeRequests == 2)
        #expect(snap.activity?.waitingRequests == 1)

        let relJSON = Data(#"{"version":"0.10.26","published_at":"2026-12-15T02:00:00Z","notes":"Gemma 4 & Qwen4 updates"}"#.utf8)
        let rel = try JSONDecoder.darkbloom.decode(DarkbloomRelease.self, from: relJSON)
        #expect(rel.version == "0.10.26")
        #expect(Darkbloom.isUpdateAvailable(installed: "0.10.25", latest: rel.version) == true)
        #expect(Darkbloom.isUpdateAvailable(installed: "0.10.26", latest: rel.version) == false)
        #expect(Darkbloom.isUpdateAvailable(installed: "0.10.27", latest: rel.version) == false)
        #expect(Darkbloom.isUpdateAvailable(installed: "0.10.25", latest: "v0.10.26") == false)
    }

    @Test("DarkbloomAction encodes 0.10.26 control actions and DarkbloomSetup.localConfig parses [local] TOML")
    func encodesModernActionsAndParsesLocalTomlConfig() throws {
        func jsonObject(_ action: DarkbloomAction) throws -> [String: Any] {
            try #require(JSONSerialization.jsonObject(with: action.body) as? [String: Any])
        }
        let sw = try jsonObject(.switchModels(["gemma-4-26b-qat-4bit"]))
        #expect(sw["action"] as? String == "switch")
        #expect(sw["models"] as? [String] == ["gemma-4-26b-qat-4bit"])
        #expect((sw["id"] as? String)?.isEmpty == false)

        #expect(try jsonObject(.update)["action"] as? String == "update")
        #expect(try jsonObject(.autopilotPause)["action"] as? String == "autopilot_pause")
        #expect(try jsonObject(.autopilotResume)["action"] as? String == "autopilot_resume")

        let toml = """
        [provider]
        auto_update = true
        me_first = false

        [local]
        me_first = false # keep serving while active
        me_first_idle_minutes = 7
        mode = 'both'
        route = 'this-mac' # local only
        """
        let cfg = DarkbloomSetup.localConfig(in: toml)
        #expect(cfg.meFirst == false)
        #expect(cfg.meFirstIdleMinutes == 7)
        #expect(cfg.route == "this-mac")
        #expect(DarkbloomSetup.route(in: toml) == "this-mac")
    }

    @Test("Hot model switch uses Desktop control switch action only when lease and model-size QoS match, otherwise falls back to start")
    @MainActor
    func hotSwitchUsesControlSwitchAction() async {
        final class Recorder: @unchecked Sendable {
            private let lock = NSLock()
            var actions: [DarkbloomAction] = []
            var runs: [[String]] = []
            var leaseRequests: [UInt64] = []
            func recordAction(_ a: DarkbloomAction) { lock.withLock { actions.append(a) } }
            func recordRun(_ args: [String]) { lock.withLock { runs.append(args) } }
            func recordLease(_ bytes: UInt64) -> UInt64 { lock.withLock { leaseRequests.append(bytes); return UInt64(leaseRequests.count) } }
            func read() -> (actions: [DarkbloomAction], runs: [[String]], leases: [UInt64]) { lock.withLock { (actions, runs, leaseRequests) } }
        }
        let rec = Recorder()
        let mLarge = DarkbloomSnapshot.Model(id: "m-large", displayName: "Large", sizeGb: 10, memoryGb: 12, downloaded: true, serving: true, loaded: true, eligible: true, network: true, registration: "routable")
        let mSmall = DarkbloomSnapshot.Model(id: "m-small", displayName: "Small", sizeGb: 6, memoryGb: 8, downloaded: true, serving: false, loaded: false, eligible: true, network: true, registration: nil)
        let mHuge = DarkbloomSnapshot.Model(id: "m-huge", displayName: "Huge", sizeGb: 18, memoryGb: 20, downloaded: true, serving: false, loaded: false, eligible: true, network: true, registration: nil)
        let snap = DarkbloomSnapshot(version: "0.10.25", linked: true, state: "running", providerStatus: "online", models: [mLarge, mSmall, mHuge], operations: [], memory: .init(totalGb: 48, pinBudgetGb: 32), endpoint: .init(baseUrl: "http://127.0.0.1:8001/v1", authenticated: true))
        let (events, emit) = AsyncThrowingStream.makeStream(of: DarkbloomSnapshot.self); defer { emit.finish() }
        let client = DarkbloomControlClient(
            state: { snap },
            cloud: { DarkbloomCloudEarnings(linked: true) },
            endpointKey: { nil },
            act: { a in rec.recordAction(a); return DarkbloomSnapshot.Operation(id: "op-sw", action: "switch", state: "running") },
            events: { events }
        )
        let setup = DarkbloomSetup(
            job: .init(mode: .both, bind: "127.0.0.1", models: ["m-large"], loaded: true, running: true, runsAtLoad: true, allowWhileInUse: false, meFirstIdleMinutes: 2),
            listens: "127.0.0.1", route: "this-mac"
        )
        var parts = Self.makeParts(
            client: client,
            snapshot: { snap },
            find: { .ready(Darkbloom.Found(binary: URL(filePath: "/tmp/darkbloom"), version: "0.10.25", flags: ["--local", "--me-first", "--route", "--bind", "--model"], control: client, snapshot: snap)) },
            isDaemonAlive: { true },
            run: { _, args, _ in rec.recordRun(args) },
            readSetup: { _ in setup }
        )
        parts.acquireWorkLease = { bytes in .success(rec.recordLease(bytes)) }
        let mode = DarkbloomMode(parts: parts)
        defer { mode.close() }
        mode.open()
        await Self.until { mode.connected && mode.state == .serving }

        // 1. Without a Cloak-held work lease (started outside Cloak), switchModel must fall back to start() for MemoryGovernor admission.
        mode.selectModel("m-large")
        mode.switchModel()
        await Self.until { rec.read().runs.count == 1 && rec.read().leases.count == 1 }
        #expect(rec.read().actions.isEmpty)

        // 2. With a 12 GB lease held and matching QoS, switching to a smaller 8 GB model takes the hot control switch fast path.
        mode.selectModel("m-small")
        mode.switchModel()
        await Self.until { rec.read().actions == [.switchModels(["m-small"])] }
        #expect(rec.read().runs.count == 1)

        // 3. Switching to a larger 20 GB model must fall back to start() so MemoryGovernor admits the larger lease.
        mode.selectModel("m-huge")
        mode.switchModel()
        await Self.until { rec.read().runs.count == 2 && rec.read().leases.count == 2 }
        #expect(rec.read().actions == [.switchModels(["m-small"])])
    }

    @Test("Security profile blocks clearnet release checks, runtime updates, and autopilot resume while allowing pause")
    @MainActor
    func securityProfileBlocksClearnetUpdateAndAutopilotResume() async {
        final class Counter: @unchecked Sendable {
            private let lock = NSLock()
            var releaseCalls = 0
            var actions: [DarkbloomAction] = []
            func incRelease() { lock.withLock { releaseCalls += 1 } }
            func record(_ a: DarkbloomAction) { lock.withLock { actions.append(a) } }
            func read() -> (releases: Int, actions: [DarkbloomAction]) { lock.withLock { (releaseCalls, actions) } }
        }
        let counter = Counter()
        let (events, emit) = AsyncThrowingStream.makeStream(of: DarkbloomSnapshot.self); defer { emit.finish() }
        let snap = DarkbloomSnapshot(
            version: "0.10.25", linked: true, state: "stopped", models: [], operations: [],
            memory: .init(totalGb: 48, pinBudgetGb: 32),
            autopilot: .init(enabled: true, paused: true, selected: [], pinned: [], phase: "paused")
        )
        let client = DarkbloomControlClient(
            state: { snap },
            cloud: { DarkbloomCloudEarnings(linked: true) },
            release: { counter.incRelease(); return DarkbloomRelease(version: "0.10.26") },
            endpointKey: { nil },
            act: { a in counter.record(a); return DarkbloomSnapshot.Operation(id: "op-1", action: "noop", state: "running") },
            events: { events }
        )
        let mode = DarkbloomMode(parts: Self.makeParts(
            client: client,
            snapshot: { snap },
            find: { .ready(Darkbloom.Found(binary: URL(filePath: "/tmp/darkbloom"), version: "0.10.25", flags: ["--local", "--me-first", "--route", "--bind", "--model"], control: client, snapshot: snap)) }
        ))
        defer { mode.close() }
        mode.enforceSecurityProfile(allowsNetworkServing: false)
        mode.open()
        await Self.until { mode.connected }
        mode.checkForUpdate(force: true)
        mode.updateRuntime()
        mode.setAutopilotPaused(false)
        try? await Task.sleep(for: .milliseconds(50))
        #expect(counter.read().releases == 0)
        #expect(counter.read().actions.isEmpty)
        #expect(mode.latestRelease == nil)

        // Pausing Autopilot remains permitted even under strict profile.
        mode.setAutopilotPaused(true)
        await Self.until { counter.read().actions == [.autopilotPause] }
        #expect(counter.read().releases == 0)
    }

    @Test("Recovery re-verifies signature before running desktop ensure and preserves outdated state on version jump")
    @MainActor
    func recoveryReverifiesBeforeEnsureAndPreservesOutdated() async {
        final class Gate: @unchecked Sendable {
            private let lock = NSLock()
            var mode = "ready"
            var runCalls: [[String]] = []
            func setMode(_ m: String) { lock.withLock { mode = m } }
            func currentMode() -> String { lock.withLock { mode } }
            func recordRun(_ args: [String]) { lock.withLock { runCalls.append(args) } }
            func runs() -> [[String]] { lock.withLock { runCalls } }
        }
        let gate = Gate()
        let (events, emit) = AsyncThrowingStream.makeStream(of: DarkbloomSnapshot.self); defer { emit.finish() }
        let snap25 = DarkbloomSnapshot(version: "0.10.25", linked: false, state: "stopped", models: [], operations: [], memory: .init(totalGb: 48, pinBudgetGb: 32))
        let client = DarkbloomControlClient(
            state: { snap25 },
            cloud: { DarkbloomCloudEarnings(linked: false) },
            endpointKey: { nil },
            act: { _ in DarkbloomSnapshot.Operation(id: "noop", action: "noop", state: "succeeded") },
            events: { events }
        )
        let mode = DarkbloomMode(parts: Self.makeParts(
            client: client,
            snapshot: { snap25 },
            find: { () async throws(DarkbloomFailure) in
                switch gate.currentMode() {
                case "tampered": throw DarkbloomFailure("Signature check failed", detail: "Tampered binary")
                case "outdated": return .outdated(version: "0.10.12")
                default:
                    return .ready(Darkbloom.Found(binary: URL(filePath: "/tmp/darkbloom"), version: "0.10.25", flags: ["--local", "--me-first", "--route", "--bind", "--model"], control: client, snapshot: snap25))
                }
            },
            isDaemonAlive: { true },
            run: { _, args, _ in gate.recordRun(args) }
        ))
        defer { mode.close() }
        mode.open()
        await Self.until { mode.connected }

        // If binary on disk is now outdated on a version mismatch, preserve .needsUpdate instead of overwriting with .offline.
        gate.setMode("outdated")
        var snapMismatch = snap25; snapMismatch.version = "0.10.12"
        emit.yield(snapMismatch)
        await Self.until { mode.state == .needsUpdate(version: "0.10.12") }
        #expect(gate.runs().isEmpty)
    }

    @Test("Checks release updates, dispatches update action, and auto-reverifies when Darkbloom bumps version")
    @MainActor
    func releaseUpdateAndAutoReverifyAcrossVersionBump() async {
        final class RuntimeBox: @unchecked Sendable {
            private let lock = NSLock()
            var version = "0.10.25"
            var findCalls = 0
            var failSignature = false
            var actions: [DarkbloomAction] = []
            func setVersion(_ v: String) { lock.withLock { version = v } }
            func setFailSignature(_ v: Bool) { lock.withLock { failSignature = v } }
            func recordFind() -> (String, Bool) { lock.withLock { findCalls += 1; return (version, failSignature) } }
            func recordAction(_ a: DarkbloomAction) { lock.withLock { actions.append(a) } }
            func snapshot() -> (findCalls: Int, actions: [DarkbloomAction]) { lock.withLock { (findCalls, actions) } }
        }
        let box = RuntimeBox()
        let (events1, emit1) = AsyncThrowingStream.makeStream(of: DarkbloomSnapshot.self); defer { emit1.finish() }
        let (events2, emit2) = AsyncThrowingStream.makeStream(of: DarkbloomSnapshot.self); defer { emit2.finish() }
        let model = DarkbloomSnapshot.Model(id: "gemma-4-26b-qat-4bit", displayName: "Gemma 4", sizeGb: 14, memoryGb: 16, downloaded: true, serving: false, loaded: false, eligible: true, network: true)
        let snap25 = DarkbloomSnapshot(version: "0.10.25", linked: true, state: "stopped", models: [model], operations: [], memory: .init(totalGb: 48, pinBudgetGb: 32))
        let snap26 = DarkbloomSnapshot(
            version: "0.10.26", linked: true, state: "running", providerStatus: "online",
            models: [model], operations: [], memory: .init(totalGb: 48, pinBudgetGb: 32),
            pair: .init(model: "glm-5.3-flash", state: "serving", leads: true),
            autopilot: .init(enabled: true, paused: false, selected: ["gemma-4-26b-qat-4bit"], pinned: [], phase: "active")
        )
        let client25 = DarkbloomControlClient(
            state: { snap25 },
            cloud: { DarkbloomCloudEarnings(linked: true) },
            release: { DarkbloomRelease(version: "0.10.26", notes: "New release") },
            endpointKey: { nil },
            act: { a in box.recordAction(a); return DarkbloomSnapshot.Operation(id: "op-up", action: "update", state: "running") },
            events: { events1 }
        )
        let client26 = DarkbloomControlClient(
            state: { snap26 },
            cloud: { DarkbloomCloudEarnings(linked: true) },
            release: { DarkbloomRelease(version: "0.10.26", notes: "New release") },
            endpointKey: { nil },
            act: { a in box.recordAction(a); return DarkbloomSnapshot.Operation(id: "op-ap", action: "autopilot_pause", state: "running") },
            events: { events2 }
        )
        let mode = DarkbloomMode(parts: Self.makeParts(
            client: client25,
            snapshot: { snap25 },
            find: { () async throws(DarkbloomFailure) in
                let (v, fail) = box.recordFind()
                if fail { throw DarkbloomFailure("Signature check failed", detail: "Untrusted binary") }
                let is26 = (v == "0.10.26")
                return .ready(Darkbloom.Found(
                    binary: URL(filePath: "/tmp/darkbloom"),
                    version: v,
                    flags: ["--local", "--me-first", "--route", "--bind", "--model"],
                    control: is26 ? client26 : client25,
                    snapshot: is26 ? snap26 : snap25
                ))
            }
        ))
        defer { mode.close() }
        mode.open()
        await Self.until { mode.connected && mode.updateAvailableVersion == "0.10.26" }
        #expect(mode.version == "0.10.25")
        #expect(mode.updateAvailableVersion == "0.10.26")

        mode.updateRuntime()
        await Self.until { box.snapshot().actions.contains(.update) }

        // Simulate replaced binary on disk and SSE emitting the new 0.10.26 version
        box.setVersion("0.10.26")
        emit1.yield(snap26)
        await Self.until { mode.version == "0.10.26" && mode.state == .serving }
        #expect(mode.connected == true)
        #expect(mode.updateAvailableVersion == nil)
        #expect(mode.pairSummary == "Serving · glm-5.3-flash · Leader")
        #expect(box.snapshot().findCalls >= 2)

        mode.setAutopilotPaused(true)
        await Self.until { box.snapshot().actions.contains(.autopilotPause) }

        // Tampered binary on a later version jump must be strictly refused (never accepted)
        box.setFailSignature(true)
        var snap27 = snap26; snap27.version = "0.10.27"
        emit2.yield(snap27)
        await Self.until {
            if case .failed(let f) = mode.state { return f.words == "Signature check failed" }
            return false
        }
        #expect(mode.connected == false)
    }

    private static func until(_ condition: @MainActor () async -> Bool) async {
        for _ in 0..<200 { if await condition() { return }; try? await Task.sleep(for: .milliseconds(10)) }
    }
}
