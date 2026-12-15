import CloakControl
import Foundation
import Observation

@MainActor @Observable
public final class DarkbloomMode {
    public struct Parts: Sendable {
        public var systemFits: @Sendable () -> Bool
        public var cloakMemory: @MainActor @Sendable () -> UInt64
        public var find: @Sendable () async throws(DarkbloomFailure) -> Darkbloom.Lookup
        public var discoverControl: @Sendable () throws(DarkbloomFailure) -> DarkbloomControlClient?
        public var isDaemonAlive: @Sendable () -> Bool
        public var run: @Sendable (URL, [String], String) async throws(DarkbloomFailure) -> Void
        public var install: @Sendable (@escaping @MainActor @Sendable (Int) -> Void) async throws(DarkbloomFailure) -> Void
        public var capture: @Sendable (URL, [String]) async -> String
        public var readSetup: @Sendable (Bool) async -> DarkbloomSetup
        public var fetchPricing: @Sendable () async -> DarkbloomPricing?
        public var fetchCapabilities: @Sendable (URL) async -> [String: [String]]
        public var hostSupports: @Sendable ([String]) -> Bool
        public var openURL: @MainActor @Sendable (URL) -> Void
        public var loadChosenModel: @MainActor @Sendable () -> String?
        public var saveChosenModel: @MainActor @Sendable (String?) -> Void
        public var qosPolicy: @MainActor @Sendable () -> ServingQoSPolicy
        public var hostCondition: @Sendable () -> ServingHostCondition
        public var acquireWorkLease: @MainActor @Sendable (UInt64) async -> Result<UInt64, WorkLeaseFailure>
        public var releaseWorkLease: @MainActor @Sendable (UInt64) -> Void
        public var pollInterval, reconnectDelay: Duration

        public init(
            systemFits: @escaping @Sendable () -> Bool = { Darkbloom.systemFits },
            cloakMemory: @escaping @MainActor @Sendable () -> UInt64,
            find: @escaping @Sendable () async throws(DarkbloomFailure) -> Darkbloom.Lookup = { () async throws(DarkbloomFailure) in try await Darkbloom.find() },
            discoverControl: @escaping @Sendable () throws(DarkbloomFailure) -> DarkbloomControlClient? = { () throws(DarkbloomFailure) in try DarkbloomControl.discover().map(DarkbloomControlClient.live) },
            isDaemonAlive: @escaping @Sendable () -> Bool = { Darkbloom.isDaemonAlive() },
            run: @escaping @Sendable (URL, [String], String) async throws(DarkbloomFailure) -> Void = { b, a, f throws(DarkbloomFailure) in try await Darkbloom.run(b, a, failing: f) },
            install: @escaping @Sendable (@escaping @MainActor @Sendable (Int) -> Void) async throws(DarkbloomFailure) -> Void = { s throws(DarkbloomFailure) in try await Darkbloom.install(step: s) },
            capture: @escaping @Sendable (URL, [String]) async -> String = { await Darkbloom.capture($0, $1) },
            readSetup: @escaping @Sendable (Bool) async -> DarkbloomSetup = { await Darkbloom.readSetup(listening: $0) },
            fetchPricing: @escaping @Sendable () async -> DarkbloomPricing? = { await Darkbloom.fetchPricing() },
            fetchCapabilities: @escaping @Sendable (URL) async -> [String: [String]] = { await Darkbloom.modelRequiredCapabilities($0) },
            hostSupports: @escaping @Sendable ([String]) -> Bool = { Darkbloom.hostSupports(requiredCapabilities: $0) },
            openURL: @escaping @MainActor @Sendable (URL) -> Void = { _ in },
            loadChosenModel: @escaping @MainActor @Sendable () -> String? = { UserDefaults.standard.string(forKey: DarkbloomMode.modelKey) },
            saveChosenModel: @escaping @MainActor @Sendable (String?) -> Void = { v in if let v { UserDefaults.standard.set(v, forKey: DarkbloomMode.modelKey) } else { UserDefaults.standard.removeObject(forKey: DarkbloomMode.modelKey) } },
            qosPolicy: @escaping @MainActor @Sendable () -> ServingQoSPolicy = { .default },
            hostCondition: @escaping @Sendable () -> ServingHostCondition = { ServingHostCondition(onBattery: false, thermal: .nominal, hour: 12) },
            acquireWorkLease: @escaping @MainActor @Sendable (UInt64) async -> Result<UInt64, WorkLeaseFailure> = { _ in .success(0) },
            releaseWorkLease: @escaping @MainActor @Sendable (UInt64) -> Void = { _ in },
            pollInterval: Duration = .seconds(5), reconnectDelay: Duration = .seconds(3)
        ) {
            self.systemFits = systemFits; self.cloakMemory = cloakMemory; self.find = find; self.discoverControl = discoverControl
            self.isDaemonAlive = isDaemonAlive; self.run = run; self.install = install; self.capture = capture
            self.readSetup = readSetup; self.fetchPricing = fetchPricing; self.fetchCapabilities = fetchCapabilities
            self.hostSupports = hostSupports; self.openURL = openURL; self.loadChosenModel = loadChosenModel
            self.saveChosenModel = saveChosenModel; self.qosPolicy = qosPolicy; self.hostCondition = hostCondition
            self.acquireWorkLease = acquireWorkLease; self.releaseWorkLease = releaseWorkLease
            self.pollInterval = pollInterval; self.reconnectDelay = reconnectDelay
        }
    }

    public enum State: Equatable, Sendable {
        case unsupported, looking, notSetUp, needsUpdate(version: String)
        case notConnected, connecting, noModel, downloading(Double?), loading, serving, stopping, stopped, failed(DarkbloomFailure)
    }

    private enum Runtime { case looking, missing, outdated(String), refused(DarkbloomFailure), offline, connecting, connected }

    public enum ServingMode: String, CaseIterable, Identifiable, Sendable {
        case off, localOnly, network
        public var id: Self { self }
        public var label: String { switch self { case .off: "Off"; case .localOnly: "My apps"; case .network: "Earn" } }
    }

    public enum Change: Hashable, Sendable {
        case network, open, forwards
        public var words: String {
            switch self { case .network: "Serves Darkbloom's network"; case .open: "Open beyond this Mac"; case .forwards: "Your requests can leave this Mac" }
        }
        public var start: String {
            switch self { case .network: "Darkbloom stops serving its network from this Mac."; case .open: "Its address answers only apps on this Mac."; case .forwards: "Your requests stay on this Mac." }
        }
    }

    public enum InsightsWindow: String, CaseIterable, Identifiable, Sendable {
        case week = "7d", month = "30d"
        public var id: Self { self }
        public var label: String { self == .week ? "7 Days" : "30 Days" }
    }

    public enum Reach: Equatable, Sendable { case thisMac, beyond, forwards, unknown }
    public static let modelKey = "darkbloomModel"

    @ObservationIgnored private let parts: Parts
    private var runtime = Runtime.looking; private var found: Darkbloom.Found?; private var failure: DarkbloomFailure?
    private var starting = false; private var asked: [String: String] = [:]
    public private(set) var snapshot: DarkbloomSnapshot?; public private(set) var pricing: DarkbloomPricing?
    public private(set) var latestRelease: DarkbloomRelease?; public private(set) var checkingUpdate = false
    public private(set) var hardwareTopology: DarkbloomHardware.Topology?
    public private(set) var hardwareSample: DarkbloomHardware.Sample?
    public private(set) var network: DarkbloomNetwork?
    public private(set) var insightsWindow: InsightsWindow = .week
    public private(set) var insights: DarkbloomInsights?
    public private(set) var refreshingInsights = false
    public private(set) var insightsError: String?
    public private(set) var requestHistory: DarkbloomRequestHistory?
    public private(set) var refreshingHistory = false
    public private(set) var historyError: String?
    public private(set) var cooling: DarkbloomCooling?
    public private(set) var refreshingCooling = false
    public private(set) var coolingError: String?
    public private(set) var installProgress: DarkbloomInstallProgress?
    public private(set) var refreshingModels = false; public private(set) var modelRefreshError: String?
    public private(set) var cloudEarnings: DarkbloomCloudEarnings?; public private(set) var cloudEarningsError: String?
    public private(set) var refreshingEarnings = false; public private(set) var earningsUpdatedAt: Date?
    public private(set) var requiredCapabilities: [String: [String]] = [:]; public private(set) var rejectedModelIDs: Set<String> = []
    public private(set) var needsModelNotice = false; public private(set) var chosenModelID: String?; public private(set) var setup = DarkbloomSetup()
    public private(set) var alsoServe = false
    public private(set) var lastChangeFromCLI = false
    public private(set) var connectedSince: Date?; public private(set) var lastHeartbeat: Date?
    public private(set) var diagnosticTitle: String?; public private(set) var diagnosticOutput: String?; public private(set) var runningDiagnostic = false
    public private(set) var shownKey: String?; public private(set) var qosDecision: ServingQoSDecision = .allow
    public private(set) var lastHostCondition: ServingHostCondition?; public private(set) var appliedLaunchSignature: String?
    public private(set) var pausedByQoS = false; public private(set) var localBurstYielded = false; public private(set) var lastHandoffNote: String?

