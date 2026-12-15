import AppKit
import CloakChat
import CloakControl
import CloakDarkbloom
import CloakFFI
import CloakSupervisor
import Foundation
import Observation
import UniformTypeIdentifiers

struct StarfishMoveDTO: Decodable, Equatable, Sendable, Identifiable {
    let block: Int
    let position: Int
    let bookmark: String
    let destination: String
    let item: String
    let totals: [String: String]

    var id: String { "\(block):\(position):\(item)" }
}

struct StarfishArchiveReportDTO: Decodable, Equatable, Sendable {
    let example: Bool
    let chainId: UInt64
    let blockCount: Int
    let moves: [StarfishMoveDTO]
}

struct TacitContractEntryDTO: Decodable, Equatable, Sendable, Identifiable {
    let label: String
    let address: String
    let category: String
    let note: String

    var id: String { address }
}

struct TacitRegistrySnapshotDTO: Decodable, Equatable, Sendable {
    let quantumStatusNotice: String
    let ceremonyTransportDisclosure: String
    let contracts: [TacitContractEntryDTO]
}

struct StarfishLivePoolDTO: Decodable, Equatable, Sendable, Identifiable {
    let symbol: String
    let poolUnits: UInt64
    let sharesUnits: UInt64
    let capUnits: UInt64?
    let poolFormatted: String
    let capFormatted: String
    let utilizationBps: UInt16?
    let sharePriceE6: UInt64
    let sharePriceFormatted: String
    let yieldFormatted: String

    var id: String { symbol }
}

struct StarfishLiveSnapshotDTO: Decodable, Equatable, Sendable {
    let fetchedAtUnix: UInt64
    let rpcHost: String
    let height: UInt64
    let lastLandedUnix: UInt64
    let lastBlockTimeUnix: UInt64
    let queued: UInt64
    let queueDone: UInt64
    let pendingQueue: UInt64
    let zirenActive: Bool
    let sp1Active: Bool
    let droppingVerifier: UInt8?
    let dropAtUnix: UInt64
    let retired: Bool
    let successor: String?
    let frozen: Bool
    let stuck: Bool
    let backlogged: Bool
    let seatsEpoch: UInt64
    let stakedSeats: UInt64
    let totalDrawSeats: UInt64
    let houseRetired: Bool
    let currentLeader: String
    let pools: [StarfishLivePoolDTO]
}

struct PQChainStatusDTO: Decodable, Equatable, Sendable, Identifiable {
    let chainId: UInt64
    let chainName: String
    let rpcHost: String
    let status: String
    let registered: Bool
    let permanent: Bool
    let contested: Bool
    let keyAuthorized: Bool
    let accountKind: String
    let algorithm: String
    let commitment: String?
    let rotationHash: String?
    let registeredAtUnix: UInt64
    let updatedAtUnix: UInt64
    let contestedAtUnix: UInt64
    let nonce: UInt64
    let error: String?

    var id: UInt64 { chainId }
}

struct PQCoverageReportDTO: Decodable, Equatable, Sendable {
    let account: String
    let registry: String
    let fetchedAtUnix: UInt64
    let protectedCount: UInt8
    let totalChains: UInt8
    let contestedCount: UInt8
    let chains: [PQChainStatusDTO]
}

enum VanitySchemeKind: String, CaseIterable, Identifiable, Codable, Sendable {
    case tacitCreate3 = "tacit_create3"
    case createxCreate2 = "createx_create2"
    case eip1014Create2 = "eip1014_create2"

    var id: Self { self }

    var title: String {
        switch self {
        case .tacitCreate3: "Tacit CreateX CREATE3"
        case .createxCreate2: "CreateX CREATE2"
        case .eip1014Create2: "EIP-1014 CREATE2"
        }
    }

    var requiresInitCodeHash: Bool { self != .tacitCreate3 }
}

struct VanityBatchResultDTO: Decodable, Equatable, Sendable {
    let scheme: VanitySchemeKind
    let salt: String
    let predictedAddress: String
    let leadingZeroBits: UInt8
    let leadingZeroBytes: UInt8
    let totalZeroBytes: UInt8
    let calldataGasSaved: UInt32
    let iterationsRun: UInt32
    let nextNonce: UInt64
    let elapsedMs: UInt64
}

/// Strictly volatile in-memory `@MainActor` session for dev-gated Tacit V2 STARFISH,
/// Swarm Node (`tacit.finance/prove/`), and local Pay/PQ review.
/// Explicit FSMs with monotonic run IDs prevent stale async results, clear races,
/// and post-teardown leaks across all 5 subsystems.
@MainActor @Observable
final class TacitPreviewSession {
    private static var _shared: TacitPreviewSession?
    static var ifInitialized: TacitPreviewSession? { _shared }
    static var shared: TacitPreviewSession {
        if let existing = _shared { return existing }
        let created = TacitPreviewSession()
        _shared = created
        return created
    }
    static let fallbackQuantumNotice =
        "V2 block proofs on the Ziren leg are hash-based, with no known quantum attack. "
        + "Their parameters are chosen for a stated target under named assumptions, and a "
        + "complete quantum security proof does not exist yet. Note memos are hybrid "
        + "ML-KEM-768 and secp256k1, so reading one takes breaking both."
    private static let maxLoopbackBytes = 1_048_576
    private static let vanityBatchIterations: UInt32 = 50_000

    enum Tab: String, CaseIterable, Identifiable, Sendable {
        case starfish = "Starfish"
        case swarm = "Swarm Node"
        case payPQ = "Pay & PQ"

        var id: Self { self }
    }

    enum LiveStatusState: Equatable, Sendable {
        case idle
        case bootstrappingTor
        case loading
        case loaded(StarfishLiveSnapshotDTO)
        case failed(String)

        var isBusy: Bool { self == .bootstrappingTor || self == .loading }
    }

    enum ArchiveState: Equatable, Sendable {
        case idle
        case verifying
        case verified(StarfishArchiveReportDTO)
        case failed(String)

        var isVerifying: Bool { self == .verifying }
    }

    enum PQCoverageState: Equatable, Sendable {
        case idle
        case bootstrappingTor
        case checking
        case checked(PQCoverageReportDTO)
        case failed(String)

        var isBusy: Bool { self == .bootstrappingTor || self == .checking }
    }

