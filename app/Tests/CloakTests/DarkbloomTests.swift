import CloakChat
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
                case .autopilot: DarkbloomSnapshot.Operation(id: "op-ap", action: "autopilot", state: "running")
                case .autopilotPin: DarkbloomSnapshot.Operation(id: "op-ap-pin", action: "autopilot_pin", state: "running")
                case .autopilotUnpin: DarkbloomSnapshot.Operation(id: "op-ap-unpin", action: "autopilot_unpin", state: "running")
                case .autopilotDisable: DarkbloomSnapshot.Operation(id: "op-ap-disable", action: "autopilot_disable", state: "running")
                case .autopilotModels: DarkbloomSnapshot.Operation(id: "op-ap-models", action: "autopilot_models", state: "running")
                case .settings: DarkbloomSnapshot.Operation(id: "op-settings", action: "settings", state: "running")
                case .cooling: DarkbloomSnapshot.Operation(id: "op-cooling", action: "cooling", state: "running")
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

    @Test("Decodes hardware, network by_chip, insights, request history, cooling, and snake_case action payloads")
    func sprintContractsAndSnakeCaseActionPayloads() throws {
        let hwJSON = Data(#"{"protocol":1,"topology":{"chip":"Apple M4 Max","model":"Mac16,5","cpu":{"tiers":[{"level":0,"name":"P","kind":"performance","cores":12}],"clusters":[{"id":0,"kind":"performance","cpus":[0,1]}]},"gpu":{"cores":40,"groups":[20,20],"max_mhz":1578},"ane":{"present":true},"memory":{"total_gb":128,"peak_bandwidth_gbps":546}},"sample":{"sampled_at":1795742000,"interval_ms":1000,"cpu":{"load":[0.2,0.5]},"gpu":{"utilization":0.68,"frequency_mhz":1398,"power_w":31.4,"provider_share":0.61,"memory_in_use_gb":22.5},"ane":{"active":0.1,"bandwidth_gbps":1.2,"power_w":0.4},"memory":{"used_gb":48.2,"wired_gb":24.0,"pressure":"normal","bandwidth_gbps":310.5},"thermal":{"state":"nominal"},"provider":{"running":true}}}"#.utf8)
        let hw = try JSONDecoder.darkbloom.decode(DarkbloomHardware.self, from: hwJSON)
        #expect(hw.topology.chip == "Apple M4 Max")
        #expect(hw.topology.gpu.cores == 40)
        #expect(hw.sample?.gpu.providerShare == 0.61)

        let netJSON = Data(#"{"total_tokens":"1807771542332","total_requests":"4820000","total_macs":1420,"model_earnings":{"window":"7d","by_chip_window":"24h","models":[{"id":"qwen3-30b","earnings_micro_usd":"82000000","by_chip":[{"chip":"Apple M4 Max","machines":24,"median_micro_usd_per_machine_day":"5200000"}]},{"id":"gemma4-26b","earnings_micro_usd":"45000000","by_chip":[{"chip":"Apple M4 Max","machines":18,"median_micro_usd_per_machine_day":"1800000"}]}]}}"#.utf8)
        let net = try JSONDecoder.darkbloom.decode(DarkbloomNetwork.self, from: netJSON)
        #expect(net.totalTokens == 1_807_771_542_332)
        #expect(net.chipEarning(for: "qwen3-30b", chip: "Apple M4 Max")?.medianMicroUsdPerMachineDay == 5_200_000)

        let insightsJSON = Data(#"{"window":"7d","history_complete":true,"days":[{"id":"2026-12-14","work_micro_usd":"420000","base_reward_micro_usd":"80000","jobs":"12","prompt_tokens":"15000","completion_tokens":"4500","complete":true,"available":true}],"totals":{"work_micro_usd":"420000","base_reward_micro_usd":"80000","jobs":"12","prompt_tokens":"15000","completion_tokens":"4500"}}"#.utf8)
        let insights = try JSONDecoder.darkbloom.decode(DarkbloomInsights.self, from: insightsJSON)
        #expect(insights.days.count == 1)
        #expect(insights.days.first?.totalMicroUsd == 500_000)
        #expect(insights.totals?.totalMicroUsd == 500_000)

        let histJSON = Data(#"{"observed_at":1795742010,"records":[{"id":"r1","model":"qwen3-30b","outcome":"settled","started_at":1795741000,"input_tokens":"1200","output_tokens":"480","duration_ms":"1420","earnings_micro_usd":"18500"}]}"#.utf8)
        let hist = try JSONDecoder.darkbloom.decode(DarkbloomRequestHistory.self, from: histJSON)
        #expect(hist.records.count == 1 && hist.records[0].earningsMicroUsd == 18_500)

        let coolJSON = Data(#"{"supported":true,"enabled":false,"control_available":true,"mode":"automatic","temperature":68.15,"fans":[{"name":"Exhaust","rpm":1850,"max_rpm":5777}]}"#.utf8)
        let cool = try JSONDecoder.darkbloom.decode(DarkbloomCooling.self, from: coolJSON)
        #expect(cool.supported && cool.controlAvailable == true && cool.fans.count == 1)

        // Verify exact snake_case keys required by upstream DesktopAction for settings & cooling
        let sched = DarkbloomSchedule(enabled: true, windows: [.init(days: ["mon", "tue"], start: "22:00", end: "07:00")])
        let settingsPayload = try JSONSerialization.jsonObject(with: DarkbloomAction.settings(revision: "rev-9", name: "Studio", idleMinutes: 30, autoUpdate: true, schedule: sched, startupPreload: false).body) as? [String: Any]
        #expect(settingsPayload?["action"] as? String == "settings")
        #expect(settingsPayload?["revision"] as? String == "rev-9")
        #expect(settingsPayload?["idle_minutes"] as? Int == 30)
        #expect(settingsPayload?["auto_update"] as? Bool == true)
        #expect(settingsPayload?["startup_preload"] as? Bool == false)
        #expect(settingsPayload?["idleMinutes"] == nil)

        let coolingPayload = try JSONSerialization.jsonObject(with: DarkbloomAction.cooling(enabled: true, speed: 75, temperature: 60).body) as? [String: Any]
        #expect(coolingPayload?["action"] as? String == "cooling")
        #expect(coolingPayload?["enabled"] as? Bool == true)
        #expect(coolingPayload?["speed"] as? Int == 75)
        #expect(coolingPayload?["temperature"] as? Int == 60)
    }

    @Test("DarkbloomInstaller validates exact CDN hosts, SHA-256 hex, verbose tar listings, and symlink containment")
    func installerValidationGuards() throws {
        #expect(DarkbloomInstaller.isAllowedDownloadURL(URL(string: "https://api.darkbloom.dev/releases/darkbloom.tar.gz")!))
        #expect(DarkbloomInstaller.isAllowedDownloadURL(URL(string: "https://pub-3d1cb668259340eeb2276e1d375c846d.r2.dev/releases/v0.10.26.tar.gz")!))
        #expect(DarkbloomInstaller.isAllowedDownloadURL(URL(string: "https://objects.githubusercontent.com/file.tar.gz")!))
        #expect(!DarkbloomInstaller.isAllowedDownloadURL(URL(string: "https://attacker-bucket.r2.dev/darkbloom.tar.gz")!))
        #expect(!DarkbloomInstaller.isAllowedDownloadURL(URL(string: "http://api.darkbloom.dev/releases/darkbloom.tar.gz")!))
        #expect(!DarkbloomInstaller.isAllowedDownloadURL(URL(string: "https://evil.example.com/darkbloom.tar.gz")!))
        #expect(!DarkbloomInstaller.isAllowedDownloadURL(URL(string: "https://user:pass@api.darkbloom.dev/darkbloom.tar.gz")!))

        #expect(DarkbloomInstaller.isValidSHA256Hex(String(repeating: "a", count: 64)))
        #expect(!DarkbloomInstaller.isValidSHA256Hex("short"))
        #expect(!DarkbloomInstaller.isValidSHA256Hex(String(repeating: "z", count: 64)))

        #expect(DarkbloomInstaller.isSafeArchiveMember("Darkbloom.app/Contents/MacOS/darkbloom"))
        #expect(!DarkbloomInstaller.isSafeArchiveMember("/etc/passwd"))
        #expect(!DarkbloomInstaller.isSafeArchiveMember("Darkbloom.app/../../../evil"))
        #expect(!DarkbloomInstaller.isSafeArchiveMember("   "))

        #expect(DarkbloomInstaller.isSafeVerboseTarLine("-rwxr-xr-x  0 root   wheel   1234 Dec 14 12:00 Darkbloom.app/Contents/MacOS/darkbloom"))
        #expect(DarkbloomInstaller.isSafeVerboseTarLine("lrwxr-xr-x  0 root   wheel      0 Dec 14 12:00 Darkbloom.app/Contents/Frameworks/Foo.framework/Current -> Versions/A"))
        #expect(!DarkbloomInstaller.isSafeVerboseTarLine("lrwxr-xr-x  0 root   wheel      0 Dec 14 12:00 Darkbloom.app/Contents/MacOS/evil -> /etc/passwd"))
        #expect(!DarkbloomInstaller.isSafeVerboseTarLine("lrwxr-xr-x  0 root   wheel      0 Dec 14 12:00 Darkbloom.app/Contents/MacOS/evil -> ../../../../tmp/pwn"))
        #expect(!DarkbloomInstaller.isSafeVerboseTarLine("crw-r--r--  0 root   wheel    0,0 Dec 14 12:00 Darkbloom.app/devnull"))
        #expect(!DarkbloomInstaller.isSafeVerboseTarLine("Command failed: tar error"))

        // Verify symlink containment walk catches escaping symlinks inside extracted Darkbloom.app
        let tmp = FileManager.default.temporaryDirectory.appending(path: "db-installer-test-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: tmp) }
        let appDir = tmp.appending(path: "Darkbloom.app/Contents/MacOS", directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: appDir, withIntermediateDirectories: true)
        FileManager.default.createFile(atPath: appDir.appending(path: "darkbloom").path, contents: Data("ok".utf8))
        try DarkbloomInstaller.verifyExtractedTreeContained(stagedApp: tmp.appending(path: "Darkbloom.app"))
        try FileManager.default.createSymbolicLink(atPath: appDir.appending(path: "darkbloom-enclave").path, withDestinationPath: "/etc/hosts")
        var caughtEscape = false
        do {
            try DarkbloomInstaller.verifyExtractedTreeContained(stagedApp: tmp.appending(path: "Darkbloom.app"))
        } catch {
            caughtEscape = true
        }
        #expect(caughtEscape)
    }

    @Test("Ranks models by real by_chip earnings, streams 1 Hz hardware, and enforces clearnet gating across Sprints 1-3")
    @MainActor
    func byChipRankingAutopilotCoolingAndClearnetGating() async {
        final class Spy: @unchecked Sendable {
            private let lock = NSLock()
            var actions: [DarkbloomAction] = []
            var networkCalls = 0
            var insightsCalls = 0
            var cloudCalls = 0
            var coolingCalls = 0
            var historyCalls = 0

            func record(_ a: DarkbloomAction) {
                lock.withLock { actions.append(a) }
            }
            func incNet() {
                lock.withLock { networkCalls += 1 }
            }
            func incIns() {
                lock.withLock { insightsCalls += 1 }
            }
            func incCloud() {
                lock.withLock { cloudCalls += 1 }
            }
            func incCool() {
                lock.withLock { coolingCalls += 1 }
            }
            func incHist() {
                lock.withLock { historyCalls += 1 }
            }
            func state() -> (actions: [DarkbloomAction], net: Int, ins: Int, cloud: Int, cool: Int, hist: Int) {
                lock.withLock { (actions, networkCalls, insightsCalls, cloudCalls, coolingCalls, historyCalls) }
            }
        }
        let spy = Spy()
        let (events, emit) = AsyncThrowingStream.makeStream(of: DarkbloomSnapshot.self)
        defer { emit.finish() }
        let (hwEvents, emitHW) = AsyncThrowingStream.makeStream(of: DarkbloomHardware.Sample.self)
        defer { emitHW.finish() }

        let mLow = DarkbloomSnapshot.Model(id: "m-low-chip", displayName: "Low Chip", sizeGb: 10, memoryGb: 12, downloaded: true, eligible: true, network: true)
        let mHigh = DarkbloomSnapshot.Model(id: "m-high-chip", displayName: "High Chip", sizeGb: 8, memoryGb: 10, downloaded: true, eligible: true, network: true)
        let mRemote = DarkbloomSnapshot.Model(id: "m-not-downloaded", displayName: "Remote Model", sizeGb: 6, memoryGb: 8, downloaded: false, eligible: true, network: true)
        let snap = DarkbloomSnapshot(
            version: "0.10.25", linked: true, state: "running", providerStatus: "online",
            models: [mLow, mHigh, mRemote], operations: [], memory: .init(totalGb: 48, pinBudgetGb: 36),
            machine: .init(id: "mac-1", name: "Studio", chip: "Apple M4 Max"),
            settings: .init(revision: "rev-42", name: "Studio", autoUpdate: true, idleMinutes: 60),
            autopilot: .init(enabled: true, paused: false, selected: ["m-high-chip"], pinned: [])
        )
        let hw = DarkbloomHardware(
            topology: .init(chip: "Apple M4 Max", gpu: .init(cores: 40, maxMhz: 1578), memory: .init(totalGb: 128, peakBandwidthGbps: 546)),
            sample: .init(gpu: .init(utilization: 0.55, powerW: 22.0))
        )
        let net = DarkbloomNetwork(modelEarnings: .init(models: [
            .init(id: "m-low-chip", byChip: [.init(chip: "Apple M4 Max", machines: 10, medianMicroUsdPerMachineDay: 500_000)]),
            .init(id: "m-high-chip", byChip: [.init(chip: "Apple M4 Max", machines: 10, medianMicroUsdPerMachineDay: 4_500_000)]),
        ]))
        let ins = DarkbloomInsights(window: "7d", days: [.init(id: "2026-12-14", workMicroUsd: 900_000, jobs: 4)])
        let hist = DarkbloomRequestHistory(records: [.init(id: "r1", model: "m-high-chip", outcome: "settled", inputTokens: 100, outputTokens: 50)])
        let cool = DarkbloomCooling(supported: true, enabled: false, controlAvailable: true, mode: "automatic", temperature: 62.5)

        let client = DarkbloomControlClient(
            state: { snap },
            cloud: {
                spy.incCloud()
                return DarkbloomCloudEarnings(linked: true, balanceMicroUsd: 1_500_000)
            },
            hardware: { hw },
            hardwareEvents: { hwEvents },
            network: {
                spy.incNet()
                return net
            },
            insights: { _ in
                spy.incIns()
                return ins
            },
            requestHistory: {
                spy.incHist()
                return hist
            },
            cooling: {
                spy.incCool()
                return cool
            },
            endpointKey: { nil },
            act: { a in
                spy.record(a)
                return DarkbloomSnapshot.Operation(id: "op-1", action: "ok", state: "running")
            },
            events: { events }
        )
        let mode = DarkbloomMode(parts: Self.makeParts(client: client, snapshot: { snap }))
        defer { mode.close() }
        mode.open()
        await Self.until { mode.connected }

        // 1. Hardware 1 Hz telemetry stream + live sample update
        mode.setHardwareTelemetryActive(true)
        await Self.until { mode.hardwareTopology?.chip == "Apple M4 Max" && mode.hardwareSample?.gpu.utilization == 0.55 }
        emitHW.yield(.init(gpu: .init(utilization: 0.82, powerW: 41.2)))
        await Self.until { mode.hardwareSample?.gpu.utilization == 0.82 }

        // 2. Network by_chip ranking puts m-high-chip ahead of m-low-chip even though m-low-chip is larger
        mode.refreshNetwork(force: true)
        await Self.until { mode.isRankedByChipEarnings }
        #expect(mode.eligibleModels.first?.id == "m-high-chip")

        // 3. Insights, request history, cooling, pin/unpin, cooling action, and native settings
        mode.refreshInsights(force: true)
        mode.refreshRequestHistory(force: true)
        mode.refreshCooling(force: true)
        await Self.until { mode.insights?.days.count == 1 && mode.requestHistory?.records.count == 1 && mode.cooling?.temperature == 62.5 }

        mode.toggleAutopilotPin("m-high-chip")
        mode.applyCooling(enabled: true, speed: 120, temperature: 10)
        mode.applyNativeSettings(idleMinutes: 30, autoUpdate: false)
        await Self.until { spy.state().actions.count >= 3 }
        let recorded = spy.state().actions
        #expect(recorded.contains(.autopilotPin(["m-high-chip"])))
        #expect(recorded.contains(.cooling(enabled: true, speed: 90, temperature: 40)))
        let matchedSettings = recorded.contains { action in
            if case .settings(let rev, _, let idle, let autoUp, _, _) = action {
                return rev == "rev-42" && idle == 30 && !autoUp
            }
            return false
        }
        #expect(matchedSettings)

        // 4. Clearnet gating under LocalOnly / Offline pauses active Autopilot, clears caches, and blocks clearnet actions
        mode.enforceSecurityProfile(allowsNetworkServing: false)
        await Self.until { spy.state().actions.contains(.autopilotPause) }
        #expect(mode.network == nil)
        #expect(mode.insights == nil)
        #expect(mode.cloudEarnings == nil)
        let before = spy.state()
        mode.refreshNetwork(force: true)
        mode.refreshInsights(force: true)
        mode.refreshEarnings(force: true)
        mode.signInAccount()
        mode.downloadModel("m-not-downloaded")
        mode.toggleAutopilotPin("m-not-downloaded")
        mode.refreshAutopilotModels()
        mode.enrollAutopilot(models: ["m-high-chip"])
        try? await Task.sleep(for: .milliseconds(50))
        let afterBlocked = spy.state()
        #expect(afterBlocked.net == before.net)
        #expect(afterBlocked.ins == before.ins)
        #expect(afterBlocked.cloud == before.cloud)
        #expect(afterBlocked.actions.count == before.actions.count)
        // Pinning an already-downloaded local model and local cooling/history still work offline
        mode.toggleAutopilotPin("m-high-chip")
        mode.refreshCooling(force: true)
        mode.refreshRequestHistory(force: true)
        await Self.until { spy.state().cool > before.cool && spy.state().hist > before.hist && spy.state().actions.count > before.actions.count }
    }

    @Test("Lazy init with networkServingAllowed=false blocks clearnet calls and false->true refreshes automatically")
    @MainActor
    func lazyInitSecurityProfileBlocksClearnetAndReEnableRecovers() async {
        final class Counter: @unchecked Sendable {
            private let lock = NSLock()
            var pricing = 0
            var cloud = 0
            var network = 0
            var release = 0
            func incPricing() { lock.withLock { pricing += 1 } }
            func incCloud() { lock.withLock { cloud += 1 } }
            func incNetwork() { lock.withLock { network += 1 } }
            func incRelease() { lock.withLock { release += 1 } }
            func counts() -> (pricing: Int, cloud: Int, network: Int, release: Int) {
                lock.withLock { (pricing, cloud, network, release) }
            }
        }
        let counter = Counter()
        let (events, emit) = AsyncThrowingStream.makeStream(of: DarkbloomSnapshot.self)
        defer { emit.finish() }
        let snap = DarkbloomSnapshot(
            version: "0.10.26",
            linked: true,
            state: "stopped",
            models: [],
            operations: [],
            memory: .init(totalGb: 48, pinBudgetGb: 32)
        )
        let client = DarkbloomControlClient(
            state: { snap },
            cloud: {
                counter.incCloud()
                return DarkbloomCloudEarnings(linked: true, balanceMicroUsd: 500_000)
            },
            release: {
                counter.incRelease()
                return DarkbloomRelease(version: "0.10.27")
            },
            network: {
                counter.incNetwork()
                return DarkbloomNetwork(totalMacs: 42)
            },
            endpointKey: { nil },
            act: { _ in DarkbloomSnapshot.Operation(id: "op-1", action: "noop", state: "succeeded") },
            events: { events }
        )
        var parts = Self.makeParts(
            client: client,
            snapshot: { snap },
            find: { .ready(Darkbloom.Found(binary: URL(filePath: "/tmp/darkbloom"), version: "0.10.26", flags: ["--local", "--me-first", "--route", "--bind", "--model"], control: client, snapshot: snap)) }
        )
        parts.fetchPricing = {
            counter.incPricing()
            return DarkbloomPricing(prices: [])
        }
        let mode = DarkbloomMode(parts: parts, initialNetworkServingAllowed: false)
        defer { mode.close() }
        mode.open()
        await Self.until { mode.connected }
        try? await Task.sleep(for: .milliseconds(50))
        let blockedCounts = counter.counts()
        #expect(blockedCounts.pricing == 0)
        #expect(blockedCounts.cloud == 0)
        #expect(blockedCounts.network == 0)
        #expect(blockedCounts.release == 0)

        mode.enforceSecurityProfile(allowsNetworkServing: true)
        await Self.until {
            let c = counter.counts()
            return c.pricing >= 1 && c.cloud >= 1 && c.network >= 1 && c.release >= 1
        }
        let recoveredCounts = counter.counts()
        #expect(recoveredCounts.pricing >= 1)
        #expect(recoveredCounts.cloud >= 1)
        #expect(recoveredCounts.network >= 1)
        #expect(recoveredCounts.release >= 1)
    }

    @Test("Account sign-in never spoofs Earn servingMode, supports direct linkAccount, and cancelSignIn cancels both ops")
    @MainActor
    func accountSignInServingModeLinkAndCancel() async {
        final class ActionSpy: @unchecked Sendable {
            private let lock = NSLock()
            var actions: [DarkbloomAction] = []
            func record(_ a: DarkbloomAction) { lock.withLock { actions.append(a) } }
            func all() -> [DarkbloomAction] { lock.withLock { actions } }
        }
        let spy = ActionSpy()
        let (events, emit) = AsyncThrowingStream.makeStream(of: DarkbloomSnapshot.self)
        defer { emit.finish() }
        let model = DarkbloomSnapshot.Model(id: "qwen3-8b", displayName: "Qwen3 8B", sizeGb: 5, memoryGb: 6, downloaded: true, eligible: true, network: true)
        let baseSnap = DarkbloomSnapshot(version: "0.10.26", linked: false, state: "stopped", models: [model], operations: [], memory: .init(totalGb: 48, pinBudgetGb: 32))
        let client = DarkbloomControlClient(
            state: { baseSnap },
            cloud: { DarkbloomCloudEarnings(linked: false) },
            endpointKey: { nil },
            act: { a in
                spy.record(a)
                return DarkbloomSnapshot.Operation(id: "op-act", action: "link", state: "running")
            },
            events: { events }
        )
        let mode = DarkbloomMode(parts: Self.makeParts(
            client: client,
            snapshot: { baseSnap },
            find: { .ready(Darkbloom.Found(binary: URL(filePath: "/tmp/darkbloom"), version: "0.10.26", flags: ["--local", "--me-first", "--route", "--bind", "--model"], control: client, snapshot: baseSnap)) }
        ))
        defer { mode.close() }
        mode.open()
        await Self.until { mode.connected }

        // Direct linkAccount dispatches .link without flipping servingMode to .network
        mode.linkAccount()
        await Self.until { spy.all().contains(.link) }
        #expect(mode.alsoServe == false)
        #expect(mode.servingMode == .off)

        // Running account-signin op while stopped must NEVER spoof servingMode == .network
        var signInSnap = baseSnap
        signInSnap.linked = true
        signInSnap.link = DarkbloomSnapshot.Link(url: "https://console.darkbloom.dev/link", code: "ABCD-1234")
        signInSnap.operations = [DarkbloomSnapshot.Operation(id: "op-signin-9", action: "account-signin", state: "running")]
        emit.yield(signInSnap)
        await Self.until { mode.linking?.code == "ABCD-1234" }
        #expect(mode.servingMode == .off)

        // cancelSignIn cancels running account-signin operation cleanly
        mode.cancelSignIn()
        await Self.until { spy.all().contains(.cancel(operation: "op-signin-9")) }
    }

    @Test("Autopilot requires linked account, syncs alsoServe when active, releases lease on failure, and clears local burst yield on Off")
    @MainActor
    func autopilotGuardsLeaseCleanupAndLocalBurstReset() async {
        final class Tracker: @unchecked Sendable {
            private let lock = NSLock()
            var actions: [DarkbloomAction] = []
            var acquired: [UInt64] = []
            var released: [UInt64] = []
            var failAutopilot = false
            func recordAction(_ a: DarkbloomAction) -> Bool {
                lock.withLock {
                    actions.append(a)
                    return failAutopilot
                }
            }
            func setFailAutopilot(_ v: Bool) { lock.withLock { failAutopilot = v } }
            func acquire() -> UInt64 {
                lock.withLock {
                    let id = UInt64(acquired.count + 1)
                    acquired.append(id)
                    return id
                }
            }
            func release(_ id: UInt64) { lock.withLock { released.append(id) } }
            func snapshot() -> (actions: [DarkbloomAction], acquired: [UInt64], released: [UInt64]) {
                lock.withLock { (actions, acquired, released) }
            }
        }
        let tracker = Tracker()
        let (events, emit) = AsyncThrowingStream.makeStream(of: DarkbloomSnapshot.self)
        defer { emit.finish() }
        let model = DarkbloomSnapshot.Model(id: "qwen3-8b", displayName: "Qwen3 8B", sizeGb: 5, memoryGb: 6, downloaded: true, eligible: true, network: true)
        let unlinkedSnap = DarkbloomSnapshot(version: "0.10.26", linked: false, state: "stopped", models: [model], operations: [], memory: .init(totalGb: 48, pinBudgetGb: 32))
        let client = DarkbloomControlClient(
            state: { unlinkedSnap },
            cloud: { DarkbloomCloudEarnings(linked: false) },
            endpointKey: { nil },
            act: { a throws(DarkbloomError) in
                let shouldFail = tracker.recordAction(a)
                if shouldFail {
                    throw .refused("autopilot rejected")
                }
                return DarkbloomSnapshot.Operation(id: "op-1", action: "ok", state: "running")
            },
            events: { events }
        )
        var parts = Self.makeParts(
            client: client,
            snapshot: { unlinkedSnap },
            find: { .ready(Darkbloom.Found(binary: URL(filePath: "/tmp/darkbloom"), version: "0.10.26", flags: ["--local", "--me-first", "--route", "--bind", "--model"], control: client, snapshot: unlinkedSnap)) }
        )
        parts.acquireWorkLease = { _ in .success(tracker.acquire()) }
        parts.releaseWorkLease = { tracker.release($0) }
        let mode = DarkbloomMode(parts: parts)
        defer { mode.close() }
        mode.open()
        await Self.until { mode.connected }

        // 1. Unlinked enrollAutopilot is refused immediately with clear failure and zero lease/action
        mode.enrollAutopilot(models: ["qwen3-8b"])
        #expect(mode.state == .failed(DarkbloomFailure("Account link required", detail: "Link your Darkbloom account before enabling Model Autopilot.")))
        #expect(tracker.snapshot().acquired.isEmpty)
        #expect(tracker.snapshot().actions.isEmpty)

        // 2. dismissFailure clears transient failure cleanly
        mode.dismissFailure()
        #expect(mode.state == .stopped)

        // 3. Linked enrollAutopilot failure releases work lease and resets alsoServe
        var linkedStopped = unlinkedSnap
        linkedStopped.linked = true
        emit.yield(linkedStopped)
        await Self.until { mode.snapshot?.linked == true }
        tracker.setFailAutopilot(true)
        mode.enrollAutopilot(models: ["qwen3-8b"])
        await Self.until { tracker.snapshot().released.contains(1) }
        #expect(mode.alsoServe == false)
        mode.dismissFailure()

        // 4. Active Autopilot syncs alsoServe=true even without launchd job metadata
        var autopilotRunning = linkedStopped
        autopilotRunning.state = "running"
        autopilotRunning.providerStatus = "online"
        autopilotRunning.autopilot = DarkbloomSnapshot.Autopilot(enabled: true, paused: false, selected: ["qwen3-8b"], pinned: [], phase: "active")
        emit.yield(autopilotRunning)
        await Self.until { mode.alsoServe && mode.isAutopilotEarning }
        #expect(mode.servingMode == .network)

        // 5. Local priority burst yielded -> explicit setServingMode(.off) clears yield state
        tracker.setFailAutopilot(false)
        mode.beginLocalPriorityBurst(reason: "Local coding burst")
        #expect(mode.localBurstYielded == true)
        mode.setServingMode(.off)
        #expect(mode.localBurstYielded == false)
    }

    @Test("DarkbloomActionGraph deterministically classifies every lifecycle and blocked state with zero funding requirement")
    func actionGraphCoversAllStagesAndZeroFundingClarification() {
        let modelDownloaded = DarkbloomSnapshot.Model(id: "m1", displayName: "Qwen3 8B", sizeGb: 5, memoryGb: 6, downloaded: true, serving: false, loaded: false, eligible: true, network: true)
        let modelRemote = DarkbloomSnapshot.Model(id: "m2", displayName: "Qwen3 14B", sizeGb: 9, memoryGb: 10, downloaded: false, serving: false, loaded: false, eligible: true, network: true)

        // Pre-connect: not installed
        let gNotInstalled = DarkbloomActionGraph.evaluate(
            state: .notSetUp, connected: false, isOn: false, alsoServe: false, canAlsoServe: false,
            installProgress: nil, snapshot: nil, cloudEarnings: nil, cloudEarningsError: nil, linking: nil,
            recommended: nil, eligibleCount: 0, activeDownloadModel: nil, activeChatModelID: nil,
            localEndpointAvailable: false, pausedByQoS: false, qosDecision: .allow, localBurstYielded: false,
            lastHandoffNote: nil, resourcePolicyNeedsApply: false, networkServingAllowed: true,
            offlineSessionEnforced: false, securityProfileTitle: "All modes", idleMaxRAMGB: 0
        )
        #expect(gNotInstalled.stage == .notInstalled)
        #expect(gNotInstalled.availability(for: .installRuntime).isAvailable)
        #expect(gNotInstalled.nextStep?.primaryRemediation == .installVerifiedRuntime)

        // Connected, no downloaded model
        let gNeedsModel = DarkbloomActionGraph.evaluate(
            state: .noModel, connected: true, isOn: false, alsoServe: false, canAlsoServe: true,
            installProgress: nil, snapshot: DarkbloomSnapshot(linked: false, state: "stopped", models: [modelRemote]),
            cloudEarnings: nil, cloudEarningsError: nil, linking: nil, recommended: modelRemote,
            eligibleCount: 1, activeDownloadModel: nil, activeChatModelID: nil, localEndpointAvailable: false,
            pausedByQoS: false, qosDecision: .allow, localBurstYielded: false, lastHandoffNote: nil,
            resourcePolicyNeedsApply: false, networkServingAllowed: true, offlineSessionEnforced: false,
            securityProfileTitle: "All modes", idleMaxRAMGB: 0
        )
        #expect(gNeedsModel.stage == .needsModel)
        #expect(gNeedsModel.nextStep?.primaryTitle == "Download Model")
        #expect(!gNeedsModel.availability(for: .serveLocal).isAvailable)

        // Connected, downloaded model, account not created/linked -> local apps available, earn blocked with Link Account
        let gUnlinked = DarkbloomActionGraph.evaluate(
            state: .stopped, connected: true, isOn: false, alsoServe: false, canAlsoServe: true,
            installProgress: nil, snapshot: DarkbloomSnapshot(linked: false, state: "stopped", models: [modelDownloaded]),
            cloudEarnings: nil, cloudEarningsError: nil, linking: nil, recommended: modelDownloaded,
            eligibleCount: 1, activeDownloadModel: nil, activeChatModelID: "m1", localEndpointAvailable: false,
            pausedByQoS: false, qosDecision: .allow, localBurstYielded: false, lastHandoffNote: nil,
            resourcePolicyNeedsApply: false, networkServingAllowed: true, offlineSessionEnforced: false,
            securityProfileTitle: "All modes", idleMaxRAMGB: 0
        )
        #expect(gUnlinked.stage == .needsAccountLink)
        #expect(gUnlinked.fundingRequired == false)
        #expect(gUnlinked.fundingNote != nil)
        #expect(gUnlinked.availability(for: .serveLocal).isAvailable)
        #expect(!gUnlinked.availability(for: .earnNetwork).isAvailable)
        #expect(!gUnlinked.availability(for: .enableAutopilot).isAvailable)
        #expect(gUnlinked.nextStep?.primaryRemediation == .linkAccount)
        #expect(gUnlinked.nextStep?.secondaryRemediation == .startLocalServing)

        // Connected, linked, unverified Mac identity (providerStatus == "untrusted")
        let gUntrusted = DarkbloomActionGraph.evaluate(
            state: .serving, connected: true, isOn: true, alsoServe: true, canAlsoServe: true,
            installProgress: nil,
            snapshot: DarkbloomSnapshot(linked: true, state: "running", providerStatus: "untrusted", models: [modelDownloaded], readiness: "Attestation pending"),
            cloudEarnings: DarkbloomCloudEarnings(linked: true, balanceMicroUsd: 0, settledRecords: 0),
            cloudEarningsError: nil, linking: nil, recommended: modelDownloaded, eligibleCount: 1,
            activeDownloadModel: nil, activeChatModelID: "m1", localEndpointAvailable: true,
            pausedByQoS: false, qosDecision: .allow, localBurstYielded: false, lastHandoffNote: nil,
            resourcePolicyNeedsApply: false, networkServingAllowed: true, offlineSessionEnforced: false,
            securityProfileTitle: "All modes", idleMaxRAMGB: 0
        )
        #expect(gUntrusted.stage == .identityUnverified)
        #expect(gUntrusted.nextStep?.primaryRemediation == .runVerificationChecks)
        #expect(!gUntrusted.availability(for: .withdrawPayouts).isAvailable)
        #expect(gUntrusted.fundingNote != nil)

        // Connected, linked, earning smoothly -> zero clutter (nextStep == nil)
        let gEarning = DarkbloomActionGraph.evaluate(
            state: .serving, connected: true, isOn: true, alsoServe: true, canAlsoServe: true,
            installProgress: nil,
            snapshot: DarkbloomSnapshot(linked: true, state: "running", providerStatus: "online", models: [modelDownloaded], account: .init(signedIn: true, email: "sean@example.com")),
            cloudEarnings: DarkbloomCloudEarnings(linked: true, balanceMicroUsd: 1_500_000, settledRecords: 5),
            cloudEarningsError: nil, linking: nil, recommended: modelDownloaded, eligibleCount: 1,
            activeDownloadModel: nil, activeChatModelID: "m1", localEndpointAvailable: true,
            pausedByQoS: false, qosDecision: .allow, localBurstYielded: false, lastHandoffNote: nil,
            resourcePolicyNeedsApply: false, networkServingAllowed: true, offlineSessionEnforced: false,
            securityProfileTitle: "All modes", idleMaxRAMGB: 0
        )
        #expect(gEarning.stage == .earning)
        #expect(gEarning.nextStep == nil)
        #expect(gEarning.fundingNote == nil)
        #expect(gEarning.availability(for: .withdrawPayouts).isAvailable)
        #expect(gEarning.availability(for: .chatWithModel).isAvailable)
    }

    @Test("Security profile downgrade cancels running clearnet ops when stopped and pauses idle Autopilot")
    @MainActor
    func enforceSecurityProfileCancelsStoppedOpsAndPausesIdleAutopilot() async {
        final class Spy: @unchecked Sendable {
            private let lock = NSLock()
            var actions: [DarkbloomAction] = []
            func record(_ a: DarkbloomAction) { lock.withLock { actions.append(a) } }
            func all() -> [DarkbloomAction] { lock.withLock { actions } }
        }
        let spy = Spy()
        let (events, emit) = AsyncThrowingStream.makeStream(of: DarkbloomSnapshot.self)
        defer { emit.finish() }
        let snap = DarkbloomSnapshot(
            version: "0.10.26",
            linked: true,
            state: "stopped",
            models: [],
            operations: [
                .init(id: "op-link-1", action: "link", state: "running"),
                .init(id: "op-dl-1", action: "download", state: "running", model: "qwen3-8b"),
                .init(id: "op-up-1", action: "update", state: "running"),
                .init(id: "op-signin-1", action: "account-signin", state: "running"),
            ],
            memory: .init(totalGb: 48, pinBudgetGb: 32),
            autopilot: .init(enabled: true, paused: false, selected: ["qwen3-8b"], pinned: [], phase: "idle")
        )
        let client = DarkbloomControlClient(
            state: { snap },
            cloud: { DarkbloomCloudEarnings(linked: true) },
            endpointKey: { nil },
            act: { a in
                spy.record(a)
                return DarkbloomSnapshot.Operation(id: "op-ack", action: "ok", state: "succeeded")
            },
            events: { events }
        )
        let mode = DarkbloomMode(parts: Self.makeParts(
            client: client,
            snapshot: { snap },
            find: {
                .ready(Darkbloom.Found(
                    binary: URL(filePath: "/tmp/darkbloom"),
                    version: "0.10.26",
                    flags: ["--local", "--me-first", "--route", "--bind", "--model"],
                    control: client,
                    snapshot: snap
                ))
            }
        ))
        defer { mode.close() }
        mode.open()
        await Self.until { mode.connected }
        #expect(mode.isOn == false)
        #expect(mode.alsoServe == false)
        #expect(mode.isAutopilotEarning == true)

        mode.enforceSecurityProfile(allowsNetworkServing: false)
        await Self.until {
            let acts = spy.all()
            return acts.contains(.cancel(operation: "op-link-1"))
                && acts.contains(.cancel(operation: "op-dl-1"))
                && acts.contains(.cancel(operation: "op-up-1"))
                && acts.contains(.cancel(operation: "op-signin-1"))
                && acts.contains(.autopilotPause)
        }
    }

    @Test("Cold-daemon policy downgrade and quit teardown detect and stop active Autopilot without launchd setup.job")
    @MainActor
    func coldDaemonAutopilotTeardownOnPolicyAndQuit() async {
        final class Spy: @unchecked Sendable {
            private let lock = NSLock()
            var actions: [DarkbloomAction] = []
            var stopped = false
            func record(_ a: DarkbloomAction) {
                lock.withLock {
                    actions.append(a)
                    if case .stop = a { stopped = true }
                }
            }
            func isStopped() -> Bool { lock.withLock { stopped } }
            func all() -> [DarkbloomAction] { lock.withLock { actions } }
            func reset() {
                lock.withLock {
                    actions.removeAll()
                    stopped = false
                }
            }
        }
        let spy = Spy()
        let (events, emit) = AsyncThrowingStream.makeStream(of: DarkbloomSnapshot.self)
        defer { emit.finish() }
        let client = DarkbloomControlClient(
            state: {
                DarkbloomSnapshot(
                    version: "0.10.26",
                    linked: true,
                    state: spy.isStopped() ? "stopped" : "running",
                    models: [],
                    operations: [.init(id: "op-cold-dl", action: "download", state: "running", model: "qwen3-8b")],
                    memory: .init(totalGb: 48, pinBudgetGb: 32),
                    autopilot: .init(enabled: true, paused: false, selected: ["qwen3-8b"], pinned: [], phase: "active")
                )
            },
            cloud: { DarkbloomCloudEarnings(linked: true) },
            endpointKey: { nil },
            act: { a in
                spy.record(a)
                return DarkbloomSnapshot.Operation(id: "op-ack", action: "ok", state: "succeeded")
            },
            events: { events }
        )
        let parts = Self.makeParts(
            client: client,
            snapshot: { DarkbloomSnapshot(version: "0.10.26", linked: true, state: "running") },
            isDaemonAlive: { true },
            readSetup: { _ in DarkbloomSetup(job: nil) },
            qosPolicy: { ServingQoSPolicy(pauseOnBattery: true) }
        )
        // Cold mode: never opened, found?.control == nil, setup.job == nil
        let mode = DarkbloomMode(parts: parts)
        mode.enforceSecurityProfile(allowsNetworkServing: false)
        await Self.until {
            let acts = spy.all()
            return acts.contains(.cancel(operation: "op-cold-dl"))
                && acts.contains(.autopilotPause)
                && acts.contains(.stop)
        }

        // Same cold-daemon Autopilot without setup.job is also paused + stopped on quit
        spy.reset()
        let quitMode = DarkbloomMode(parts: parts)
        await quitMode.stopNetworkServingForQuit()
        let quitActs = spy.all()
        #expect(quitActs.contains(.autopilotPause))
        #expect(quitActs.contains(.stop))
    }

    @Test("Darkbloom bearer token binding requires matching normalized loopback origin and rejects stale ports")
    @MainActor
    func darkbloomBearerTokenOriginBinding() async {
        let verified = DarkbloomMode.normalizeEndpointURL("http://127.0.0.1:41234/v1")
        #expect(verified?.scheme == "http")
        #expect(verified?.host == "127.0.0.1")
        #expect(verified?.port == 41234)
        #expect(verified?.path != "/v1")

        #expect(DarkbloomMode.normalizeEndpointURL("127.0.0.1:41234/v1")?.scheme == "http")
        #expect(DarkbloomMode.normalizeEndpointURL("localhost:41234")?.scheme == "http")
        #expect(DarkbloomMode.normalizeEndpointURL("[::1]:41234")?.scheme == "http")
        #expect(DarkbloomMode.normalizeEndpointURL("example.com:8443/v1")?.scheme == "https")
        #expect(DarkbloomMode.normalizeEndpointURL("127.0.0.1.evil.com")?.scheme == "https")

        let exact = LocalServerDiscovery.boundBearerToken(
            for: URL(string: "http://127.0.0.1:41234")!,
            verifiedEndpoint: verified,
            key: "db-secret-key"
        )
        #expect(exact == "db-secret-key")

        let localhostNorm = LocalServerDiscovery.boundBearerToken(
            for: URL(string: "http://localhost:41234/v1")!,
            verifiedEndpoint: verified,
            key: "db-secret-key"
        )
        #expect(localhostNorm == "db-secret-key")

        // Stale port / scheme / host / remote host must NEVER receive the bearer token
        #expect(LocalServerDiscovery.boundBearerToken(
            for: URL(string: "http://127.0.0.1:9999")!,
            verifiedEndpoint: verified,
            key: "db-secret-key"
        ) == nil)
        #expect(LocalServerDiscovery.boundBearerToken(
            for: URL(string: "https://127.0.0.1:41234")!,
            verifiedEndpoint: verified,
            key: "db-secret-key"
        ) == nil)
        #expect(LocalServerDiscovery.boundBearerToken(
            for: URL(string: "http://[::1]:41234")!,
            verifiedEndpoint: verified,
            key: "db-secret-key"
        ) == nil)
        #expect(LocalServerDiscovery.boundBearerToken(
            for: URL(string: "http://evil.example.com:41234")!,
            verifiedEndpoint: verified,
            key: "db-secret-key"
        ) == nil)

        // verifiedEndpointAndKey reads live control.state() endpoint rather than stale cached snapshot
        let (events, emit) = AsyncThrowingStream.makeStream(of: DarkbloomSnapshot.self)
        defer { emit.finish() }
        let staleSnap = DarkbloomSnapshot(
            version: "0.10.26",
            linked: true,
            state: "running",
            endpoint: .init(baseUrl: "http://127.0.0.1:40001/v1", authenticated: true)
        )
        let liveSnap = DarkbloomSnapshot(
            version: "0.10.26",
            linked: true,
            state: "running",
            endpoint: .init(baseUrl: "http://127.0.0.1:40002/v1", authenticated: true)
        )
        let client = DarkbloomControlClient(
            state: { liveSnap },
            cloud: { DarkbloomCloudEarnings(linked: true) },
            endpointKey: { "live-db-key" },
            act: { _ in DarkbloomSnapshot.Operation(id: "op-1", action: "noop", state: "succeeded") },
            events: { events }
        )
        let mode = DarkbloomMode(parts: Self.makeParts(
            client: client,
            snapshot: { staleSnap },
            find: {
                .ready(Darkbloom.Found(
                    binary: URL(filePath: "/tmp/darkbloom"),
                    version: "0.10.26",
                    flags: ["--local", "--me-first", "--route", "--bind", "--model"],
                    control: client,
                    snapshot: staleSnap
                ))
            }
        ))
        defer { mode.close() }
        mode.open()
        await Self.until { mode.connected }
        let livePair = await mode.verifiedEndpointAndKey()
        #expect(LocalServerDiscovery.boundBearerToken(
            for: URL(string: "http://127.0.0.1:40001")!,
            verifiedEndpoint: livePair?.endpoint,
            key: livePair?.key
        ) == nil)
        #expect(LocalServerDiscovery.boundBearerToken(
            for: URL(string: "http://127.0.0.1:40002")!,
            verifiedEndpoint: livePair?.endpoint,
            key: livePair?.key
        ) == "live-db-key")
    }

    @Test("Autopilot lease upgrade releases superseded lease ID and non-recommended download reports downloadingModel")
    @MainActor
    func autopilotLeaseUpgradeReleasesOldLeaseAndNonRecommendedDownloadStage() async {
        final class LeaseTracker: @unchecked Sendable {
            private let lock = NSLock()
            var nextID: UInt64 = 10
            var released: [UInt64] = []
            func acquire() -> UInt64 {
                lock.withLock {
                    let id = nextID
                    nextID += 1
                    return id
                }
            }
            func release(_ id: UInt64) { lock.withLock { released.append(id) } }
            func allReleased() -> [UInt64] { lock.withLock { released } }
        }
        let tracker = LeaseTracker()
        let (events, emit) = AsyncThrowingStream.makeStream(of: DarkbloomSnapshot.self)
        defer { emit.finish() }
        let small = DarkbloomSnapshot.Model(
            id: "small-4b", displayName: "Small 4B", sizeGb: 4, memoryGb: 5,
            downloaded: false, eligible: true, network: true
        )
        let large = DarkbloomSnapshot.Model(
            id: "large-14b", displayName: "Large 14B", sizeGb: 10, memoryGb: 12,
            downloaded: false, eligible: true, network: true
        )
        let snap = DarkbloomSnapshot(
            version: "0.10.26",
            linked: true,
            state: "stopped",
            models: [small, large],
            operations: [
                .init(id: "op-dl-small", action: "download", state: "running", model: "small-4b", progress: 0.4),
            ],
            memory: .init(totalGb: 48, pinBudgetGb: 32)
        )
        let client = DarkbloomControlClient(
            state: { snap },
            cloud: { DarkbloomCloudEarnings(linked: true) },
            endpointKey: { nil },
            act: { _ in DarkbloomSnapshot.Operation(id: "op-ap", action: "autopilot", state: "running") },
            events: { events }
        )
        var parts = Self.makeParts(
            client: client,
            snapshot: { snap },
            find: {
                .ready(Darkbloom.Found(
                    binary: URL(filePath: "/tmp/darkbloom"),
                    version: "0.10.26",
                    flags: ["--local", "--me-first", "--route", "--bind", "--model"],
                    control: client,
                    snapshot: snap
                ))
            }
        )
        parts.acquireWorkLease = { _ in .success(tracker.acquire()) }
        parts.releaseWorkLease = { tracker.release($0) }
        let mode = DarkbloomMode(parts: parts)
        defer { mode.close() }
        mode.open()
        await Self.until { mode.connected }

        // Recommended is large-14b (larger memory), but small-4b is actively downloading -> stage must be downloadingModel
        #expect(mode.recommended?.id == "large-14b")
        let graph = mode.actionGraph(networkServingAllowed: true)
        #expect(graph.stage == .downloadingModel)

        // Enroll Autopilot on small-4b (lease #10), then upgrade to large-14b (lease #11) -> lease #10 must be released
        mode.enrollAutopilot(models: ["small-4b"])
        await Self.until { mode.alsoServe }
        mode.enrollAutopilot(models: ["large-14b"])
        await Self.until { tracker.allReleased().contains(10) }
        #expect(tracker.allReleased().contains(10))
    }

    private static func until(_ condition: @MainActor () async -> Bool) async {
        for _ in 0..<200 { if await condition() { return }; try? await Task.sleep(for: .milliseconds(10)) }
    }
}