    @ObservationIgnored private var localBurstResumeTask: Task<Void, Never>?; @ObservationIgnored private var qosMonitorTask: Task<Void, Never>?
    @ObservationIgnored private var qosBoundaryTask: Task<Void, Never>?; @ObservationIgnored private var qosReconcileTask: Task<Void, Never>?
    @ObservationIgnored private var following: Task<Void, Never>?; @ObservationIgnored private var pricingTask: Task<Void, Never>?
    @ObservationIgnored private var capabilitiesTask: Task<Void, Never>?; @ObservationIgnored private var modelRefreshTask: Task<Void, Never>?
    @ObservationIgnored private var earningsTask: Task<Void, Never>?; @ObservationIgnored private var startTask: Task<Void, Never>?
    @ObservationIgnored private var releaseTask: Task<Void, Never>?; @ObservationIgnored private var releaseGeneration: UInt64 = 0
    @ObservationIgnored private var hardwareTask: Task<Void, Never>?
    @ObservationIgnored private var hardwareGeneration: UInt64 = 0
    @ObservationIgnored private var networkTask: Task<Void, Never>?
    @ObservationIgnored private var networkGeneration: UInt64 = 0
    @ObservationIgnored private var insightsTask: Task<Void, Never>?
    @ObservationIgnored private var insightsGeneration: UInt64 = 0
    @ObservationIgnored private var historyTask: Task<Void, Never>?
    @ObservationIgnored private var historyGeneration: UInt64 = 0
    @ObservationIgnored private var coolingTask: Task<Void, Never>?
    @ObservationIgnored private var coolingGeneration: UInt64 = 0
    @ObservationIgnored private var installTask: Task<Void, Never>?
    @ObservationIgnored private var diagnosticTask: Task<Void, Never>?
    @ObservationIgnored private var diagnosticGeneration: UInt64 = 0
    @ObservationIgnored private var lastReleaseCheckedAt: Date?
    @ObservationIgnored private var lastReleaseCheckedVersion: String?
    @ObservationIgnored private var lastNetworkAt: Date?
    @ObservationIgnored private var lastInsightsKey: String?
    @ObservationIgnored private var lastInsightsAt: Date?
    @ObservationIgnored private var lastHistoryAt: Date?
    @ObservationIgnored private var lastCoolingAt: Date?
    @ObservationIgnored private var hardwareTelemetryWanted = false
    @ObservationIgnored private var qosReconcilePending = false; @ObservationIgnored private var isMonitoringQoS = false
    @ObservationIgnored private var isWindowOpen = false; @ObservationIgnored private var isFollowing = false; @ObservationIgnored private var networkServingAllowed = true
    @ObservationIgnored private var qosNow: @Sendable () -> Date = { .now }
    @ObservationIgnored private var lastSetupState: String?; @ObservationIgnored private var observedServingSignature: String?; @ObservationIgnored private var lastEarningsKey: String?
    @ObservationIgnored private var lastSetupReadAt: Date?; @ObservationIgnored private var lastCloakActionAt: Date?; @ObservationIgnored private var lastEarningsAt: Date?
    @ObservationIgnored private var startGeneration: UInt64 = 0; @ObservationIgnored private var followGeneration: UInt64 = 0
    @ObservationIgnored private var earningsGeneration: UInt64 = 0
    @ObservationIgnored private var activeWorkLeaseId: UInt64?
    @ObservationIgnored private var leasedModelBytes: UInt64 = 0

    private func releaseWorkLeaseIfHeld(expectedLeaseId: UInt64? = nil) {
        guard let leaseId = activeWorkLeaseId else { return }
        if let expectedLeaseId, expectedLeaseId != leaseId { return }
        activeWorkLeaseId = nil; leasedModelBytes = 0
        parts.releaseWorkLease(leaseId)
    }

    private func isDaemonActivelyServing(snapshot: DarkbloomSnapshot?, setup: DarkbloomSetup) -> Bool {
        let snapActive = snapshot.map { ["starting", "running", "draining"].contains($0.state) } ?? false
        return snapActive || setup.job?.running == true
    }
    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    @ObservationIgnored private var isBreakUIFixture = false
    public func applyBreakUIFixture(
        found: Darkbloom.Found?, snapshot: DarkbloomSnapshot?, pricing: DarkbloomPricing?,
        cloudEarnings: DarkbloomCloudEarnings?, setup: DarkbloomSetup, alsoServe: Bool,
        lastHeartbeat: Date?, connectedSince: Date?,
        diagnosticTitle: String?, diagnosticOutput: String?,
        hardwareTopology: DarkbloomHardware.Topology? = nil, hardwareSample: DarkbloomHardware.Sample? = nil,
        network: DarkbloomNetwork? = nil, insights: DarkbloomInsights? = nil,
        requestHistory: DarkbloomRequestHistory? = nil, cooling: DarkbloomCooling? = nil,
        latestRelease: DarkbloomRelease? = nil
    ) {
        isBreakUIFixture = true; runtime = .connected
        self.found = found; self.snapshot = snapshot; self.pricing = pricing
        self.cloudEarnings = cloudEarnings; self.setup = setup; self.alsoServe = alsoServe
        self.lastHeartbeat = lastHeartbeat; self.connectedSince = connectedSince
        self.diagnosticTitle = diagnosticTitle; self.diagnosticOutput = diagnosticOutput
        self.hardwareTopology = hardwareTopology
        self.hardwareSample = hardwareSample
        self.network = network
        self.insights = insights
        self.requestHistory = requestHistory
        self.cooling = cooling
        self.latestRelease = latestRelease
    }
    #endif

    public init(parts: Parts) { self.parts = parts; self.chosenModelID = parts.loadChosenModel() }

    public var state: State {
        guard parts.systemFits() else { return .unsupported }
        switch runtime {
        case .looking: return .looking
        case .missing: return failure.map(State.failed) ?? .notSetUp
        case .outdated(let v): return failure.map(State.failed) ?? .needsUpdate(version: v)
        case .refused(let f): return .failed(f)
        case .offline: return failure.map(State.failed) ?? .notConnected
        case .connecting: return .connecting
        case .connected: break
        }
        guard let snapshot else { return .connecting }
        if let failure { return .failed(failure) }
        if starting { return .loading }
        let running = snapshot.operations.first { $0.state == "running" }
        if running?.action == "stop" || snapshot.state == "draining" { return .stopping }
        if running?.action == "switch" { return .loading }
        if let running, running.action == "download", running.model == recommended?.id { return .downloading(running.progress) }
        switch snapshot.state {
        case "starting": return .loading
        case "running":
            let autopilotReady = snapshot.autopilot?.enabled == true && snapshot.providerStatus == "online"
            let ready = setup.job?.mode == .onlyMe ? snapshot.endpoint != nil
                : (snapshot.models.contains { $0.serving && ($0.loaded || $0.registration == "routable") }
                   || autopilotReady
                   || (snapshot.endpoint != nil && snapshot.providerStatus == "online"))
            return ready ? .serving : .loading
        case "stopped":
            if setup.job?.mode == .onlyMe, setup.job?.running == true { return .loading }
            return recommended?.downloaded == true ? .stopped : .noModel
        case "stale": return .failed(DarkbloomFailure("Status out of date", detail: "Darkbloom still serves, but its report is old."))
        default: return .failed(DarkbloomFailure("Unknown state", detail: "Darkbloom reports \(snapshot.state), which Cloak doesn't know."))
        }
    }

    public var isOn: Bool {
        guard let snapshot else { return false }
        return starting || ["starting", "running", "draining", "stale"].contains(snapshot.state) || setup.job?.running == true
    }

    public func isModelServing(_ model: DarkbloomSnapshot.Model) -> Bool {
        isOn && (model.serving || setup.job?.models.contains(model.id) == true)
    }

    public var version: String? { found?.version }
    public var updateAvailableVersion: String? { latestRelease?.version.flatMap { Darkbloom.isUpdateAvailable(installed: found?.version, latest: $0) ? $0 : nil } }
    public var isUpdating: Bool { snapshot?.operations.contains { $0.state == "running" && $0.action == "update" } == true }
    public var pairSummary: String? {
        guard let pair = snapshot?.pair else { return nil }
        let parts = [pair.state.map { $0.replacingOccurrences(of: "_", with: " ").capitalized } ?? "Paired", pair.model, pair.leads.map { $0 ? "Leader" : "Follower" }]
        return parts.compactMap { s in s.flatMap { $0.isEmpty ? nil : $0 } }.joined(separator: " · ")
    }