    enum ProverState: Equatable, Sendable {
        case unchecked
        case probing
        case healthy(String)
        case unavailable(String)

        var isProbing: Bool { self == .probing }
        var isHealthy: Bool {
            if case .healthy = self { return true }
            return false
        }
        var statusText: String {
            switch self {
            case .unchecked: "Not checked (on-demand loopback probe only)"
            case .probing: "Checking http://127.0.0.1:47815/health…"
            case .healthy(let summary), .unavailable(let summary): summary
            }
        }
    }

    enum VanityMinerState: Equatable, Sendable {
        case idle
        case mining(best: VanityBatchResultDTO?, totalIterations: UInt64)
        case pausedByQoS(reason: String, best: VanityBatchResultDTO?, totalIterations: UInt64)
        case stopped(best: VanityBatchResultDTO?, totalIterations: UInt64)
        case failed(String)

        var isMining: Bool {
            if case .mining = self { return true }
            return false
        }
        var bestResult: VanityBatchResultDTO? {
            switch self {
            case .mining(let best, _), .pausedByQoS(_, let best, _), .stopped(let best, _): best
            case .idle, .failed: nil
            }
        }
        var totalIterations: UInt64 {
            switch self {
            case .mining(_, let total), .pausedByQoS(_, _, let total), .stopped(_, let total): total
            case .idle, .failed: 0
            }
        }
    }

    enum ManagedWorkerState: Equatable, Sendable {
        case stopped
        case verifyingBinary(TacitManagedWorkerKind)
        case starting(TacitManagedWorkerKind)
        case running(kind: TacitManagedWorkerKind, pid: pid_t, sandboxSummary: String)
        case pausedByQoS(kind: TacitManagedWorkerKind, reason: String)
        case exited(kind: TacitManagedWorkerKind, exitCode: Int32)
        case failed(String)

        var isRunning: Bool {
            if case .running = self { return true }
            return false
        }
        var isBusy: Bool {
            switch self {
            case .verifyingBinary, .starting, .running: true
            case .stopped, .pausedByQoS, .exited, .failed: false
            }
        }
    }

    var selectedTab: Tab = .starfish
    private(set) var registry: TacitRegistrySnapshotDTO?
    private(set) var liveState: LiveStatusState = .idle

    var archiveInput = ""
    var archiveFilter = ""
    private(set) var archiveState: ArchiveState = .idle
    private(set) var archiveStatusMessage: String?

    private(set) var proverState: ProverState = .unchecked
    var ceremonyTransportOptIn = false
    private(set) var preFlight = TacitCeremonyPreFlight(
        freeBytes: 0,
        cpuCores: ProcessInfo.processInfo.activeProcessorCount,
        qosPauseReason: nil,
        transportOptIn: false
    )

    private(set) var verifiedProverBinary: TacitVerifiedBinary?
    private(set) var verifiedCeremonyBinary: TacitVerifiedBinary?
    var proverPoolMiningOptIn = false
    var proverPayoutAddress = ""
    private(set) var managedWorkerState: ManagedWorkerState = .stopped
    private(set) var workerLogRing = TacitProcessLogRing()

    var vanityScheme: VanitySchemeKind = .tacitCreate3
    var vanityDeployerInput = ""
    var vanityInitCodeHashInput = ""
    private(set) var vanityState: VanityMinerState = .idle

    var payAsset: TacitAsset = .eth
    var payAmount = ""
    var payMemo = ""
    private(set) var payDraft: TacitPayDraft?
    private(set) var payError: String?

    var pqAddressInput = ""
    private(set) var pqCoverageState: PQCoverageState = .idle

    @ObservationIgnored private let torLauncher = SingleFlightTorLauncher()
    @ObservationIgnored private var liveTask: Task<Void, Never>?
    @ObservationIgnored private var proverTask: Task<Void, Never>?
    @ObservationIgnored private var archiveTask: Task<Void, Never>?
    @ObservationIgnored private var pqTask: Task<Void, Never>?
    @ObservationIgnored private var vanityTask: Task<Void, Never>?
    @ObservationIgnored private var workerTask: Task<Void, Never>?
    @ObservationIgnored private var qosWatchTask: Task<Void, Never>?
    @ObservationIgnored private var registryTask: Task<Void, Never>?
    @ObservationIgnored private var activeWorker: TacitSandboxedWorkerProcess?
    @ObservationIgnored private var activeWorkerUsesClearnet = false
    @ObservationIgnored private var activeWorkerKind: TacitManagedWorkerKind?
    @ObservationIgnored private var sleepActivityToken: (any NSObjectProtocol)?

    @ObservationIgnored private var liveRunID: UInt64 = 0
    @ObservationIgnored private var activeLiveRequestID: String?
    @ObservationIgnored private var proverRunID: UInt64 = 0
    @ObservationIgnored private var archiveRunID: UInt64 = 0
    @ObservationIgnored private var lastSubmittedArchiveInput = ""
    @ObservationIgnored private var pqRunID: UInt64 = 0
    @ObservationIgnored private var activePQRequestID: String?
    @ObservationIgnored private var vanityRunID: UInt64 = 0
    @ObservationIgnored private var workerRunID: UInt64 = 0
    @ObservationIgnored private var teardownGen: UInt64 = 0
    @ObservationIgnored private var modalPanelOpen = false
    @ObservationIgnored private weak var activePanel: NSSavePanel?

    private init() {
        PrivateFundsLifecycle.shared.registerAdapter(.init(
            id: "tacit",
            deactivate: { [weak self] _ in
                self?.teardownVolatileState()
            },
            profileChanged: { [weak self] _ in
                guard let self else { return }
                if self.isNetworkBlocked {
                    self.teardownVolatileState()
                } else {
                    self.cancelLiveRefresh()
                    self.cancelPQCoverageCheck()
                    self.cancelProverProbe()
                    self.torLauncher.stop()
                    if !self.isClearnetAllowed {
                        self.proverPoolMiningOptIn = false
                        if self.activeWorkerUsesClearnet {
                            let kind = self.activeWorkerKind ?? .prover
                            self.stopManagedWorker(resetState: false)
                            self.managedWorkerState = .pausedByQoS(
                                kind: kind,
                                reason: "Stopped because Anon only (Tor-only) forbids direct clearnet egress."
                            )
                        }
                    }
                    if case .failed = self.liveState { self.liveState = .idle }
                    if case .failed = self.pqCoverageState { self.pqCoverageState = .idle }
                    if case .unavailable = self.proverState { self.proverState = .unchecked }
                    if case .failed = self.managedWorkerState { self.managedWorkerState = .stopped }
                    self.refreshPreFlight()
                }
            },
            stopForQuit: { [weak self] in
                self?.teardownVolatileState()
            }
        ))
    }

