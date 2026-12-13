#if CLOAK_DEV_PRIVATE_FUNDS
import CloakChat
import CloakControl
import CloakDarkbloom
import CloakFFI
import Foundation
import IOKit.ps
import IOKit.pwr_mgt
import Network
import Observation

struct StarfishMoveDTO: Decodable, Equatable, Sendable, Identifiable {
    let block: Int
    let position: Int
    let bookmark: String
    let destination: String
    let totals: [String: String]
    let item: String
    var id: String { "\(block):\(position):\(item)" }
}

struct StarfishArchiveReportDTO: Decodable, Equatable, Sendable {
    let example: Bool
    let chainId: UInt64
    let blockCount: Int
    let words: [String]
    let moves: [StarfishMoveDTO]
}

struct TacitContractEntryDTO: Decodable, Equatable, Sendable, Identifiable {
    let id: String
    let label: String
    let address: String
    let category: String
    let note: String
}

struct TacitRegistrySnapshotDTO: Decodable, Equatable, Sendable {
    let quantumStatusNotice: String
    let proverHealthUrl: String
    let ceremonyCoordinatorUrl: String
    let ceremonyCoordinatorKey: String
    let ceremonyTransportDisclosure: String
    let contracts: [TacitContractEntryDTO]
}

struct Create2MineResultDTO: Decodable, Equatable, Sendable {
    let checked: UInt32
    let bestAddress: String?
    let bestSaltHex: String?
    let bestZeroBytes: UInt8
}

struct TacitProverPoolStats: Decodable, Equatable, Sendable {
    let queued: Int
    let leased: Int
    let doneToday: Int
    let minersToday: Int
    let done24h: Int
    let miners24h: Int
    let workToday: Int
}

struct TacitSaltStats: Decodable, Equatable, Sendable {
    struct Today: Decodable, Equatable, Sendable { let miners, shares, weight: Int }
    let deployer: String
    let shop: String
    let minBits: Int
    let rate: Int
    let today: Today
}

struct TacitCeremonyHead: Decodable, Equatable, Sendable {
    let closed: Bool
    let index: Int
    let queue: Int
    let sha256: String
    let size: UInt64
}

struct TacitPQStats: Decodable, Equatable, Sendable {
    struct ChainStat: Decodable, Equatable, Sendable, Identifiable { let id: UInt64; let name: String; let registered: Int }
    let accounts: Int
    let registrations: Int
    let contested: Int
    let rotated: Int
    let chains: [ChainStat]
}

struct TacitStarfishAssetLive: Equatable, Sendable, Identifiable {
    let asset: TacitAsset
    let inChainUnits: UInt64
    let capUnits: UInt64
    let poolUnits: UInt64
    let shareUnits: UInt64
    var id: TacitAsset { asset }
    var capFraction: Double {
        guard capUnits > 0, capUnits != UInt64.max else { return 0 }
        return min(1.0, Double(inChainUnits) / Double(capUnits))
    }
    var sharePrice: Double { TacitStarfishABI.sharePrice(pool: poolUnits, shares: shareUnits, asset: asset) }
}

struct TacitStarfishLiveSnapshot: Equatable, Sendable {
    let height: UInt64
    let queued: UInt64
    let queueDone: UInt64
    let disabledMask: UInt64
    let frozen: Bool
    let assets: [TacitStarfishAssetLive]
    let viaTor: Bool
    let fetchedAt: Date
}

struct TacitPQLookupRow: Equatable, Sendable, Identifiable {
    let chain: TacitERC8810.ChainTarget
    let entry: TacitERC8810.Entry?
    let codeKind: String?
    let error: String?
    var id: UInt64 { chain.id }
}

/// Strictly volatile in-memory `@MainActor` session for dev-gated Tacit V2 STARFISH,
/// Swarm Node (`tacit.finance/prove`), ERC-8810 PQ Recovery, and local Pay draft review.
/// Zero disk, `UserDefaults`, or log persistence; wired into `PrivateFundsLifecycle`.
@MainActor @Observable
final class TacitPreviewSession {
    static let shared = TacitPreviewSession()