    public var hostChipName: String {
        let fromSnap = snapshot?.machine?.chip?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if !fromSnap.isEmpty { return fromSnap }
        let fromHW = hardwareTopology?.chip.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return !fromHW.isEmpty ? fromHW : Darkbloom.hostChipBrand()
    }

    public func chipDailyEarning(for modelID: String) -> DarkbloomNetwork.ChipEarning? {
        network?.chipEarning(for: modelID, chip: hostChipName)
    }

    public var eligibleModels: [DarkbloomSnapshot.Model] {
        guard let snapshot, let room else { return [] }
        return snapshot.models.filter { m in
            guard m.network && m.eligible && !rejectedModelIDs.contains(m.id) else { return false }
            if let caps = requiredCapabilities[m.id], !parts.hostSupports(caps) { return false }
            return Self.need(m).map { $0 <= room } == true
        }.sorted { l, r in
            let lc = chipDailyEarning(for: l.id)?.medianMicroUsdPerMachineDay ?? 0
            let rc = chipDailyEarning(for: r.id)?.medianMicroUsdPerMachineDay ?? 0
            if lc != rc { return lc > rc }
            if pricing != nil { let ls = earningScore(for: l), rs = earningScore(for: r); if abs(ls - rs) > 0.0001 { return ls > rs } }
            let ln = Self.need(l) ?? 0, rn = Self.need(r) ?? 0
            if abs(ln - rn) > 0.01 { return ln > rn }
            return l.displayName.localizedCaseInsensitiveCompare(r.displayName) == .orderedAscending
        }
    }

    public var isRankedByChipEarnings: Bool {
        eligibleModels.contains { (chipDailyEarning(for: $0.id)?.medianMicroUsdPerMachineDay ?? 0) > 0 }
    }

    public var servingMode: ServingMode { linking != nil ? .network : (isOn ? (alsoServe ? .network : .localOnly) : .off) }
    public var topEarnerID: String? { eligibleModels.first?.id }
    public func price(for model: DarkbloomSnapshot.Model) -> DarkbloomPricing.Price? { pricing?.price(for: model.id) }
    private func earningScore(for model: DarkbloomSnapshot.Model) -> Double { pricing.map { $0.price(for: model.id)?.earningScore ?? $0.fallbackEarningScore } ?? 0 }

    public var recommended: DarkbloomSnapshot.Model? {
        let f = eligibleModels; guard !f.isEmpty else { return nil }
        return chosenModelID.flatMap { id in f.first { $0.id == id } } ?? f.first { isModelServing($0) || $0.loaded } ?? f.first(where: \.downloaded) ?? f.first
    }

    public func selectModel(_ id: String) { chosenModelID = id; needsModelNotice = false; parts.saveChosenModel(id) }
    public func activeDownload(for modelID: String) -> DarkbloomSnapshot.Operation? {
        snapshot?.operations.first { $0.state == "running" && $0.action == "download" && $0.model == modelID }
    }

    private static func need(_ model: DarkbloomSnapshot.Model) -> Double? { model.memoryGb ?? model.sizeGb }
    public var hardwareRoom: Double? { snapshot?.memory.pinBudgetGb.map { $0 - Double(cloakMemory) / 1_073_741_824 } }
    public var room: Double? { hardwareRoom.map { ServingQoS.effectiveIdleRAMBudgetGB(policy: parts.qosPolicy(), hardwareRoomGB: $0) } }
    public var selectedModelMemoryGB: Double? { recommended.flatMap(Self.need) }
    public var supportsComputeCap: Bool { found?.flags.contains(Darkbloom.computeCapFlag) == true }
    public var resourcePolicyNeedsApply: Bool {
        guard isOn && alsoServe else { return false }
        let p = parts.qosPolicy(), cap = supportsComputeCap
        if let applied = appliedLaunchSignature { return applied != p.launchFlagSignature(supportsComputeCap: cap) }
        guard let job = setup.job, let liveInUse = job.allowWhileInUse else { return false }
        let wantInUse = ServingQoS.shouldServeWhileInUse(policy: p, modelMemoryGB: selectedModelMemoryGB)
        return liveInUse != wantInUse || (!wantInUse && job.meFirstIdleMinutes.map { $0 != p.idleAfterMinutes } == true) || (cap && (job.computePercent ?? 100) != (wantInUse ? p.inUseComputePercent : p.idleComputePercent))
    }
    public var cloakMemory: UInt64 { parts.cloakMemory() }

    public var startBlock: String? {
        guard let found, let snapshot else { return "Not connected" }
        guard found.flags.isSuperset(of: Darkbloom.startNeeds(alsoServe: alsoServe)) else { return "Needs a newer Darkbloom" }
        guard let recommended else { return snapshot.catalogError == nil ? "No model fits" : "Model list unavailable" }
        return recommended.downloaded ? nil : "Download above"
    }

    private var download: DarkbloomSnapshot.Operation? { snapshot?.operations.first { $0.state == "running" && $0.action == "download" && $0.cancellable } }
    public var linking: DarkbloomSnapshot.Link? {
        snapshot?.operations.contains(where: { $0.state == "running" && ($0.action == "link" || $0.action == "account-signin") }) == true ? snapshot?.link : nil
    }

    public var changes: [Change] {
        var out: [Change] = []
        if let job = setup.job, job.loaded, job.mode == .network, !alsoServe { out.append(.network) }
        if let bind = setup.listens ?? setup.job?.bind, !DarkbloomSetup.loopback(bind) { out.append(.open) }
        if let route = setup.route, route != "this-mac" { out.append(.forwards) }
        return out
    }

    public var reach: Reach {
        guard let listens = setup.listens, let route = setup.route else { return .unknown }
        return DarkbloomSetup.loopback(listens) ? (route == "this-mac" ? .thisMac : .forwards) : .beyond
    }

    public var canAlsoServe: Bool { found?.flags.contains("--me-first") == true }
    public var connected: Bool { switch runtime { case .connected, .connecting, .looking: snapshot != nil; default: false } }

    // MARK: Actions

    public func open() {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if isBreakUIFixture { isWindowOpen = true; return }
        #endif
        guard parts.systemFits() else { return }
        isWindowOpen = true
        refreshPricing()
        if isFollowing { switch runtime { case .connected, .connecting, .looking: return; default: break } }
        failure = nil
        follow { await self.look(ensuring: false) }
    }

    private func refreshPricing() {
        pricingTask?.cancel()
        guard networkServingAllowed else { pricingTask = nil; return }
        pricingTask = Task { if let f = await parts.fetchPricing(), !Task.isCancelled { pricing = f } }
    }
    private func refreshCapabilities(binary: URL) { capabilitiesTask?.cancel(); capabilitiesTask = Task { let c = await parts.fetchCapabilities(binary); if !Task.isCancelled { requiredCapabilities = c } } }

    public func refreshModels() {
        guard !refreshingModels else { return }
        guard let found, let control = found.control else { modelRefreshError = "Couldn’t refresh the model list. Darkbloom is disconnected."; return }
        refreshingModels = true; modelRefreshError = nil; pricingTask?.cancel(); capabilitiesTask?.cancel()
        let prevBeat = lastHeartbeat, allowNet = networkServingAllowed
        modelRefreshTask = Task {
            defer { if !Task.isCancelled { refreshingModels = false; modelRefreshTask = nil } }
            async let rates: DarkbloomPricing? = allowNet ? parts.fetchPricing() : nil
            async let caps = parts.fetchCapabilities(found.binary)
            async let net: DarkbloomNetwork? = allowNet ? (try? await control.network()) : nil
            let updated = try? await control.state()
            let (newRates, newCaps, newNet) = await (rates, caps, net)
            guard !Task.isCancelled else { return }
            let catalogRead = updated?.protocol == 1 && updated?.version == found.version && updated?.catalogError == nil
            if catalogRead, let updated, lastHeartbeat == prevBeat { snapshot?.models = updated.models; snapshot?.memory = updated.memory; snapshot?.catalogError = nil }
            if catalogRead, !newCaps.isEmpty { requiredCapabilities = newCaps }
            if allowNet, networkServingAllowed {
                if let newRates {
                    pricing = newRates
                }
                if let newNet {
                    network = newNet
                    lastNetworkAt = .now
                }
            }
            if !catalogRead { modelRefreshError = "Couldn’t refresh Darkbloom’s model list." }
            else if allowNet && newRates == nil && newNet == nil { modelRefreshError = "Couldn’t refresh Darkbloom’s payout rates." }
        }
    }