    var isNetworkBlocked: Bool {
        AppSettings.standard.effectiveSecurityProfile == .localOnly
            || AppSettings.standard.offlineSessionEnforced
    }

    /// Direct non-Tor network egress (pool HTTPS 443 and raw HTTP ceremony 18518)
    /// is permitted ONLY in All modes (Private Cloud) when offline mode is not enforced.
    var isClearnetAllowed: Bool {
        AppSettings.standard.effectiveSecurityProfile == .privateCloud
            && !AppSettings.standard.offlineSessionEnforced
    }

    var torIsRunning: Bool { torLauncher.isRunning }

    private var torDataDirectory: URL { Places.support.appending(path: "Tacit Preview/tor") }
    private var managedSwarmRoot: URL { Places.support.appending(path: "Tacit Preview/swarm") }

    func ensureRegistryLoaded(forceRetry: Bool = false) {
        if forceRetry {
            registryTask?.cancel()
            registryTask = nil
        }
        guard registry == nil, registryTask == nil else { return }
        registryTask = Task { [weak self] in
            let loaded: TacitRegistrySnapshotDTO? = try? await CloakFFI.invokeDetached(
                "starfish.registry"
            )
            guard let self, !Task.isCancelled else { return }
            self.registryTask = nil
            if let loaded { self.registry = loaded }
        }
    }

    func teardownVolatileState() {
        teardownGen &+= 1
        activePanel?.cancel(nil)
        cancelLiveRefresh()
        cancelPQCoverageCheck()
        cancelProverProbe()
        cancelArchiveVerification()
        stopVanityMining(clearResult: true)
        stopManagedWorker(resetState: true)
        torLauncher.stop()

        selectedTab = .starfish
        liveState = .idle
        archiveInput = ""
        lastSubmittedArchiveInput = ""
        archiveFilter = ""
        archiveState = .idle
        archiveStatusMessage = nil
        proverState = .unchecked
        ceremonyTransportOptIn = false
        preFlight = TacitCeremonyPreFlight(
            freeBytes: preFlight.freeBytes,
            cpuCores: preFlight.cpuCores,
            qosPauseReason: preFlight.qosPauseReason,
            transportOptIn: false
        )
        proverPoolMiningOptIn = false
        proverPayoutAddress = ""
        workerLogRing.clear()
        vanityDeployerInput = ""
        vanityInitCodeHashInput = ""
        vanityState = .idle
        payAmount = ""
        payMemo = ""
        payDraft = nil
        payError = nil
        pqAddressInput = ""
        pqCoverageState = .idle
    }

    // MARK: - Shared Tor FFI Runner & Native Sheet Helper

    private func runTorFFI<P: Encodable & Sendable, R: Decodable & Sendable>(
        op: String,
        stillValid: @escaping @MainActor () -> Bool,
        onBootstrapping: @escaping @MainActor () -> Void,
        onConnected: @escaping @MainActor () -> Void,
        makeParams: @escaping @Sendable (String) -> P
    ) async throws -> R {
        let tor = try await torLauncher.ensureRunning(
            dataDirectory: torDataDirectory,
            onStart: onBootstrapping,
            stillValid: { [weak self] in
                guard let self else { return false }
                return !self.isNetworkBlocked && (self.liveState.isBusy || self.pqCoverageState.isBusy)
            },
            onConnected: onConnected,
            onError: { _ in }
        )
        guard stillValid(), !Task.isCancelled else { throw CancellationError() }
        return try await CloakFFI.invokeDetached(op, params: makeParams(tor.socketPath))
    }

    private func presentSheetPanel(_ panel: NSSavePanel) async -> URL? {
        guard !modalPanelOpen else { return nil }
        modalPanelOpen = true
        activePanel = panel
        defer {
            activePanel = nil
            modalPanelOpen = false
        }
        let response: NSApplication.ModalResponse = if let win = NSApp.keyWindow ?? NSApp.mainWindow {
            await panel.beginSheetModal(for: win)
        } else {
            await panel.begin()
        }
        return response == .OK ? panel.url : nil
    }

    // MARK: - Live STARFISH V2 Tor Reader

    func refreshLiveStatus() {
        guard !isNetworkBlocked else {
            cancelLiveRefresh()
            liveState = .failed(
                "On-chain Tor reads are paused while Local only / Offline mode is active."
            )
            return
        }
        cancelLiveRefresh()
        liveRunID &+= 1
        let runID = liveRunID
        let reqID = "starfish-live-\(UUID().uuidString)"
        activeLiveRequestID = reqID
        let profile = AppSettings.standard.effectiveSecurityProfile
        let offline = AppSettings.standard.offlineSessionEnforced
        liveState = torLauncher.isRunning ? .loading : .bootstrappingTor

        struct LiveReq: Encodable, Sendable {
            let securityProfile: SecurityProfile
            let offlineSessionEnforced: Bool
            let torSocksProxy: String
            let requestId: String
        }
        liveTask = Task { [weak self] in
            guard let self else { return }
            do {
                let snap: StarfishLiveSnapshotDTO = try await self.runTorFFI(
                    op: "starfish.live_status",
                    stillValid: { [weak self] in self?.liveRunID == runID },
                    onBootstrapping: { [weak self] in
                        if self?.liveRunID == runID { self?.liveState = .bootstrappingTor }
                    },
                    onConnected: { [weak self] in
                        if self?.liveRunID == runID { self?.liveState = .loading }
                    },
                    makeParams: { sock in
                        LiveReq(
                            securityProfile: profile,
                            offlineSessionEnforced: offline,
                            torSocksProxy: sock,
                            requestId: reqID
                        )
                    }
                )
                guard self.liveRunID == runID, !Task.isCancelled else { return }
                self.activeLiveRequestID = nil
                self.liveState = .loaded(snap)
            } catch is CancellationError {
                if self.liveRunID == runID {
                    self.activeLiveRequestID = nil
                    self.liveState = .idle
                }
            } catch {
                if self.liveRunID == runID, !Task.isCancelled {
                    self.activeLiveRequestID = nil
                    self.liveState = .failed(error.localizedDescription)
                }
            }
        }
    }