    enum Tab: String, CaseIterable, Identifiable, Sendable {
        case starfish = "STARFISH V2"
        case swarm = "Swarm Node"
        case pq = "PQ Recovery"
        case pay = "Pay Draft"
        var id: Self { self }
    }

    var selectedTab: Tab = .starfish
    private(set) var registry: TacitRegistrySnapshotDTO?

    // STARFISH offline archive verifier
    var archiveInput: String = ""
    var archiveFilter: String = ""
    private(set) var archiveReport: StarfishArchiveReportDTO?
    private(set) var archiveError: String?
    private(set) var verifyingArchive = false

    // Live read-only status (Tor-first, zero keys)
    private(set) var refreshingLive = false
    private(set) var networkNotice: String?
    private(set) var starfishLive: TacitStarfishLiveSnapshot?
    private(set) var poolStats: TacitProverPoolStats?
    private(set) var saltStats: TacitSaltStats?
    private(set) var ceremonyHead: TacitCeremonyHead?
    private(set) var pqStats: TacitPQStats?

    // On-demand local prover health (never polled on launch)
    private(set) var probingProver = false
    private(set) var localProverStatus: String = "Not checked (on-demand only)"
    private(set) var localProverReachable = false

    // Native CREATE2 salt miner (bounded FFI batches, ServingQoS-guarded)
    private(set) var minerRunning = false
    private(set) var minerSaltsPerSec: Double = 0
    private(set) var minerTotalChecked: UInt64 = 0
    private(set) var minerBestAddress: String?
    private(set) var minerBestSalt: String?
    private(set) var minerBestZeroBytes: UInt8 = 0
    private(set) var minerPauseReason: String?

    // BLS12-381 Phase-1 ceremony pre-flight & explicit opt-in
    var ceremonyTransportOptIn = false
    private(set) var ceremonyWakeLockActive = false
    @ObservationIgnored private var wakeLockAssertionID: IOPMAssertionID = 0

    // ERC-8810 read-only multi-chain lookup
    var pqLookupAddress: String = ""
    private(set) var pqLookupLoading = false
    private(set) var pqLookupError: String?
    private(set) var pqLookupRows: [TacitPQLookupRow] = []

    // Offline format-only Pay draft
    var payAsset: TacitAsset = .eth
    var payAmount: String = ""
    var payMemo: String = ""
    private(set) var payDraft: TacitPayDraft?
    private(set) var payError: String?

    @ObservationIgnored private var refreshTask: Task<Void, Never>?
    @ObservationIgnored private var minerTask: Task<Void, Never>?
    @ObservationIgnored private var pqTask: Task<Void, Never>?
    @ObservationIgnored private var proverTask: Task<Void, Never>?

    private init() {
        loadRegistry()
        PrivateFundsLifecycle.shared.registerAdapter(.init(
            id: "tacit",
            deactivate: { [weak self] _ in self?.teardownVolatileState() },
            profileChanged: { [weak self] _ in
                guard let self else { return }
                if AppSettings.standard.offlineSessionEnforced || AppSettings.standard.securityProfile == .localOnly {
                    self.teardownVolatileState()
                } else {
                    self.stopSaltMining()
                    self.refreshTask?.cancel()
                    self.pqTask?.cancel()
                }
            },
            stopForQuit: { [weak self] in self?.teardownVolatileState() }
        ))
    }

    func loadRegistry() {
        if registry == nil {
            registry = try? CloakFFI.invoke("starfish.registry")
        }
    }