    public func refreshEarnings(force: Bool = false) {
        guard networkServingAllowed, let control = found?.control, snapshot?.linked == true else {
            cloudEarnings = nil
            cloudEarningsError = nil
            refreshingEarnings = false
            lastEarningsKey = nil
            lastEarningsAt = nil
            return
        }
        let revKey = "\(snapshot?.accountRevision ?? "")|\(snapshot?.resourceRevision ?? "")"
        if !force, lastEarningsKey == revKey, let at = lastEarningsAt, Date.now.timeIntervalSince(at) < 30 {
            return
        }
        lastEarningsKey = revKey
        lastEarningsAt = .now
        earningsTask?.cancel()
        earningsGeneration &+= 1
        let gen = earningsGeneration
        refreshingEarnings = true
        earningsTask = Task {
            defer {
                if self.earningsGeneration == gen {
                    self.refreshingEarnings = false
                }
            }
            do throws(DarkbloomError) {
                let fetched = try await control.cloud()
                guard !Task.isCancelled, self.earningsGeneration == gen, self.networkServingAllowed else {
                    return
                }
                cloudEarnings = fetched
                cloudEarningsError = fetched.error
                earningsUpdatedAt = .now
            } catch {
                guard !Task.isCancelled, self.earningsGeneration == gen, self.networkServingAllowed else {
                    return
                }
                if case .refused(let reason) = error {
                    cloudEarningsError = reason
                } else {
                    cloudEarningsError = "Couldn't refresh earnings right now."
                }
            }
        }
    }

    public func signInAccount() {
        guard networkServingAllowed else {
            return
        }
        failure = nil
        ask(.accountSignIn, failing: "Couldn't sign in")
    }

    public func checkForUpdate(force: Bool = false) {
        guard networkServingAllowed, let control = found?.control, let installed = found?.version else { return }
        if !force, lastReleaseCheckedVersion == installed, let at = lastReleaseCheckedAt, Date.now.timeIntervalSince(at) < 3_600 { return }
        lastReleaseCheckedVersion = installed; lastReleaseCheckedAt = .now
        releaseTask?.cancel(); releaseGeneration &+= 1; let gen = releaseGeneration; checkingUpdate = true
        releaseTask = Task {
            defer { if self.releaseGeneration == gen { self.checkingUpdate = false } }
            if let fetched = try? await control.release(), !Task.isCancelled, self.releaseGeneration == gen, self.networkServingAllowed, fetched.version != nil { latestRelease = fetched }
        }
    }

    private func askFromCloak(_ action: DarkbloomAction, failing words: String) {
        guard found?.control != nil else { return }
        lastCloakActionAt = .now; lastChangeFromCLI = false; ask(action, failing: words)
    }

    public func setHardwareTelemetryActive(_ active: Bool) {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if isBreakUIFixture {
            return
        }
        #endif
        hardwareTelemetryWanted = active
        guard active, isWindowOpen, let control = found?.control else {
            hardwareTask?.cancel()
            hardwareTask = nil
            hardwareGeneration &+= 1
            return
        }
        guard hardwareTask == nil else {
            return
        }
        hardwareGeneration &+= 1
        let gen = hardwareGeneration
        hardwareTask = Task {
            defer {
                if self.hardwareGeneration == gen {
                    self.hardwareTask = nil
                }
            }
            if let hw = try? await control.hardware(), !Task.isCancelled, self.hardwareGeneration == gen {
                hardwareTopology = hw.topology
                if let sample = hw.sample {
                    hardwareSample = sample
                }
            }
            while !Task.isCancelled, self.hardwareGeneration == gen, self.hardwareTelemetryWanted, self.isWindowOpen {
                do {
                    for try await sample in control.hardwareEvents() {
                        guard !Task.isCancelled, self.hardwareGeneration == gen else {
                            return
                        }
                        hardwareSample = sample
                    }
                    try? await Task.sleep(for: .seconds(1))
                } catch {
                    try? await Task.sleep(for: parts.reconnectDelay)
                }
            }
        }
    }

    public func refreshNetwork(force: Bool = false) {
        guard networkServingAllowed, let control = found?.control else {
            return
        }
        if !force, let at = lastNetworkAt, Date.now.timeIntervalSince(at) < 300 {
            return
        }
        lastNetworkAt = .now
        networkTask?.cancel()
        networkGeneration &+= 1
        let gen = networkGeneration
        networkTask = Task {
            if let fetched = try? await control.network(), !Task.isCancelled, self.networkGeneration == gen, self.networkServingAllowed {
                network = fetched
            }
        }
    }

    public func setInsightsWindow(_ window: InsightsWindow) {
        guard insightsWindow != window else {
            return
        }
        insightsWindow = window
        refreshInsights(force: true)
    }

    public func refreshInsights(force: Bool = false) {
        guard networkServingAllowed, let control = found?.control, snapshot?.linked == true else {
            insights = nil
            insightsError = nil
            refreshingInsights = false
            return
        }
        let key = "\(insightsWindow.rawValue)|\(snapshot?.accountRevision ?? "")"
        if !force, lastInsightsKey == key, let at = lastInsightsAt, Date.now.timeIntervalSince(at) < 60 {
            return
        }
        lastInsightsKey = key
        lastInsightsAt = .now
        insightsTask?.cancel()
        insightsGeneration &+= 1
        let gen = insightsGeneration
        refreshingInsights = true
        insightsError = nil
        let win = insightsWindow.rawValue
        insightsTask = Task {
            defer {
                if self.insightsGeneration == gen {
                    self.refreshingInsights = false
                }
            }
            do throws(DarkbloomError) {
                let fetched = try await control.insights(win)
                guard !Task.isCancelled, self.insightsGeneration == gen, self.networkServingAllowed else {
                    return
                }
                insights = fetched
            } catch {
                guard !Task.isCancelled, self.insightsGeneration == gen else {
                    return
                }
                if case .refused(let reason) = error {
                    insightsError = reason
                } else {
                    insightsError = "Couldn't load insights right now."
                }
            }
        }
    }

    public func refreshRequestHistory(force: Bool = false) {
        guard let control = found?.control else {
            return
        }
        if !force, let at = lastHistoryAt, Date.now.timeIntervalSince(at) < 15 {
            return
        }
        lastHistoryAt = .now
        historyTask?.cancel()
        historyGeneration &+= 1
        let gen = historyGeneration
        refreshingHistory = true
        historyError = nil
        historyTask = Task {
            defer {
                if self.historyGeneration == gen {
                    self.refreshingHistory = false
                }
            }
            do throws(DarkbloomError) {
                let fetched = try await control.requestHistory()
                guard !Task.isCancelled, self.historyGeneration == gen else {
                    return
                }
                requestHistory = fetched
            } catch {
                guard !Task.isCancelled, self.historyGeneration == gen else {
                    return
                }
                if case .refused(let reason) = error {
                    historyError = reason
                } else {
                    historyError = "Request history is unavailable right now."
                }
            }
        }
    }

    public func refreshCooling(force: Bool = false) {
        guard let control = found?.control else {
            return
        }
        if !force, let at = lastCoolingAt, Date.now.timeIntervalSince(at) < 10 {
            return
        }
        lastCoolingAt = .now
        coolingTask?.cancel()
        coolingGeneration &+= 1
        let gen = coolingGeneration
        refreshingCooling = true
        coolingError = nil
        coolingTask = Task {
            defer {
                if self.coolingGeneration == gen {
                    self.refreshingCooling = false
                }
            }
            do throws(DarkbloomError) {
                let fetched = try await control.cooling()
                guard !Task.isCancelled, self.coolingGeneration == gen else {
                    return
                }
                cooling = fetched
                coolingError = fetched.error
            } catch {
                guard !Task.isCancelled, self.coolingGeneration == gen else {
                    return
                }
                if case .refused(let reason) = error {
                    coolingError = reason
                } else {
                    coolingError = "Cooling diagnostics unavailable."
                }
            }
        }
    }

    public func applyCooling(enabled: Bool, speed: Int? = nil, temperature: Int? = nil) {
        let clampedSpeed = speed.map { max(60, min(90, $0)) }
        let clampedTemp = temperature.map { max(40, min(90, $0)) }
        askFromCloak(.cooling(enabled: enabled, speed: clampedSpeed, temperature: clampedTemp), failing: "Couldn't update fan control")
    }