    func cancelLiveRefresh() {
        liveRunID &+= 1
        liveTask?.cancel()
        liveTask = nil
        if let reqID = activeLiveRequestID {
            activeLiveRequestID = nil
            fireRustCancel(requestId: reqID)
        }
        if liveState.isBusy { liveState = .idle }
    }

    // MARK: - 4-Chain ERC-8810 PQ Coverage Inspector

    func didEditPQAddress() {
        guard pqCoverageState != .idle else { return }
        cancelPQCoverageCheck()
        pqCoverageState = .idle
    }

    func checkPQCoverage() {
        let cleaned = pqAddressInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard EthereumAddressValidator.isValidAddress(cleaned, allowZero: false) else {
            cancelPQCoverageCheck()
            pqCoverageState = .failed(
                "Enter a valid 42-character EIP-55 Ethereum address (non-zero)."
            )
            return
        }
        guard !isNetworkBlocked else {
            cancelPQCoverageCheck()
            pqCoverageState = .failed(
                "4-chain ERC-8810 Tor reads are paused while Local only / Offline mode is active."
            )
            return
        }
        cancelPQCoverageCheck()
        pqRunID &+= 1
        let runID = pqRunID
        let reqID = "starfish-pq-\(UUID().uuidString)"
        activePQRequestID = reqID
        let profile = AppSettings.standard.effectiveSecurityProfile
        let offline = AppSettings.standard.offlineSessionEnforced
        pqCoverageState = torLauncher.isRunning ? .checking : .bootstrappingTor

        struct PQReq: Encodable, Sendable {
            let securityProfile: SecurityProfile
            let offlineSessionEnforced: Bool
            let torSocksProxy: String
            let account: String
            let requestId: String
        }
        pqTask = Task { [weak self] in
            guard let self else { return }
            do {
                let report: PQCoverageReportDTO = try await self.runTorFFI(
                    op: "starfish.pq_coverage",
                    stillValid: { [weak self] in self?.pqRunID == runID },
                    onBootstrapping: { [weak self] in
                        if self?.pqRunID == runID { self?.pqCoverageState = .bootstrappingTor }
                    },
                    onConnected: { [weak self] in
                        if self?.pqRunID == runID { self?.pqCoverageState = .checking }
                    },
                    makeParams: { sock in
                        PQReq(
                            securityProfile: profile,
                            offlineSessionEnforced: offline,
                            torSocksProxy: sock,
                            account: cleaned,
                            requestId: reqID
                        )
                    }
                )
                guard self.pqRunID == runID, !Task.isCancelled else { return }
                self.activePQRequestID = nil
                self.pqCoverageState = .checked(report)
            } catch is CancellationError {
                if self.pqRunID == runID {
                    self.activePQRequestID = nil
                    self.pqCoverageState = .idle
                }
            } catch {
                if self.pqRunID == runID, !Task.isCancelled {
                    self.activePQRequestID = nil
                    self.pqCoverageState = .failed(error.localizedDescription)
                }
            }
        }
    }

    func cancelPQCoverageCheck() {
        pqRunID &+= 1
        pqTask?.cancel()
        pqTask = nil
        if let reqID = activePQRequestID {
            activePQRequestID = nil
            fireRustCancel(requestId: reqID)
        }
        if pqCoverageState.isBusy { pqCoverageState = .idle }
    }

    // MARK: - Offline Archive Verifier & Native macOS File I/O

    func clearArchive() {
        cancelArchiveVerification()
        archiveInput = ""
        lastSubmittedArchiveInput = ""
        archiveFilter = ""
        archiveState = .idle
        archiveStatusMessage = nil
    }

    func didEditArchiveInput() {
        guard archiveInput != lastSubmittedArchiveInput else { return }
        archiveStatusMessage = nil
        guard archiveState != .idle else { return }
        cancelArchiveVerification()
        archiveState = .idle
        archiveFilter = ""
    }

    func openArchiveFromDisk() {
        guard !modalPanelOpen else { return }
        let panel = NSOpenPanel()
        panel.title = "Open Public STARFISH Archive"
        panel.message = "Select a local STARFISH JSON archive (up to 1 MiB). Symlinks are rejected."
        panel.allowsMultipleSelection = false
        panel.canChooseDirectories = false
        panel.allowedContentTypes = [.json, .plainText]

        let openGen = teardownGen
        Task { @MainActor [weak self] in
            guard let self, let url = await self.presentSheetPanel(panel) else { return }
            guard self.teardownGen == openGen else { return }
            self.archiveRunID &+= 1
            let runID = self.archiveRunID
            self.archiveTask?.cancel()
            self.archiveState = .verifying
            self.archiveStatusMessage = nil
            self.archiveTask = Task { [weak self] in
                let loaded: Result<String, TacitBinaryError> = await Task.detached(
                    priority: .userInitiated
                ) {
                    do throws(TacitBinaryError) {
                        return .success(try TacitSafeFileIO.readArchiveFile(at: url))
                    } catch {
                        return .failure(error)
                    }
                }.value
                guard let self, self.archiveRunID == runID, !Task.isCancelled else { return }
                switch loaded {
                case .success(let text):
                    self.lastSubmittedArchiveInput = text
                    self.archiveInput = text
                    self.archiveFilter = ""
                    self.archiveStatusMessage = "Loaded \(url.lastPathComponent) offline."
                    self.verifyArchive()
                case .failure(let err):
                    self.archiveStatusMessage = nil
                    self.archiveState = .failed(err.localizedDescription)
                }
            }
        }
    }