    func teardownVolatileState() {
        refreshTask?.cancel(); refreshTask = nil
        minerTask?.cancel(); minerTask = nil
        pqTask?.cancel(); pqTask = nil
        proverTask?.cancel(); proverTask = nil
        releaseWakeLock()
        minerRunning = false; minerSaltsPerSec = 0; minerTotalChecked = 0
        minerBestAddress = nil; minerBestSalt = nil; minerBestZeroBytes = 0; minerPauseReason = nil
        archiveInput = ""; archiveFilter = ""; archiveReport = nil; archiveError = nil; verifyingArchive = false
        pqLookupAddress = ""; pqLookupRows = []; pqLookupError = nil; pqLookupLoading = false
        payAmount = ""; payMemo = ""; payDraft = nil; payError = nil
        ceremonyTransportOptIn = false; refreshingLive = false; probingProver = false
        networkNotice = nil
    }

    // MARK: - Offline Pay Draft
    func rebuildPayDraft() {
        guard !payAmount.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            payDraft = nil; payError = nil; return
        }
        do {
            payDraft = try TacitPayDraft.build(asset: payAsset, amountText: payAmount, memo: payMemo)
            payError = nil
        } catch {
            payDraft = nil
            payError = error.localizedDescription
        }
    }

    // MARK: - Offline STARFISH V2 Archive Verification
    func verifyArchive() {
        let raw = archiveInput
        archiveError = nil; archiveReport = nil; verifyingArchive = true
        struct Req: Encodable, Sendable { let rawJson: String }
        Task {
            defer { verifyingArchive = false }
            do {
                archiveReport = try await CloakFFI.invokeDetached("starfish.verify_archive", params: Req(rawJson: raw))
            } catch {
                archiveError = error.localizedDescription
            }
        }
    }

    var filteredArchiveMoves: [StarfishMoveDTO] {
        guard let moves = archiveReport?.moves else { return [] }
        let q = archiveFilter.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !q.isEmpty else { return moves }
        return moves.filter {
            $0.bookmark.lowercased().contains(q) || $0.destination.lowercased().contains(q) || $0.item.lowercased().contains(q)
        }
    }

    // MARK: - Host QoS & Ceremony Pre-Flight
    func currentPreFlight() -> TacitCeremonyPreFlight {
        let freeBytes = (try? URL(fileURLWithPath: NSHomeDirectory())
            .resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey])
            .volumeAvailableCapacityForImportantUsage) ?? 0
        let qos = evaluateServingQoS()
        let pauseSummary: String? = switch qos { case .allow: nil; case .pause(let reason): reason.summary }
        return TacitCeremonyPreFlight(
            freeBytes: freeBytes,
            cpuCores: ProcessInfo.processInfo.activeProcessorCount,
            qosPauseReason: pauseSummary,
            transportOptIn: ceremonyTransportOptIn
        )
    }

    func setCeremonyWakeLock(_ enable: Bool) {
        if enable {
            guard !ceremonyWakeLockActive else { return }
            var id: IOPMAssertionID = 0
            let ok = IOPMAssertionCreateWithName(
                kIOPMAssertionTypePreventUserIdleSystemSleep as CFString,
                IOPMAssertionLevel(kIOPMAssertionLevelOn),
                "Regents Cloak Tacit BLS12-381 Ceremony" as CFString,
                &id
            )
            if ok == kIOReturnSuccess {
                wakeLockAssertionID = id
                ceremonyWakeLockActive = true
            }
        } else {
            releaseWakeLock()
        }
    }

    private func releaseWakeLock() {
        if ceremonyWakeLockActive, wakeLockAssertionID != 0 {
            IOPMAssertionRelease(wakeLockAssertionID)
            wakeLockAssertionID = 0
        }
        ceremonyWakeLockActive = false
    }

    private func evaluateServingQoS() -> ServingQoSDecision {
        let s = AppSettings.standard
        let policy = ServingQoSPolicy(
            pauseOnBattery: s.servingPauseOnBattery,
            pauseOnHighThermal: s.servingPauseOnHighThermal,
            quietHoursEnabled: s.servingQuietHoursEnabled,
            quietStartHour: s.servingQuietStartHour,
            quietEndHour: s.servingQuietEndHour,
            idleAfterMinutes: s.servingIdleAfterMinutes
        )
        return ServingQoS.evaluate(policy: policy, condition: Self.liveHostCondition())
    }

    private nonisolated static func liveHostCondition() -> ServingHostCondition {
        var onBattery = false
        if let info = IOPSCopyPowerSourcesInfo()?.takeRetainedValue(),
           let sources = IOPSCopyPowerSourcesList(info)?.takeRetainedValue() as? [CFTypeRef] {
            onBattery = sources.contains { src in
                (IOPSGetPowerSourceDescription(info, src)?.takeUnretainedValue() as? [String: Any])?[kIOPSPowerSourceStateKey as String] as? String == (kIOPSBatteryPowerValue as String)
            }
        }
        return ServingHostCondition(
            onBattery: onBattery,
            lowPowerMode: ProcessInfo.processInfo.isLowPowerModeEnabled,
            thermal: ServingHostCondition.ThermalLevel(ProcessInfo.processInfo.thermalState),
            hour: Calendar.current.component(.hour, from: .now)
        )
    }

    // MARK: - Native CREATE2 Vanity Salt Miner (Off-Main-Thread FFI + QoS)
    func startSaltMining() {
        guard !minerRunning else { return }
        if AppSettings.standard.offlineSessionEnforced {
            minerPauseReason = "Mining paused while Offline Session is enforced."
            return
        }
        if case .pause(let reason) = evaluateServingQoS() {
            minerPauseReason = reason.summary
            return
        }
        minerPauseReason = nil
        minerRunning = true
        let deployer = saltStats?.deployer ?? "0x68575b073de49a94e3e3acf6f3a0d6e3b66267c7"
        let rawShop = saltStats?.shop ?? "0x00000000000785882df83d4cc6ed45c21eb1176c"
        let shopBody = (rawShop.hasPrefix("0x") && rawShop.count == 42) ? String(rawShop.dropFirst(2)) : "00000000000785882df83d4cc6ed45c21eb1176c"
        let prefix24 = "0x" + shopBody + "00000000"
        let initHash = "0x" + String(repeating: "00", count: 32)
        struct Req: Encodable, Sendable {
            let deployerHex, initCodeHashHex, saltPrefix24Hex: String
            let startNonce: UInt64
            let iterations: UInt32
            let minZeroBytes: UInt8
        }
        minerTask?.cancel()
        minerTask = Task { [weak self] in
            var nonce = UInt64.random(in: 0..<(UInt64.max - 1_000_000))
            while !Task.isCancelled {
                guard let self else { break }
                if AppSettings.standard.offlineSessionEnforced {
                    self.minerPauseReason = "Paused: Offline Session enforced."
                    self.minerRunning = false
                    break
                }
                if case .pause(let reason) = self.evaluateServingQoS() {
                    self.minerPauseReason = reason.summary
                    self.minerRunning = false
                    break
                }
                let start = ContinuousClock.now
                do {
                    let res: Create2MineResultDTO = try await CloakFFI.invokeDetached(
                        "starfish.mine_create2_batch",
                        params: Req(deployerHex: deployer, initCodeHashHex: initHash, saltPrefix24Hex: prefix24, startNonce: nonce, iterations: 100_000, minZeroBytes: max(1, self.minerBestZeroBytes))
                    )
                    if Task.isCancelled { break }
                    let dt = ContinuousClock.now - start
                    let elapsed = max(0.001, Double(dt.components.seconds) + Double(dt.components.attoseconds) / 1e18)
                    self.minerTotalChecked &+= UInt64(res.checked)
                    self.minerSaltsPerSec = Double(res.checked) / elapsed
                    if let addr = res.bestAddress, res.bestZeroBytes >= self.minerBestZeroBytes {
                        self.minerBestZeroBytes = res.bestZeroBytes
                        self.minerBestAddress = addr
                        self.minerBestSalt = res.bestSaltHex
                    }
                    nonce &+= UInt64(res.checked)
                } catch {
                    self.minerPauseReason = error.localizedDescription
                    self.minerRunning = false
                    break
                }
                try? await Task.sleep(for: .milliseconds(30))
            }
        }
    }

    func stopSaltMining() {
        minerTask?.cancel()
        minerTask = nil
        minerRunning = false
    }

    // MARK: - On-Demand Local Prover Probe (Loopback Only)
    func probeLocalProver() {
        proverTask?.cancel()
        probingProver = true
        let urlStr = registry?.proverHealthUrl ?? "http://127.0.0.1:47815/health"
        proverTask = Task { [weak self] in
            guard let self else { return }
            defer { self.probingProver = false }
            guard let url = URL(string: urlStr), url.host == "127.0.0.1" else {
                self.localProverReachable = false; self.localProverStatus = "Invalid loopback URL"; return
            }
            let session = URLSession.cloakEphemeralNoRedirect(requestTimeout: 3, resourceTimeout: 4, bypassProxies: true)
            defer { session.finishTasksAndInvalidate() }
            do {
                let (data, resp) = try await session.data(from: url)
                let code = (resp as? HTTPURLResponse)?.statusCode ?? 0
                if (200..<300).contains(code) {
                    let preview = String(data: data.prefix(120), encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "ok"
                    self.localProverReachable = true
                    self.localProverStatus = "Running on 127.0.0.1:47815 (\(preview.isEmpty ? "healthy" : preview))"
                } else {
                    self.localProverReachable = false
                    self.localProverStatus = "HTTP \(code) from local prover"
                }
            } catch {
                self.localProverReachable = false
                self.localProverStatus = "Not running locally (install tacit-prover-v0.7.1 or use remote CUDA node)"
            }
        }
    }

    // MARK: - Tor-First Read-Only Live Status & ERC-8810 Lookup
    private func resolveTransport() -> Result<(torSocket: String?, viaTor: Bool), ShieldedWalletProblem> {
        let s = AppSettings.standard
        if s.offlineSessionEnforced || s.securityProfile == .localOnly { return .failure(.offline) }
        let decision = ShieldedWalletTransportPolicy.decide(profile: s.securityProfile, allowDirectWithoutTor: !s.tokenTor)
        let sock = Launch.supervisor.torSocket
        switch decision {
        case .offline: return .failure(.offline)
        case .torRequired:
            guard let sock, !sock.isEmpty else { return .failure(.torUnavailable) }
            return .success((sock, true))
        case .directClearnetOptIn:
            if let sock, !sock.isEmpty { return .success((sock, true)) }
            return .success((nil, false))
        }
    }

    private nonisolated static func makeSession(torSocket: String?) -> URLSession {
        URLSession.cloakEphemeralNoRedirect(requestTimeout: 12, resourceTimeout: 18) { config in
            if let torSocket, !torSocket.isEmpty {
                let proxy = ProxyConfiguration(socksv5Proxy: .unix(path: torSocket))
                proxy.applyCredential(username: UUID().uuidString.replacingOccurrences(of: "-", with: ""), password: "cloak")
                config.proxyConfigurations = [proxy]
            }
        }
    }

    func refreshLiveStatus() {
        switch resolveTransport() {
        case .failure(let err):
            networkNotice = err.message
            return
        case .success(let transport):
            networkNotice = nil
            refreshingLive = true
            refreshTask?.cancel()
            refreshTask = Task { [weak self] in
                guard let self else { return }
                defer { self.refreshingLive = false }
                let session = Self.makeSession(torSocket: transport.torSocket)
                defer { session.finishTasksAndInvalidate() }
                async let pool: TacitProverPoolStats? = Self.fetchJSON(URL(string: "https://api.tacit.finance/prover/pool")!, session: session)
                async let salt: TacitSaltStats? = Self.fetchJSON(URL(string: "https://api.tacit.finance/prover/salt")!, session: session)
                async let ceremony: TacitCeremonyHead? = Self.fetchJSON(URL(string: "https://tacit-p1-ceremony.onrender.com/api/head")!, session: session)
                async let pq: TacitPQStats? = Self.fetchJSON(URL(string: "https://api.tacit.finance/pq/stats")!, session: session)
                async let sf: TacitStarfishLiveSnapshot? = Self.fetchStarfishSnapshot(session: session, viaTor: transport.viaTor)
                let (pRes, sRes, cRes, pqRes, sfRes) = await (pool, salt, ceremony, pq, sf)
                guard !Task.isCancelled else { return }
                if let pRes { self.poolStats = pRes }
                if let sRes { self.saltStats = sRes }
                if let cRes { self.ceremonyHead = cRes }
                if let pqRes { self.pqStats = pqRes }
                if let sfRes { self.starfishLive = sfRes }
                if pRes == nil && sRes == nil && cRes == nil && pqRes == nil && sfRes == nil {
                    self.networkNotice = transport.viaTor ? "Could not reach Tacit endpoints over Tor." : "Could not reach Tacit endpoints."
                }
            }
        }
    }

    func lookupPQCoverage() {
        guard case .valid(let addr) = ShieldedEIP55.validate(pqLookupAddress),
              let callData = TacitERC8810.encodeEntryOf(address: addr) else {
            pqLookupError = "Enter a valid EIP-55 Ethereum address (0x…)."
            pqLookupRows = []
            return
        }
        switch resolveTransport() {
        case .failure(let err):
            pqLookupError = err.message
            return
        case .success(let transport):
            pqLookupError = nil
            pqLookupLoading = true
            pqTask?.cancel()
            pqTask = Task { [weak self] in
                guard let self else { return }
                defer { self.pqLookupLoading = false }
                let session = Self.makeSession(torSocket: transport.torSocket)
                defer { session.finishTasksAndInvalidate() }
                let rows = await withTaskGroup(of: (Int, TacitPQLookupRow).self) { group in
                    for (idx, chain) in TacitERC8810.supportedChains.enumerated() {
                        group.addTask {
                            let batch: [[String: Any]] = [
                                ["jsonrpc": "2.0", "id": 1, "method": "eth_call", "params": [["to": TacitERC8810.registryAddress, "data": callData], "latest"]],
                                ["jsonrpc": "2.0", "id": 2, "method": "eth_getCode", "params": [addr, "latest"]],
                            ]
                            guard let body = try? JSONSerialization.data(withJSONObject: batch, options: [.withoutEscapingSlashes]),
                                  let results = await Self.rpcBatch(url: chain.rpcURL, body: body, session: session) else {
                                return (idx, TacitPQLookupRow(chain: chain, entry: nil, codeKind: nil, error: "RPC unreachable"))
                            }
                            let entry = results[1].flatMap(TacitERC8810.decodeEntry(hex:))
                            let kind = results[2].map(TacitERC8810.decodeCodeKind(hex:))
                            return (idx, TacitPQLookupRow(chain: chain, entry: entry, codeKind: kind, error: entry == nil ? "Decode error" : nil))
                        }
                    }
                    var collected: [(Int, TacitPQLookupRow)] = []
                    for await pair in group { collected.append(pair) }
                    return collected.sorted { $0.0 < $1.0 }.map(\.1)
                }
                guard !Task.isCancelled else { return }
                self.pqLookupRows = rows
            }
        }
    }

    private nonisolated static func fetchJSON<T: Decodable>(_ url: URL, session: URLSession) async -> T? {
        var req = URLRequest(url: url, timeoutInterval: 12)
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        guard let (data, resp) = try? await session.data(for: req),
              let code = (resp as? HTTPURLResponse)?.statusCode, (200..<300).contains(code),
              data.count <= 1_048_576 else { return nil }
        return try? JSONDecoder().decode(T.self, from: data)
    }

    private nonisolated static func rpcBatch(url: URL, body: Data, session: URLSession) async -> [Int: String]? {
        var req = URLRequest(url: url, timeoutInterval: 12)
        req.httpMethod = "POST"
        req.httpBody = body
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        guard let (data, resp) = try? await session.data(for: req),
              let code = (resp as? HTTPURLResponse)?.statusCode, (200..<300).contains(code),
              let items = try? JSONSerialization.jsonObject(with: data) as? [[String: Any]] else { return nil }
        var out: [Int: String] = [:]
        for item in items {
            if let id = item["id"] as? Int, let res = item["result"] as? String { out[id] = res }
        }
        return out
    }

    private nonisolated static func fetchStarfishSnapshot(session: URLSession, viaTor: Bool) async -> TacitStarfishLiveSnapshot? {
        let to = TacitStarfishABI.chainAddress
        let baseCalls = [
            TacitStarfishABI.Selector.height,
            TacitStarfishABI.Selector.queued,
            TacitStarfishABI.Selector.queueDone,
            TacitStarfishABI.Selector.disabled,
            TacitStarfishABI.Selector.frozen,
            TacitStarfishABI.Selector.caps,
        ]
        var batch: [[String: Any]] = baseCalls.enumerated().map { idx, sel in
            ["jsonrpc": "2.0", "id": idx + 1, "method": "eth_call", "params": [["to": to, "data": sel], "latest"]]
        }
        for asset in TacitAsset.allCases {
            let baseID = 10 + Int(asset.assetID) * 2
            batch.append(["jsonrpc": "2.0", "id": baseID, "method": "eth_call", "params": [["to": to, "data": TacitStarfishABI.callWithAsset(TacitStarfishABI.Selector.inChain, assetID: asset.assetID)], "latest"]])
            batch.append(["jsonrpc": "2.0", "id": baseID + 1, "method": "eth_call", "params": [["to": to, "data": TacitStarfishABI.callWithAsset(TacitStarfishABI.Selector.pools, assetID: asset.assetID)], "latest"]])
        }
        guard let body = try? JSONSerialization.data(withJSONObject: batch, options: [.withoutEscapingSlashes]) else { return nil }
        let rpcs = [URL(string: "https://ethereum-rpc.publicnode.com")!, URL(string: "https://eth.drpc.org")!]
        for rpc in rpcs {
            guard let res = await rpcBatch(url: rpc, body: body, session: session),
                  let height = res[1].flatMap(TacitStarfishABI.decodeUInt64Word),
                  let queued = res[2].flatMap(TacitStarfishABI.decodeUInt64Word),
                  let done = res[3].flatMap(TacitStarfishABI.decodeUInt64Word),
                  let disabled = res[4].flatMap(TacitStarfishABI.decodeUInt64Word),
                  let frozenW = res[5].flatMap(TacitStarfishABI.decodeUInt64Word),
                  let caps = res[6].flatMap(TacitStarfishABI.decodeCaps) else { continue }
            let assets: [TacitStarfishAssetLive] = TacitAsset.allCases.enumerated().map { idx, asset in
                let baseID = 10 + Int(asset.assetID) * 2
                let held = res[baseID].flatMap(TacitStarfishABI.decodeUInt64Word) ?? 0
                let ps = res[baseID + 1].flatMap(TacitStarfishABI.decodePoolAndShares) ?? (0, 0)
                return TacitStarfishAssetLive(asset: asset, inChainUnits: held, capUnits: caps[idx], poolUnits: ps.pool, shareUnits: ps.shares)
            }
            return TacitStarfishLiveSnapshot(height: height, queued: queued, queueDone: done, disabledMask: disabled, frozen: frozenW != 0, assets: assets, viaTor: viaTor, fetchedAt: .now)
        }
        return nil
    }
}
#endif