    public func applyNativeSettings(
        name: String? = nil,
        idleMinutes: Int? = nil,
        autoUpdate: Bool? = nil,
        schedule: DarkbloomSchedule? = nil,
        startupPreload: Bool? = nil
    ) {
        guard let cur = snapshot?.settings, let rev = cur.revision, !rev.isEmpty else {
            failure = DarkbloomFailure("Settings unavailable", detail: "Connect to Darkbloom first to save native settings.")
            return
        }
        let resolvedName = (name ?? cur.name ?? "this-mac").trimmingCharacters(in: .whitespacesAndNewlines)
        let finalName = resolvedName.isEmpty ? "this-mac" : String(resolvedName.prefix(80))
        askFromCloak(
            .settings(
                revision: rev,
                name: finalName,
                idleMinutes: max(0, idleMinutes ?? cur.idleMinutes ?? 60),
                autoUpdate: autoUpdate ?? cur.autoUpdate ?? true,
                schedule: schedule ?? cur.schedule,
                startupPreload: startupPreload ?? cur.startupPreload
            ),
            failing: "Couldn't save Darkbloom settings"
        )
    }

    public func enrollAutopilot(models: [String], pinned: [String] = [], downloads: [String]? = nil, endpoint: Bool = true) {
        guard networkServingAllowed, !models.isEmpty, snapshot?.pair == nil, found?.control != nil else {
            return
        }
        let selectedBytes = models.compactMap { id in snapshot?.models.first { $0.id == id } }.map(Self.estimatedBytes(for:)).max() ?? (4 * 1_073_741_824)
        let pinnedSet = pinned.filter { models.contains($0) }
        Task {
            if activeWorkLeaseId == nil || selectedBytes > leasedModelBytes {
                switch await parts.acquireWorkLease(selectedBytes) {
                case .success(let leaseId):
                    guard self.networkServingAllowed, !Task.isCancelled else {
                        self.parts.releaseWorkLease(leaseId)
                        return
                    }
                    activeWorkLeaseId = leaseId
                    leasedModelBytes = selectedBytes
                case .failure(let denial):
                    failure = DarkbloomFailure("Cannot start Autopilot right now", detail: denial.message)
                    return
                }
            }
            guard self.networkServingAllowed, !Task.isCancelled else {
                return
            }
            alsoServe = true
            askFromCloak(.autopilot(models: models, pinned: pinnedSet, downloads: downloads, endpoint: endpoint), failing: "Couldn't enable Autopilot")
        }
    }

    public func toggleAutopilotPin(_ modelID: String) {
        guard let ap = snapshot?.autopilot, ap.enabled else {
            return
        }
        let isPinned = ap.pinned.contains(modelID)
        if !isPinned {
            let isDownloaded = snapshot?.models.first(where: { $0.id == modelID })?.downloaded == true
            guard networkServingAllowed || isDownloaded else {
                return
            }
        }
        askFromCloak(
            isPinned ? .autopilotUnpin([modelID]) : .autopilotPin([modelID]),
            failing: isPinned ? "Couldn't unpin model" : "Couldn't pin model"
        )
    }

    public func disableAutopilot() {
        askFromCloak(.autopilotDisable, failing: "Couldn't disable Autopilot")
    }

    public func refreshAutopilotModels() {
        guard networkServingAllowed else {
            return
        }
        askFromCloak(.autopilotModels, failing: "Couldn't refresh Autopilot pool")
    }

    public func installVerifiedRuntime() {
        guard networkServingAllowed, parts.systemFits(), installTask == nil else {
            return
        }
        failure = nil
        installProgress = .checking
        installTask = Task { [weak self] in
            defer { self?.installTask = nil }
            do throws(DarkbloomFailure) {
                let ver = try await DarkbloomInstaller.installVerified(
                    canCommit: { [weak self] in self?.networkServingAllowed == true },
                    progress: { [weak self] step in self?.installProgress = step }
                )
                guard !Task.isCancelled, let self, self.networkServingAllowed else {
                    return
                }
                self.installProgress = .installed(ver)
                self.connect()
            } catch {
                guard !Task.isCancelled, let self else {
                    return
                }
                self.installProgress = nil
                self.failure = error
            }
        }
    }

    public func updateRuntime() { if networkServingAllowed, !isUpdating { askFromCloak(.update, failing: "Update failed") } }
    public func setAutopilotPaused(_ paused: Bool) {
        guard paused || networkServingAllowed else { return }
        askFromCloak(paused ? .autopilotPause : .autopilotResume, failing: paused ? "Couldn't pause Autopilot" : "Couldn't resume Autopilot")
    }
    public func switchModel() {
        guard startBlock == nil, let model = recommended else { return }
        let policy = parts.qosPolicy(), targetBytes = Self.estimatedBytes(for: model)
        let wantInUse = ServingQoS.shouldServeWhileInUse(policy: policy, modelMemoryGB: Self.need(model))
        let qosMatches = setup.job?.allowWhileInUse == wantInUse
            && (!supportsComputeCap || (setup.job?.computePercent ?? 100) == (wantInUse ? policy.inUseComputePercent : policy.idleComputePercent))
        let currentBytes = snapshot?.models.filter { isModelServing($0) }.map(Self.estimatedBytes(for:)).max() ?? 0
        let leaseCovers = activeWorkLeaseId != nil && targetBytes <= leasedModelBytes && targetBytes <= currentBytes
        if changes.isEmpty, !resourcePolicyNeedsApply, qosMatches, leaseCovers, snapshot?.state == "running", setup.job?.mode != .onlyMe, found?.control != nil {
            askFromCloak(.switchModels([model.id]), failing: "Couldn't switch model")
        } else { start() }
    }

    private static func estimatedBytes(for model: DarkbloomSnapshot.Model) -> UInt64 {
        UInt64(max(1.0, need(model) ?? 4.0) * 1_073_741_824)
    }

    public func close() {
        #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
        if isBreakUIFixture { isWindowOpen = false; return }
        #endif
        isWindowOpen = false; isFollowing = false; refreshingModels = false; refreshingEarnings = false
        checkingUpdate = false
        runningDiagnostic = false
        refreshingInsights = false
        refreshingHistory = false
        refreshingCooling = false
        modelRefreshError = nil
        shownKey = nil
        hardwareTelemetryWanted = false
        earningsGeneration &+= 1
        releaseGeneration &+= 1
        diagnosticGeneration &+= 1
        hardwareGeneration &+= 1
        networkGeneration &+= 1
        insightsGeneration &+= 1
        historyGeneration &+= 1
        coolingGeneration &+= 1
        for t in [following, pricingTask, capabilitiesTask, modelRefreshTask, earningsTask, releaseTask, diagnosticTask, hardwareTask, networkTask, insightsTask, historyTask, coolingTask] { t?.cancel() }
        following = nil
        pricingTask = nil
        capabilitiesTask = nil
        modelRefreshTask = nil
        earningsTask = nil
        releaseTask = nil
        diagnosticTask = nil
        hardwareTask = nil
        networkTask = nil
        insightsTask = nil
        historyTask = nil
        coolingTask = nil
        if isMonitoringQoS { rescheduleQoSBoundaryTimer() }
    }

    public func connect() { failure = nil; follow { await self.look(ensuring: true) } }

    public func start() {
        guard startBlock == nil, let found, let model = recommended else { return }
        let estimatedBytes = Self.estimatedBytes(for: model)
        startTask?.cancel(); startGeneration &+= 1; let gen = startGeneration
        failure = nil; lastCloakActionAt = .now; lastChangeFromCLI = false; starting = true
        let policy = parts.qosPolicy(), cap = supportsComputeCap
        let allowInUse = ServingQoS.shouldServeWhileInUse(policy: policy, modelMemoryGB: Self.need(model))
        let args = Darkbloom.startArguments(
            model: model.id, alsoServe: alsoServe, allowWhileInUse: allowInUse,
            meFirstIdleMinutes: policy.idleAfterMinutes, computePercent: cap ? (allowInUse ? policy.inUseComputePercent : policy.idleComputePercent) : nil, availableFlags: found.flags)
        appliedLaunchSignature = policy.launchFlagSignature(supportsComputeCap: cap)
        startTask = Task {
            let acquiredLeaseId: UInt64
            if let existing = activeWorkLeaseId, estimatedBytes <= leasedModelBytes {
                acquiredLeaseId = existing
            } else {
                switch await parts.acquireWorkLease(estimatedBytes) {
                case .success(let leaseId):
                    guard self.startGeneration == gen, !Task.isCancelled else {
                        self.parts.releaseWorkLease(leaseId)
                        return
                    }
                    activeWorkLeaseId = leaseId; leasedModelBytes = estimatedBytes
                    acquiredLeaseId = leaseId
                case .failure(let denial):
                    if self.startGeneration == gen {
                        starting = false
                        failure = DarkbloomFailure("Cannot start Darkbloom right now", detail: denial.message)
                    }
                    return
                }
            }
            var keepLease = false
            defer {
                if !keepLease, self.startGeneration == gen, !self.parts.isDaemonAlive() {
                    self.releaseWorkLeaseIfHeld(expectedLeaseId: acquiredLeaseId)
                }
                if self.startGeneration == gen { starting = false }
            }
            do throws(DarkbloomFailure) {
                try await parts.run(found.binary, args, "Couldn't start")
                guard self.startGeneration == gen, !Task.isCancelled else { return }
                let refreshed = await parts.readSetup(snapshot?.endpoint != nil)
                guard self.startGeneration == gen, !Task.isCancelled else { return }
                self.setup = refreshed; self.lastSetupReadAt = .now
                keepLease = (refreshed.job?.running != false)
            } catch {
                if self.startGeneration == gen, !Task.isCancelled { failure = error }
            }
        }
    }