    func exportVerifiedBookmarks(format: TacitBookmarkExportFormat, filteredOnly: Bool = true) {
        guard case .verified(let report) = archiveState else { return }
        let sourceMoves = filteredOnly ? filteredMoves(from: report.moves) : report.moves
        guard !sourceMoves.isEmpty else {
            archiveStatusMessage = "No matching moves to export. Clear the filter or choose Export All."
            return
        }
        let exportMoves = sourceMoves.map { move in
            TacitExportableMove(
                block: move.block,
                position: move.position,
                bookmark: move.bookmark,
                destination: move.destination,
                item: move.item,
                totals: move.totals
            )
        }
        let panel = NSSavePanel()
        panel.title = "Export Verified STARFISH Bookmarks"
        panel.nameFieldStringValue = "starfish-bookmarks.\(format.rawValue)"
        panel.allowedContentTypes = format == .json ? [.json] : [.plainText]
        panel.canCreateDirectories = true

        let snapshotRunID = archiveRunID
        Task { @MainActor [weak self] in
            guard let self, let url = await self.presentSheetPanel(panel) else { return }
            guard self.archiveRunID == snapshotRunID else { return }
            let outcome: Result<String, Error> = await Task.detached(priority: .userInitiated) {
                do {
                    let rendered = try TacitSafeFileIO.renderBookmarks(
                        chainId: report.chainId,
                        blockCount: report.blockCount,
                        example: report.example,
                        moves: exportMoves,
                        format: format
                    )
                    try TacitSafeFileIO.writeOwnerOnlyFile(data: Data(rendered.utf8), to: url)
                    return .success(url.lastPathComponent)
                } catch {
                    return .failure(error)
                }
            }.value
            guard self.archiveRunID == snapshotRunID else { return }
            switch outcome {
            case .success(let name):
                let noun = exportMoves.count == 1 ? "bookmark" : "bookmarks"
                self.archiveStatusMessage =
                    "Saved \(exportMoves.count.formatted()) \(noun) to \(name) (0600)."
            case .failure(let err):
                self.archiveStatusMessage = "Export failed: \(err.localizedDescription)"
            }
        }
    }

    func verifyArchive() {
        archiveRunID &+= 1
        let runID = archiveRunID
        archiveTask?.cancel()
        let raw = archiveInput
        lastSubmittedArchiveInput = raw
        archiveState = .verifying
        struct Req: Encodable, Sendable {
            let rawJson: String
        }
        archiveTask = Task { [weak self] in
            do {
                let report: StarfishArchiveReportDTO = try await CloakFFI.invokeDetached(
                    "starfish.verify_archive",
                    params: Req(rawJson: raw)
                )
                guard let self, self.archiveRunID == runID, !Task.isCancelled else { return }
                self.archiveState = .verified(report)
            } catch {
                guard let self, self.archiveRunID == runID, !Task.isCancelled else { return }
                self.archiveState = .failed(error.localizedDescription)
            }
        }
    }

    func filteredMoves(from moves: [StarfishMoveDTO]) -> [StarfishMoveDTO] {
        let query = archiveFilter.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !query.isEmpty else { return moves }
        return moves.filter { move in
            move.bookmark.lowercased().contains(query)
                || move.destination.lowercased().contains(query)
                || move.item.lowercased().contains(query)
        }
    }

    // MARK: - Local Pay Draft