    private func resetStartState() { startTask?.cancel(); startGeneration &+= 1; starting = false; lastCloakActionAt = .now; lastChangeFromCLI = false; lastSetupReadAt = nil }
    public func stop() {
        appliedLaunchSignature = nil
        resetStartState()
        if found?.control == nil && !parts.isDaemonAlive() {
            releaseWorkLeaseIfHeld()
        }
        ask(.stop, failing: "Couldn't stop")
    }

    /// Stops Darkbloom and awaits confirmation that compute has stopped before releasing
    /// the MemoryGovernor work lease. Returns `false` (preserving the lease) on failure, timeout, or cancel.
    public func stopAndConfirm(
        expectedLeaseId: UInt64? = nil,
        timeout: Duration = .seconds(8)
    ) async -> Bool {
        appliedLaunchSignature = nil
        resetStartState()
        guard let control = found?.control ?? (try? parts.discoverControl()) else {
            if parts.isDaemonAlive() { return false }
            releaseWorkLeaseIfHeld(expectedLeaseId: expectedLeaseId)
            return true
        }
        do throws(DarkbloomError) {
            _ = try await control.act(.stop)
        } catch {
            failure = DarkbloomFailure("Couldn't stop", detail: error.reason)
            return false
        }
        let deadline = ContinuousClock.now + timeout
        while !Task.isCancelled {
            if let snap = try? await control.state() {
                if !["starting", "running", "draining"].contains(snap.state) {
                    snapshot = snap
                    releaseWorkLeaseIfHeld(expectedLeaseId: expectedLeaseId)
                    return true
                }
            } else if !parts.isDaemonAlive() {
                releaseWorkLeaseIfHeld(expectedLeaseId: expectedLeaseId)
                return true
            }
            if ContinuousClock.now >= deadline { return false }
            try? await Task.sleep(for: .milliseconds(250))
        }
        return false
    }

    public func stopNetworkServingForQuit() async {
        let p = parts.qosPolicy(); guard p.pauseOnBattery || p.pauseOnHighThermal || p.quietHoursEnabled else { return }
        var servingNet = alsoServe || setup.job?.mode == .both || setup.job?.mode == .network
        if !servingNet, setup.job == nil, parts.isDaemonAlive() { let s = await parts.readSetup(false); servingNet = s.job?.mode == .both || s.job?.mode == .network }
        guard servingNet else { return }
        _ = await stopAndConfirm(timeout: .seconds(3))
    }
    public func downloadModel(_ id: String? = nil) {
        guard networkServingAllowed, let target = id ?? recommended?.id else {
            return
        }
        selectModel(target)
        ask(.download(model: target), failing: "Download failed")
    }
    public func cancelDownload(_ operationID: String? = nil) { guard let targetID = operationID ?? download?.id else { return }; ask(.cancel(operation: targetID), failing: "Couldn't cancel") }
    public func removeModel(_ id: String? = nil) { guard let target = id ?? recommended?.id else { return }; ask(.remove(model: target), failing: "Couldn't remove") }
    private func cancelRunningLink() { if let link = snapshot?.operations.first(where: { $0.state == "running" && $0.action == "link" }) { ask(.cancel(operation: link.id), failing: "Couldn't cancel") } }

    public func setServingMode(_ target: ServingMode) {
        failure = nil; needsModelNotice = false; pausedByQoS = false; lastCloakActionAt = .now; lastChangeFromCLI = false
        switch target {
        case .off: alsoServe = false; cancelRunningLink(); if isOn || starting { stop() }
        case .localOnly:
            guard recommended?.downloaded == true else { alsoServe = false; needsModelNotice = true; return }
            cancelRunningLink(); alsoServe = false; start()
        case .network:
            guard canAlsoServe, networkServingAllowed else { return }
            guard recommended?.downloaded == true else { alsoServe = false; needsModelNotice = true; return }
            alsoServe = true
            if snapshot?.linked == false { ask(.link, failing: "Couldn't link"); return }
            start()
        }
        if isMonitoringQoS { rescheduleQoSBoundaryTimer() }
    }

    public func continueInBrowser() { guard let url = linking.flatMap({ URL(string: $0.url) }), url.scheme == "https" else { return }; parts.openURL(url) }
    public func key() async -> String? { try? await found?.control?.endpointKey() }
    public func showKey() async { let k = await key(); if isWindowOpen { shownKey = k } }
    public func hideKey() { shownKey = nil }

    public func runDiagnostic(_ subcommand: String) {
        guard !runningDiagnostic, let binary = found?.binary else { return }
        diagnosticTask?.cancel()
        diagnosticGeneration &+= 1
        let gen = diagnosticGeneration
        runningDiagnostic = true
        diagnosticTitle = "darkbloom \(subcommand)"
        diagnosticOutput = nil
        diagnosticTask = Task {
            let captured = await parts.capture(binary, [subcommand]).trimmingCharacters(in: .whitespacesAndNewlines)
            guard !Task.isCancelled, self.diagnosticGeneration == gen else { return }
            diagnosticOutput = captured
            runningDiagnostic = false
            diagnosticTask = nil
        }
    }
    public func clearDiagnostic() { diagnosticTitle = nil; diagnosticOutput = nil }

    public var localEndpointURL: URL? {
        guard let raw = snapshot?.endpoint?.baseUrl, !raw.isEmpty else { return nil }
        guard var url = URL(string: raw.hasPrefix("http://") || raw.hasPrefix("https://") ? raw : "http://\(raw)") else { return nil }
        if url.path == "/v1" { url.deleteLastPathComponent() }
        return url
    }

    public var activeServingModelIDs: [String] {
        guard let snapshot else { return [] }
        return snapshot.models.filter { $0.serving && $0.loaded }.map(\.id) + snapshot.models.filter { $0.serving && !$0.loaded && $0.registration == "routable" }.map(\.id)
    }

    public func recordLocalHandoff(_ note: String) { lastHandoffNote = note }
    public func beginLocalPriorityBurst(reason: String) {
        localBurstResumeTask?.cancel(); localBurstResumeTask = nil; lastHandoffNote = reason
        if alsoServe, isOn, !localBurstYielded { localBurstYielded = true; stop() }
    }
    public func enforceSecurityProfile(allowsNetworkServing: Bool) {
        networkServingAllowed = allowsNetworkServing
        guard !allowsNetworkServing else { return }
        localBurstResumeTask?.cancel(); localBurstResumeTask = nil
        pricingTask?.cancel(); pricingTask = nil
        earningsTask?.cancel()
        earningsTask = nil
        earningsGeneration &+= 1
        refreshingEarnings = false
        cloudEarnings = nil
        cloudEarningsError = nil
        lastEarningsKey = nil
        lastEarningsAt = nil
        releaseTask?.cancel()
        releaseTask = nil
        releaseGeneration &+= 1
        checkingUpdate = false
        latestRelease = nil
        lastReleaseCheckedAt = nil
        lastReleaseCheckedVersion = nil
        networkTask?.cancel()
        networkTask = nil
        networkGeneration &+= 1
        network = nil
        lastNetworkAt = nil
        insightsTask?.cancel()
        insightsTask = nil
        insightsGeneration &+= 1
        insights = nil
        insightsError = nil
        refreshingInsights = false
        lastInsightsAt = nil
        installTask?.cancel()
        installTask = nil
        installProgress = nil
        let wasNetwork = (servingMode == .network)
        let hadNetworkIntent = alsoServe || wasNetwork || pausedByQoS || localBurstYielded
        alsoServe = false; pausedByQoS = false; localBurstYielded = false
        if wasNetwork, recommended?.downloaded == true, startBlock == nil {
            setServingMode(.localOnly)
        } else if hadNetworkIntent, isOn || starting {
            stop()
        } else if found?.control == nil, parts.isDaemonAlive() {
            Task { @MainActor [weak self] in
                guard let self else { return }
                let s = await self.parts.readSetup(false)
                if s.job?.mode == .both || s.job?.mode == .network {
                    _ = await self.stopAndConfirm(timeout: .seconds(5))
                }
            }
        }
    }

    public func endLocalPriorityBurst(resumeAfterSeconds: Double = 30) {
        guard localBurstYielded else { return }
        localBurstResumeTask?.cancel()
        localBurstResumeTask = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(max(1, resumeAfterSeconds)))
            guard let self, !Task.isCancelled, self.localBurstYielded else { return }
            self.localBurstYielded = false
            var condition = self.parts.hostCondition()
            if condition.selectedModelMemoryGB == nil { condition.selectedModelMemoryGB = self.selectedModelMemoryGB }
            if case .pause = ServingQoS.evaluate(policy: self.parts.qosPolicy(), condition: condition) {
                self.pausedByQoS = true; return
            }
            self.lastHandoffNote = "Resumed Darkbloom Earn after local coding burst."
            if self.alsoServe, !self.pausedByQoS, !self.isOn, self.startBlock == nil { self.start() }
        }
    }

    // MARK: QoS

    private var isDrainingStop: Bool { snapshot?.state == "draining" || snapshot?.operations.contains { $0.state == "running" && $0.action == "stop" } == true }

    private func applyQoSDecision() -> (shouldPause: Bool, deferredDrain: Bool) {
        var condition = parts.hostCondition()
        if condition.selectedModelMemoryGB == nil { condition.selectedModelMemoryGB = selectedModelMemoryGB }
        lastHostCondition = condition
        let policy = parts.qosPolicy(), decision = ServingQoS.evaluate(policy: policy, condition: condition); qosDecision = decision
        switch decision {
        case .pause: if alsoServe, isOn, !pausedByQoS { pausedByQoS = true; return (true, false) }
        case .allow:
            if alsoServe, isOn, !starting, !pausedByQoS, setup.job?.allowWhileInUse == true,
               !ServingQoS.shouldServeWhileInUse(policy: policy, modelMemoryGB: selectedModelMemoryGB),
               ServingQoS.isMacIdle(policy: policy, condition: condition) == false { pausedByQoS = true; return (true, false) }
            if pausedByQoS {
                if isDrainingStop { if isMonitoringQoS { rescheduleQoSBoundaryTimer(overrideDelay: parts.reconnectDelay) }; return (false, true) }
                pausedByQoS = false; if alsoServe, !localBurstYielded, !isOn, startBlock == nil { start() }
            }
        }
        return (false, false)
    }

    public func evaluateQoS() {
        let (shouldPause, deferred) = applyQoSDecision()
        if shouldPause { if found?.control == nil { pausedByQoS = false } else { stop() } }
        if !deferred, isMonitoringQoS { rescheduleQoSBoundaryTimer() }
    }

    public func startBackgroundQoSMonitoring(signals: AsyncStream<Void>, now: @escaping @Sendable () -> Date = { .now }) {
        guard parts.systemFits() else { return }
        stopBackgroundQoSMonitoring(); isMonitoringQoS = true; qosNow = now
        qosMonitorTask = Task { @MainActor [weak self] in
            guard let self else { return }; self.handleHostConditionChange()
            for await _ in signals { guard !Task.isCancelled else { break }; self.handleHostConditionChange() }
        }
    }

    public func stopBackgroundQoSMonitoring() {
        isMonitoringQoS = false; qosReconcilePending = false
        for t in [qosMonitorTask, qosBoundaryTask, qosReconcileTask] { t?.cancel() }
        qosMonitorTask = nil; qosBoundaryTask = nil; qosReconcileTask = nil
    }

    public func handleHostConditionChange() {
        guard parts.systemFits() else { return }
        if qosReconcileTask != nil { qosReconcilePending = true; return }
        qosReconcileTask = Task { @MainActor [weak self] in
            while let self, !Task.isCancelled { self.qosReconcilePending = false; await self.reconcileQoSOnce(); if !self.qosReconcilePending { break } }
            self?.qosReconcileTask = nil
        }
    }

    private func reconcileQoSOnce() async {
        if isFollowing { evaluateQoS(); return }
        guard pausedByQoS || parts.isDaemonAlive() else {
            let cond = parts.hostCondition(); lastHostCondition = cond; qosDecision = ServingQoS.evaluate(policy: parts.qosPolicy(), condition: cond)
            if isMonitoringQoS { rescheduleQoSBoundaryTimer() }; return
        }
        await refreshSnapshotOnce(); guard !Task.isCancelled else { return }
        let (shouldPause, deferred) = applyQoSDecision()
        var retryPause = false
        if shouldPause, !(await stopForQoS()) { pausedByQoS = false; retryPause = true }
        if !deferred, isMonitoringQoS { rescheduleQoSBoundaryTimer(overrideDelay: retryPause ? parts.reconnectDelay : nil) }
    }

    private func syncAlsoServe(snapshot: DarkbloomSnapshot, setup: DarkbloomSetup) -> Bool {
        let active = ["starting", "running", "draining"].contains(snapshot.state) || setup.job?.running == true
        let live = networkServingAllowed && active && (setup.job?.mode == .both || setup.job?.mode == .network)
        if alsoServe != live { alsoServe = live }
        if !active && !starting { releaseWorkLeaseIfHeld() }
        return active
    }

    private func refreshSnapshotOnce() async {
        var freshSnapshot: DarkbloomSnapshot?
        do throws(DarkbloomFailure) {
            if found == nil || found?.control == nil {
                guard let ready = try await resolveFind() else { return }
                found = ready
                if ready.control == nil, parts.isDaemonAlive(), let (_, snap) = try await reverifyRuntime(ensuring: true) {
                    freshSnapshot = snap
                } else {
                    freshSnapshot = ready.snapshot
                }
            }
            if freshSnapshot == nil, let control = found?.control {
                if let snap = try? await control.state(), snap.version == found?.version { freshSnapshot = snap }
                else if let (ctrl, snap) = try await probeOrReverify(ensuring: false) { found?.control = ctrl; freshSnapshot = snap }
                else { return }
            }
        } catch {
            guard !Task.isCancelled else { return }
            found = nil; snapshot = nil; runtime = .refused(error); return
        }
        guard let freshSnapshot, !Task.isCancelled else { return }
        let freshSetup = await parts.readSetup(freshSnapshot.endpoint != nil); guard !Task.isCancelled else { return }
        setup = freshSetup; snapshot = freshSnapshot; lastSetupState = freshSnapshot.state; lastSetupReadAt = .now
        if !starting, !pausedByQoS, !localBurstYielded { _ = syncAlsoServe(snapshot: freshSnapshot, setup: freshSetup) }
    }

    private func stopForQoS() async -> Bool {
        return await stopAndConfirm(timeout: .seconds(5))
    }

    private func rescheduleQoSBoundaryTimer(overrideDelay: Duration? = nil) {
        qosBoundaryTask?.cancel(); qosBoundaryTask = nil; guard isMonitoringQoS else { return }
        let delay: Duration?
        if let overrideDelay { delay = overrideDelay } else {
            var cond = lastHostCondition ?? parts.hostCondition()
            if alsoServe, isOn || pausedByQoS { if cond.selectedModelMemoryGB == nil { cond.selectedModelMemoryGB = selectedModelMemoryGB } }
            else { cond.selectedModelMemoryGB = nil }
            delay = ServingQoS.nextScheduledEvaluationDelay(policy: parts.qosPolicy(), condition: cond, now: qosNow()).map { .seconds($0) }
        }
        guard let delay else { return }
        qosBoundaryTask = Task { @MainActor [weak self] in
            try? await Task.sleep(for: delay, tolerance: delay >= .seconds(60) ? .seconds(5) : .seconds(1))
            guard let self, !Task.isCancelled, self.isMonitoringQoS else { return }
            self.handleHostConditionChange()
        }
    }

    // MARK: Following

    private func follow(_ body: @escaping @MainActor () async -> Void) {
        following?.cancel(); followGeneration &+= 1; let gen = followGeneration; isFollowing = true
        following = Task { defer { if self.followGeneration == gen { self.isFollowing = false } }; await body() }
    }

    private func resolveFind() async throws(DarkbloomFailure) -> Darkbloom.Found? {
        switch try await parts.find() {
        case .missing: snapshot = nil; runtime = .missing; return nil
        case .outdated(let v): snapshot = nil; runtime = .outdated(v); return nil
        case .ready(let r): return r
        }
    }

    private func look(ensuring: Bool) async {
        if snapshot == nil { runtime = ensuring ? .connecting : .looking }
        do throws(DarkbloomFailure) {
            guard var f = try await resolveFind() else { return }
            if f.control == nil, ensuring || parts.isDaemonAlive() {
                try await parts.run(f.binary, ["desktop", "ensure"], "Couldn't connect")
                guard let again = try await resolveFind() else { return }; f = again
            }
            guard !Task.isCancelled else { return }
            found = f; refreshCapabilities(binary: f.binary)
            guard let control = f.control, let first = f.snapshot else {
                snapshot = nil; runtime = .offline; await waitForCLIControl(); return
            }
            await accept(first); await reports(control)
        } catch { guard !Task.isCancelled else { return }; found = nil; snapshot = nil; runtime = .refused(error) }
    }

    private var isTerminalMissingOrOutdated: Bool { switch runtime { case .missing, .outdated: true; default: false } }

    private func reverifyRuntime(ensuring: Bool) async throws(DarkbloomFailure) -> (DarkbloomControlClient, DarkbloomSnapshot)? {
        Darkbloom.invalidateBinaryCache()
        guard var refreshed = try await resolveFind() else { found = nil; return nil }
        if refreshed.control == nil, ensuring || parts.isDaemonAlive() {
            try await parts.run(refreshed.binary, ["desktop", "ensure"], "Couldn't connect")
            guard let again = try await resolveFind() else { found = nil; return nil }; refreshed = again
        }
        guard let control = refreshed.control, let snap = refreshed.snapshot, snap.protocol == 1, snap.version == refreshed.version else { return nil }
        found = refreshed; refreshCapabilities(binary: refreshed.binary); lastReleaseCheckedAt = nil; lastReleaseCheckedVersion = nil
        return (control, snap)
    }

    private func probeOrReverify(ensuring: Bool) async throws(DarkbloomFailure) -> (DarkbloomControlClient, DarkbloomSnapshot)? {
        guard let ctrl = try? parts.discoverControl(), let snap = try? await ctrl.state(), snap.protocol == 1 else { return nil }
        return snap.version == found?.version ? (ctrl, snap) : try await reverifyRuntime(ensuring: ensuring)
    }

    private func recoverControl(ensuring: Bool) async throws(DarkbloomFailure) -> (DarkbloomControlClient, DarkbloomSnapshot)? {
        if let recovered = try await probeOrReverify(ensuring: ensuring) { return recovered }
        guard parts.isDaemonAlive() else { return nil }
        return try await reverifyRuntime(ensuring: true)
    }

    private func waitForCLIControl() async {
        while !Task.isCancelled {
            try? await Task.sleep(for: parts.pollInterval); guard !Task.isCancelled else { return }
            do throws(DarkbloomFailure) {
                if let (ctrl, snap) = try await recoverControl(ensuring: false) {
                    found?.control = ctrl; if parts.isDaemonAlive() { lastChangeFromCLI = true }
                    await accept(snap); await reports(ctrl); return
                }
                if isTerminalMissingOrOutdated { return }
            } catch { guard !Task.isCancelled else { return }; found = nil; snapshot = nil; runtime = .refused(error); return }
        }
    }

    private func reports(_ control: DarkbloomControlClient) async {
        var control = control
        while !Task.isCancelled {
            do {
                for try await snap in control.events() {
                    guard snap.protocol == 1 else { runtime = .offline; return }
                    if snap.version != found?.version {
                        do throws(DarkbloomFailure) {
                            guard let (nextControl, nextSnap) = try await reverifyRuntime(ensuring: true) else {
                                if !isTerminalMissingOrOutdated { runtime = .offline }
                                return
                            }
                            control = nextControl; await accept(nextSnap); break
                        } catch { guard !Task.isCancelled else { return }; found = nil; snapshot = nil; runtime = .refused(error); return }
                    }
                    await accept(snap)
                }
                guard !Task.isCancelled else { return }
                try? await Task.sleep(for: parts.reconnectDelay)
            } catch DarkbloomError.unreadable {
                runtime = .refused(DarkbloomFailure("Unknown Darkbloom", detail: DarkbloomError.unreadable.reason)); return
            } catch {
                guard !Task.isCancelled else { return }
                try? await Task.sleep(for: parts.reconnectDelay); guard !Task.isCancelled else { return }
                do throws(DarkbloomFailure) {
                    if let (nextControl, nextSnap) = try await recoverControl(ensuring: true) {
                        control = nextControl; found?.control = nextControl; await accept(nextSnap); continue
                    }
                    if isTerminalMissingOrOutdated { return }
                } catch { guard !Task.isCancelled else { return }; found = nil; snapshot = nil; runtime = .refused(error); return }
                snapshot = nil; runtime = .offline; await waitForCLIControl(); return
            }
        }
    }

    private func accept(_ snapshot: DarkbloomSnapshot) async {
        let wasActive = self.snapshot.map { ["starting", "running", "draining"].contains($0.state) } == true || setup.job?.running == true
        if lastSetupState != snapshot.state || lastSetupReadAt.map({ Date.now.timeIntervalSince($0) >= 5 }) ?? true {
            let fresh = await parts.readSetup(snapshot.endpoint != nil); guard !Task.isCancelled else { return }
            setup = fresh; lastSetupState = snapshot.state; lastSetupReadAt = .now
        }
        self.snapshot = snapshot; if connectedSince == nil { connectedSince = .now }; lastHeartbeat = .now; runtime = .connected
        let linkInFlight = snapshot.operations.contains { $0.state == "running" && $0.action == "link" }
        let linkJustSucceeded = asked.keys.contains { id in snapshot.operations.contains { $0.id == id && $0.action == "link" && $0.state == "succeeded" } }
        let servingModels = Set(snapshot.models.filter(\.serving).map(\.id) + (setup.job?.running == true ? (setup.job?.models ?? []) : [])).sorted().joined(separator: ",")
        let sig = "\(snapshot.state)|\(setup.job.map { "\($0.mode)" } ?? "none")|\(servingModels)"
        if let prev = observedServingSignature, prev != sig, !(starting || !asked.isEmpty || lastCloakActionAt.map { Date.now.timeIntervalSince($0) < 12 } == true) {
            lastChangeFromCLI = true
        }
        observedServingSignature = sig
        if networkServingAllowed {
            refreshEarnings()
            checkForUpdate()
            refreshNetwork()
        }
        if hardwareTelemetryWanted, hardwareTask == nil { setHardwareTelemetryActive(true) }
        if !starting, !linkInFlight, !linkJustSucceeded, !pausedByQoS, !localBurstYielded {
            let active = syncAlsoServe(snapshot: snapshot, setup: setup)
            if active && !wasActive && failure != nil { failure = nil }
        } else if !starting {
            if !isDaemonActivelyServing(snapshot: snapshot, setup: setup) {
                releaseWorkLeaseIfHeld()
            }
        }
        evaluateQoS()
        for (opID, failingWords) in asked {
            guard let op = snapshot.operations.first(where: { $0.id == opID }), op.state != "running" else { continue }
            asked.removeValue(forKey: opID)
            if ["failed", "interrupted"].contains(op.state) {
                if op.action == "download", let modelID = op.model,
                   op.message.localizedCaseInsensitiveContains("permanently ineligible") || op.message.localizedCaseInsensitiveContains("missing runtime capabilities") {
                    rejectedModelIDs.insert(modelID); if chosenModelID == modelID { chosenModelID = nil; parts.saveChosenModel(nil) }
                }
                failure = DarkbloomFailure(failingWords, detail: op.message)
                if op.action == "link" { alsoServe = false }
                if op.action == "stop", pausedByQoS, isOn { pausedByQoS = false; if isMonitoringQoS { rescheduleQoSBoundaryTimer(overrideDelay: parts.reconnectDelay) } }
            } else if op.action == "download", op.state == "succeeded" { needsModelNotice = false }
            else if op.action == "switch", op.state == "succeeded" { lastSetupReadAt = nil }
            else if op.action == "cooling", op.state == "succeeded" { refreshCooling(force: true) }
            else if op.action == "update", op.state == "succeeded" { latestRelease = nil; lastReleaseCheckedAt = nil; lastReleaseCheckedVersion = nil }
            else if op.action == "link", op.state == "succeeded" { refreshEarnings(force: true); if alsoServe && startBlock == nil { start() } }
            else if op.action == "account-signin", op.state == "succeeded" { cloudEarningsError = nil; refreshEarnings(force: true) }
        }
    }

    private func ask(_ action: DarkbloomAction, failing words: String) {
        guard let control = found?.control else { return }; failure = nil
        Task {
            do throws(DarkbloomError) { asked[try await control.act(action).id] = words }
            catch {
                failure = DarkbloomFailure(words, detail: error.reason)
                if case .link = action { alsoServe = false }
                if case .stop = action, pausedByQoS { pausedByQoS = false; if isMonitoringQoS { rescheduleQoSBoundaryTimer(overrideDelay: parts.reconnectDelay) } }
            }
        }
    }
}