    func rebuildPayDraft() {
        guard !payAmount.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            payDraft = nil
            payError = nil
            return
        }
        do {
            payDraft = try TacitPayDraft.build(
                asset: payAsset,
                amountText: payAmount,
                memo: payMemo
            )
            payError = nil
        } catch {
            payDraft = nil
            payError = error.localizedDescription
        }
    }

    // MARK: - Real Local Vanity Salt Miner (QoS-Governed)

    func didEditVanityConfig() {
        guard vanityState != .idle else { return }
        stopVanityMining(clearResult: true)
    }

    func didEditProverConfig() {
        if case .failed = managedWorkerState {
            managedWorkerState = .stopped
        }
    }

    func disablePoolMiningForLoopback() {
        proverPoolMiningOptIn = false
        didEditProverConfig()
    }

    func startVanityMining() {
        let priorBest = vanityState.bestResult
        let priorTotal = vanityState.totalIterations
        if let pause = currentQoSPauseReason() {
            stopVanityMining(clearResult: false)
            refreshPreFlight()
            vanityState = .pausedByQoS(
                reason: pause,
                best: priorBest,
                totalIterations: priorTotal
            )
            return
        }
        let scheme = vanityScheme
        let deployerTrimmed = vanityDeployerInput.trimmingCharacters(in: .whitespacesAndNewlines)
        let initTrimmed = vanityInitCodeHashInput.trimmingCharacters(in: .whitespacesAndNewlines)

        if !deployerTrimmed.isEmpty && !EthereumAddressValidator.isValidAddress(deployerTrimmed, allowZero: false) {
            vanityState = .failed("Enter a valid non-zero 42-character EIP-55 deployer address.")
            return
        }
        if scheme == .eip1014Create2 && deployerTrimmed.isEmpty {
            vanityState = .failed("EIP-1014 CREATE2 requires a real deployer address.")
            return
        }
        if scheme.requiresInitCodeHash && !TacitActionBlockers.isValidNonZeroBytes32Hex(initTrimmed) {
            vanityState = .failed(
                "Enter a real non-zero 32-byte keccak256(initCode) hash (0x + 64 hex)."
            )
            return
        }

        stopVanityMining(clearResult: false)
        vanityRunID &+= 1
        let runID = vanityRunID
        let seedNonce = priorBest?.nextNonce ?? UInt64.random(in: 0..<UInt64.max)
        vanityState = .mining(best: priorBest, totalIterations: priorTotal)

        struct MineReq: Encodable, Sendable {
            let scheme: VanitySchemeKind
            let deployer: String?
            let initCodeHash: String?
            let chainId: UInt64
            let startNonce: UInt64
            let iterations: UInt32
        }
        vanityTask = Task { [weak self] in
            guard let self else { return }
            var nextNonce = seedNonce
            var totalRuns = priorTotal
            var best = priorBest
            while !Task.isCancelled && self.vanityRunID == runID {
                if let pause = self.currentQoSPauseReason() {
                    self.refreshPreFlight()
                    self.vanityState = .pausedByQoS(
                        reason: pause,
                        best: best,
                        totalIterations: totalRuns
                    )
                    return
                }
                do {
                    let batch: VanityBatchResultDTO = try await CloakFFI.invokeDetached(
                        "starfish.mine_vanity_batch",
                        params: MineReq(
                            scheme: scheme,
                            deployer: deployerTrimmed.isEmpty ? nil : deployerTrimmed,
                            initCodeHash: initTrimmed.isEmpty ? nil : initTrimmed,
                            chainId: 1,
                            startNonce: nextNonce,
                            iterations: Self.vanityBatchIterations
                        )
                    )
                    guard self.vanityRunID == runID, !Task.isCancelled else { return }
                    nextNonce = batch.nextNonce
                    totalRuns &+= UInt64(batch.iterationsRun)
                    if let cur = best {
                        let better = batch.leadingZeroBits > cur.leadingZeroBits
                            || (batch.leadingZeroBits == cur.leadingZeroBits
                                && batch.totalZeroBytes > cur.totalZeroBytes)
                        if better { best = batch }
                    } else {
                        best = batch
                    }
                    self.vanityState = .mining(best: best, totalIterations: totalRuns)
                    await Task.yield()
                } catch {
                    if self.vanityRunID == runID, !Task.isCancelled {
                        self.vanityState = .failed(error.localizedDescription)
                    }
                    return
                }
            }
        }
    }

    func stopVanityMining(clearResult: Bool) {
        vanityRunID &+= 1
        vanityTask?.cancel()
        vanityTask = nil
        if clearResult {
            vanityState = .idle
        } else if case .mining(let best, let total) = vanityState {
            vanityState = .stopped(best: best, totalIterations: total)
        }
    }

    // MARK: - Managed Sandboxed Swarm Workers (tacit-prover & tacit-p1ceremony)

    private func runBinaryIntake(
        kind: TacitManagedWorkerKind,
        title: String,
        message: String,
        types: [UTType],
        verify: @escaping @Sendable (URL) throws(TacitBinaryError) -> TacitVerifiedBinary,
        onVerified: @escaping @MainActor (TacitVerifiedBinary) -> Void
    ) {
        guard !modalPanelOpen, !managedWorkerState.isBusy else { return }
        let panel = NSOpenPanel()
        panel.title = title
        panel.message = message
        panel.allowsMultipleSelection = false
        panel.canChooseDirectories = false
        if !types.isEmpty { panel.allowedContentTypes = types }

        let openGen = teardownGen
        Task { @MainActor [weak self] in
            guard let self, let url = await self.presentSheetPanel(panel) else { return }
            guard self.teardownGen == openGen, !self.managedWorkerState.isBusy else { return }
            self.workerRunID &+= 1
            let runID = self.workerRunID
            self.workerTask?.cancel()
            self.managedWorkerState = .verifyingBinary(kind)
            self.workerTask = Task { [weak self] in
                let outcome: Result<TacitVerifiedBinary, TacitBinaryError> = await Task.detached(
                    priority: .userInitiated
                ) {
                    do throws(TacitBinaryError) {
                        return .success(try verify(url))
                    } catch {
                        return .failure(error)
                    }
                }.value
                guard let self, self.workerRunID == runID, !Task.isCancelled else { return }
                switch outcome {
                case .success(let verified):
                    onVerified(verified)
                    self.managedWorkerState = .stopped
                    self.workerLogRing.append(
                        "Verified \(kind.displayTitle) (\(verified.sha256Hex.prefix(12))…)"
                    )
                case .failure(let err):
                    self.managedWorkerState = .failed(err.localizedDescription)
                }
            }
        }
    }

    func chooseAndStageProverTarball() {
        let destDir = managedSwarmRoot.appending(path: "bin")
        runBinaryIntake(
            kind: .prover,
            title: "Verify & Stage tacit-prover-macos-arm64.tar.gz",
            message: "Select the official \(TacitBinaryPins.proverReleaseTag) archive. "
                + "Cloak verifies its pinned SHA-256 before unpacking into an owner-only (0700) folder.",
            types: [.gzip],
            verify: { url throws(TacitBinaryError) in
                try TacitBinaryVerifier.stageVerifiedTarGzBinary(
                    tarballURL: url,
                    expectedTarballSha256: TacitBinaryPins.proverDarwinArm64TarballSha256,
                    memberName: "tacit-prover",
                    kind: .prover,
                    destinationDir: destDir
                )
            },
            onVerified: { [weak self] bin in
                self?.verifiedProverBinary = bin
            }
        )
    }

    func chooseAndVerifyCeremonyBinary() {
        runBinaryIntake(
            kind: .ceremony,
            title: "Verify tacit-p1ceremony-darwin-arm64",
            message: "Select the downloaded \(TacitBinaryPins.ceremonyReleaseTag) binary. "
                + "Cloak verifies its pinned SHA-256 and rejects symlinks or world-writable paths.",
            types: [],
            verify: { url throws(TacitBinaryError) in
                try TacitBinaryVerifier.verifyDirectBinary(
                    at: url,
                    kind: .ceremony,
                    expectedSha256Hex: TacitBinaryPins.ceremonyDarwinArm64BinarySha256
                )
            },
            onVerified: { [weak self] bin in
                self?.verifiedCeremonyBinary = bin
            }
        )
    }

    func startManagedProver() {
        guard !managedWorkerState.isBusy else { return }
        guard let binary = verifiedProverBinary else {
            managedWorkerState = .failed("Verify and stage tacit-prover-macos-arm64.tar.gz first.")
            return
        }
        guard !isNetworkBlocked else {
            managedWorkerState = .failed(
                "Managed prover is paused while Local only / Offline mode is active."
            )
            return
        }
        if let pause = currentQoSPauseReason() {
            managedWorkerState = .pausedByQoS(kind: .prover, reason: pause)
            return
        }
        if proverPoolMiningOptIn && !isClearnetAllowed {
            managedWorkerState = .failed(
                "Remote proof-pool mining opens direct HTTPS (443) and requires All modes. "
                    + "Uncheck remote pool mining to run loopback-only in Anon only mode."
            )
            return
        }
        let payout = proverPayoutAddress.trimmingCharacters(in: .whitespacesAndNewlines)
        if proverPoolMiningOptIn && !EthereumAddressValidator.isValidAddress(payout, allowZero: false) {
            managedWorkerState = .failed(
                "Enter a valid non-zero EIP-55 payout address to enable remote pool mining."
            )
            return
        }

        let workDir = managedSwarmRoot.appending(path: "prover-home")
        var env: [String: String] = [
            "PATH": "/usr/bin:/bin",
            "HOME": workDir.path,
            "TMPDIR": workDir.appending(path: "tmp").path,
            "TACIT_PROVER_DIR": workDir.path,
        ]
        if proverPoolMiningOptIn { env["TACIT_MINE"] = payout }
        launchVerifiedWorker(
            binary: binary,
            arguments: ["serve"],
            workDirectory: workDir,
            sandboxPolicy: TacitSwarmSandboxPolicy.forProver(
                port: TacitBinaryPins.proverLoopbackPort,
                allowPoolHTTPS: proverPoolMiningOptIn
            ),
            environment: env,
            usesClearnet: proverPoolMiningOptIn,
            sandboxSummary: proverPoolMiningOptIn
                ? "sandbox-exec: localhost:47815 + HTTPS pool (443)"
                : "sandbox-exec: loopback localhost:47815 only",
            sleepReason: "Regents Cloak sandboxed tacit-prover"
        )
    }

    func startManagedCeremony() {
        guard !managedWorkerState.isBusy else { return }
        guard let binary = verifiedCeremonyBinary else {
            managedWorkerState = .failed(
                "Verify your local tacit-p1ceremony-darwin-arm64 binary first."
            )
            return
        }
        guard isClearnetAllowed else {
            managedWorkerState = .failed(
                "Phase-1 ceremony streams over direct HTTP (136.36.139.116:18518) and requires "
                    + "All modes. Disabled in Anon only (Tor-only) and Local only / Offline modes."
            )
            return
        }
        let preFlight = currentPreFlight()
        guard preFlight.readyToRun else {
            managedWorkerState = .failed(
                preFlight.qosPauseReason
                    ?? "Complete Disk (≥ 22 GB), CPU (≥ 4 cores), and transport opt-in checks first."
            )
            return
        }
        let workDir = managedSwarmRoot.appending(path: "ceremony-home")
        launchVerifiedWorker(
            binary: binary,
            arguments: ["--coordinator", TacitBinaryPins.ceremonyCoordinatorURL],
            workDirectory: workDir,
            sandboxPolicy: TacitSwarmSandboxPolicy.forCeremony(),
            environment: [
                "PATH": "/usr/bin:/bin",
                "HOME": workDir.path,
                "TMPDIR": workDir.appending(path: "tmp").path,
            ],
            usesClearnet: true,
            sandboxSummary: "sandbox-exec: outbound TCP 18518 only",
            sleepReason: "Regents Cloak BLS12-381 Phase-1 ceremony contribution"
        )
    }

    func stopManagedWorker(resetState: Bool) {
        workerRunID &+= 1
        workerTask?.cancel()
        workerTask = nil
        qosWatchTask?.cancel()
        qosWatchTask = nil
        activeWorker?.stop()
        activeWorker = nil
        activeWorkerUsesClearnet = false
        activeWorkerKind = nil
        releaseSleepGuard()
        if resetState { managedWorkerState = .stopped }
    }

    private func launchVerifiedWorker(
        binary: TacitVerifiedBinary,
        arguments: [String],
        workDirectory: URL,
        sandboxPolicy: String,
        environment: [String: String],
        usesClearnet: Bool,
        sandboxSummary: String,
        sleepReason: String
    ) {
        stopManagedWorker(resetState: false)
        workerRunID &+= 1
        let runID = workerRunID
        activeWorkerUsesClearnet = usesClearnet
        activeWorkerKind = binary.kind
        managedWorkerState = .starting(binary.kind)
        workerLogRing.clear()
        workerLogRing.append("Re-verifying SHA-256 before sandboxed exec…")

        workerTask = Task { [weak self] in
            guard let self else { return }
            let recheck: Result<TacitVerifiedBinary, TacitBinaryError> = await Task.detached(
                priority: .userInitiated
            ) {
                do throws(TacitBinaryError) {
                    return .success(
                        try TacitBinaryVerifier.verifyDirectBinary(
                            at: URL(filePath: binary.executablePath),
                            kind: binary.kind,
                            expectedSha256Hex: binary.sha256Hex,
                            officialPin: binary.verifiedAgainstOfficialPin
                        )
                    )
                } catch {
                    return .failure(error)
                }
            }.value

            guard self.workerRunID == runID, !Task.isCancelled else { return }
            if self.isNetworkBlocked || (usesClearnet && !self.isClearnetAllowed) {
                self.activeWorkerUsesClearnet = false
                self.activeWorkerKind = nil
                self.managedWorkerState = .pausedByQoS(
                    kind: binary.kind,
                    reason: usesClearnet
                        ? "Blocked because Anon only (Tor-only) / Offline forbids clearnet egress."
                        : "Stopped because Local only / Offline mode became active."
                )
                return
            }
            switch recheck {
            case .failure(let err):
                self.activeWorkerUsesClearnet = false
                self.activeWorkerKind = nil
                self.managedWorkerState = .failed(
                    "Pre-exec integrity check failed: \(err.localizedDescription)"
                )
            case .success(let verified):
                do {
                    try FileManager.default.createDirectory(
                        at: workDirectory.appending(path: "tmp"),
                        withIntermediateDirectories: true,
                        attributes: [.posixPermissions: 0o700]
                    )
                    let proc = try TacitSandboxedWorkerProcess.launch(
                        binary: verified,
                        arguments: arguments,
                        workDirectory: workDirectory,
                        sandboxPolicy: sandboxPolicy,
                        environment: environment,
                        onLines: { [weak self] lines in
                            Task { @MainActor [weak self] in
                                guard let self, self.workerRunID == runID else { return }
                                lines.forEach { self.workerLogRing.append($0) }
                            }
                        },
                        onExit: { [weak self] code in
                            Task { @MainActor [weak self] in
                                guard let self, self.workerRunID == runID else { return }
                                self.activeWorker = nil
                                self.activeWorkerUsesClearnet = false
                                self.activeWorkerKind = nil
                                self.qosWatchTask?.cancel()
                                self.qosWatchTask = nil
                                self.releaseSleepGuard()
                                self.managedWorkerState = .exited(
                                    kind: verified.kind,
                                    exitCode: code
                                )
                            }
                        }
                    )
                    self.activeWorker = proc
                    self.acquireSleepGuard(reason: sleepReason)
                    self.managedWorkerState = .running(
                        kind: verified.kind,
                        pid: proc.pid,
                        sandboxSummary: sandboxSummary
                    )
                    self.startWorkerQoSWatch(
                        kind: verified.kind,
                        usesClearnet: usesClearnet,
                        runID: runID
                    )
                    if verified.kind == .prover {
                        Task { @MainActor [weak self] in
                            try? await Task.sleep(for: .milliseconds(1_200))
                            guard let self,
                                  self.workerRunID == runID,
                                  self.managedWorkerState.isRunning,
                                  !self.isNetworkBlocked else { return }
                            self.probeLocalProver()
                        }
                    }
                } catch {
                    self.activeWorkerUsesClearnet = false
                    self.activeWorkerKind = nil
                    self.releaseSleepGuard()
                    self.managedWorkerState = .failed(
                        "Failed to start sandboxed \(verified.kind.displayTitle): \(error.localizedDescription)"
                    )
                }
            }
        }
    }

    private func startWorkerQoSWatch(
        kind: TacitManagedWorkerKind,
        usesClearnet: Bool,
        runID: UInt64
    ) {
        qosWatchTask?.cancel()
        qosWatchTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(5))
                guard let self, !Task.isCancelled, self.workerRunID == runID else { return }
                if self.isNetworkBlocked {
                    self.stopManagedWorker(resetState: false)
                    self.managedWorkerState = .pausedByQoS(
                        kind: kind,
                        reason: "Stopped because Local only / Offline mode became active."
                    )
                    return
                }
                if usesClearnet && !self.isClearnetAllowed {
                    self.stopManagedWorker(resetState: false)
                    self.managedWorkerState = .pausedByQoS(
                        kind: kind,
                        reason: "Stopped because Anon only (Tor-only) forbids direct clearnet egress."
                    )
                    return
                }
                if let pause = self.currentQoSPauseReason() {
                    self.stopManagedWorker(resetState: false)
                    self.refreshPreFlight()
                    self.managedWorkerState = .pausedByQoS(kind: kind, reason: pause)
                    return
                }
            }
        }
    }

    private func acquireSleepGuard(reason: String) {
        guard sleepActivityToken == nil else { return }
        sleepActivityToken = ProcessInfo.processInfo.beginActivity(
            options: [.idleSystemSleepDisabled, .suddenTerminationDisabled],
            reason: reason
        )
    }

    private func releaseSleepGuard() {
        guard let token = sleepActivityToken else { return }
        ProcessInfo.processInfo.endActivity(token)
        sleepActivityToken = nil
    }

    // MARK: - Host Pre-Flight & Local Prover Health Probe

    private func currentQoSPauseReason() -> String? {
        let settings = AppSettings.standard
        let policy = ServingQoSPolicy(
            pauseOnBattery: settings.servingPauseOnBattery,
            pauseOnHighThermal: settings.servingPauseOnHighThermal,
            quietHoursEnabled: settings.servingQuietHoursEnabled,
            quietStartHour: settings.servingQuietStartHour,
            quietEndHour: settings.servingQuietEndHour,
            idleAfterMinutes: settings.servingIdleAfterMinutes
        )
        let decision = ServingQoS.evaluate(
            policy: policy,
            condition: AppDelegate.liveServingHostCondition()
        )
        if case .pause(let reason) = decision { return reason.summary }
        return nil
    }

    func refreshPreFlight() {
        preFlight = currentPreFlight()
    }

    func currentPreFlight() -> TacitCeremonyPreFlight {
        let homeURL = URL(fileURLWithPath: NSHomeDirectory())
        let vals = try? homeURL.resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey])
        let updated = TacitCeremonyPreFlight(
            freeBytes: vals?.volumeAvailableCapacityForImportantUsage ?? 0,
            cpuCores: ProcessInfo.processInfo.activeProcessorCount,
            qosPauseReason: currentQoSPauseReason(),
            transportOptIn: ceremonyTransportOptIn
        )
        preFlight = updated
        return updated
    }

    func probeLocalProver() {
        guard !isNetworkBlocked else {
            cancelProverProbe()
            proverState = .unavailable("Loopback probe paused while Offline / Local only is active.")
            return
        }
        proverRunID &+= 1
        let runID = proverRunID
        proverTask?.cancel()
        proverState = .probing
        let url = URL(string: "http://127.0.0.1:47815/health")!
        proverTask = Task { [weak self] in
            let session = URLSession.cloakEphemeralNoRedirect(
                requestTimeout: 3,
                resourceTimeout: 4,
                bypassProxies: true
            )
            defer { session.invalidateAndCancel() }
            let next: ProverState = await withTaskCancellationHandler {
                do {
                    let (data, response) = try await session.data(from: url)
                    let code = (response as? HTTPURLResponse)?.statusCode ?? 0
                    guard (200..<300).contains(code), data.count <= Self.maxLoopbackBytes else {
                        return .unavailable("HTTP \(code) from local prover")
                    }
                    let raw = String(data: data.prefix(120), encoding: .utf8) ?? ""
                    let clean = TacitProcessLogRing.sanitizeLine(raw, maxLength: 120)
                    return .healthy("Running on 127.0.0.1:47815 (\(clean.isEmpty ? "healthy" : clean))")
                } catch {
                    return .unavailable(
                        "Not running locally (stage tacit-prover-v0.7.1 below or use remote CUDA node)"
                    )
                }
            } onCancel: {
                session.invalidateAndCancel()
            }
            guard let self, self.proverRunID == runID, !Task.isCancelled else { return }
            self.proverState = next
        }
    }

    private func fireRustCancel(requestId: String) {
        struct CancelReq: Encodable, Sendable { let requestId: String }
        struct CancelRes: Decodable, Sendable { let canceled: Bool }
        Task.detached(priority: .utility) {
            let _: CancelRes? = try? await CloakFFI.invokeDetached(
                "starfish.cancel",
                params: CancelReq(requestId: requestId)
            )
        }
    }

    private func cancelProverProbe() {
        proverRunID &+= 1
        proverTask?.cancel()
        proverTask = nil
        if proverState.isProbing { proverState = .unchecked }
    }

    private func cancelArchiveVerification() {
        archiveRunID &+= 1
        archiveTask?.cancel()
        archiveTask = nil
    }
}
