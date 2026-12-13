#if CLOAK_DEV_PRIVATE_FUNDS
import CloakChat
import CloakControl
import CloakDarkbloom
import CloakFFI
import Foundation
import Observation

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

/// Strictly volatile in-memory `@MainActor` session for dev-gated Tacit V2 STARFISH,
/// Swarm Node (`tacit.finance/prove/`), and local Pay/PQ review.
/// Explicit FSMs prevent stale async results, clear races, and post-teardown leaks.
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

    enum Tab: String, CaseIterable, Identifiable, Sendable {
        case starfish = "STARFISH V2"
        case swarm = "Swarm Node"
        case payPQ = "Pay & PQ"

        var id: Self { self }
    }

    enum ArchiveState: Equatable, Sendable {
        case idle
        case verifying
        case verified(StarfishArchiveReportDTO)
        case failed(String)

        var isVerifying: Bool {
            if case .verifying = self {
                return true
            }
            return false
        }
    }

    enum ProverState: Equatable, Sendable {
        case unchecked
        case probing
        case healthy(String)
        case unavailable(String)

        var isProbing: Bool {
            if case .probing = self {
                return true
            }
            return false
        }

        var isHealthy: Bool {
            if case .healthy = self {
                return true
            }
            return false
        }

        var statusText: String {
            switch self {
            case .unchecked:
                "Not checked (on-demand loopback probe only)"
            case .probing:
                "Checking http://127.0.0.1:47815/health…"
            case .healthy(let summary), .unavailable(let summary):
                summary
            }
        }
    }

    var selectedTab: Tab = .starfish
    private(set) var registry: TacitRegistrySnapshotDTO?

    var archiveInput = ""
    var archiveFilter = ""
    private(set) var archiveState: ArchiveState = .idle
    private(set) var proverState: ProverState = .unchecked
    var ceremonyTransportOptIn = false

    var payAsset: TacitAsset = .eth
    var payAmount = ""
    var payMemo = ""
    private(set) var payDraft: TacitPayDraft?
    private(set) var payError: String?

    @ObservationIgnored private var proverTask: Task<Void, Never>?
    @ObservationIgnored private var archiveTask: Task<Void, Never>?
    @ObservationIgnored private var registryTask: Task<Void, Never>?
    @ObservationIgnored private var proverRunID: UInt64 = 0
    @ObservationIgnored private var archiveRunID: UInt64 = 0

    private init() {
        PrivateFundsLifecycle.shared.registerAdapter(.init(
            id: "tacit",
            deactivate: { [weak self] _ in
                self?.teardownVolatileState()
            },
            profileChanged: { [weak self] _ in
                guard let self else { return }
                let locked = AppSettings.standard.offlineSessionEnforced
                    || AppSettings.standard.securityProfile == .localOnly
                if locked {
                    self.teardownVolatileState()
                } else {
                    self.cancelProverProbe()
                    if self.proverState.isProbing {
                        self.proverState = .unchecked
                    }
                }
            },
            stopForQuit: { [weak self] in
                self?.teardownVolatileState()
            }
        ))
    }

    func ensureRegistryLoaded() {
        guard registry == nil, registryTask == nil else { return }
        registryTask = Task { [weak self] in
            let loaded: TacitRegistrySnapshotDTO? = try? await CloakFFI.invokeDetached(
                "starfish.registry"
            )
            guard let self else { return }
            self.registryTask = nil
            if let loaded {
                self.registry = loaded
            }
        }
    }

    func teardownVolatileState() {
        cancelProverProbe()
        cancelArchiveVerification()
        selectedTab = .starfish
        archiveInput = ""
        archiveFilter = ""
        archiveState = .idle
        proverState = .unchecked
        ceremonyTransportOptIn = false
        payAmount = ""
        payMemo = ""
        payDraft = nil
        payError = nil
    }

    func clearArchive() {
        cancelArchiveVerification()
        archiveInput = ""
        archiveFilter = ""
        archiveState = .idle
    }

    func didEditArchiveInput() {
        guard archiveState != .idle else { return }
        cancelArchiveVerification()
        archiveState = .idle
        archiveFilter = ""
    }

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

    func verifyArchive() {
        archiveRunID &+= 1
        let runID = archiveRunID
        archiveTask?.cancel()
        let raw = archiveInput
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

    func currentPreFlight() -> TacitCeremonyPreFlight {
        let settings = AppSettings.standard
        let homeURL = URL(fileURLWithPath: NSHomeDirectory())
        let resourceValues = try? homeURL.resourceValues(
            forKeys: [.volumeAvailableCapacityForImportantUsageKey]
        )
        let freeBytes = resourceValues?.volumeAvailableCapacityForImportantUsage ?? 0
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
        let pauseReason: String? = if case .pause(let reason) = decision {
            reason.summary
        } else {
            nil
        }
        return TacitCeremonyPreFlight(
            freeBytes: freeBytes,
            cpuCores: ProcessInfo.processInfo.activeProcessorCount,
            qosPauseReason: pauseReason,
            transportOptIn: ceremonyTransportOptIn
        )
    }

    func probeLocalProver() {
        let blocked = AppSettings.standard.offlineSessionEnforced
            || AppSettings.standard.securityProfile == .localOnly
        guard !blocked else {
            cancelProverProbe()
            proverState = .unavailable(
                "Loopback probe paused while Offline / Local only is active."
            )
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
                    let clean = Self.sanitizeSingleLine(raw)
                    let label = clean.isEmpty ? "healthy" : clean
                    return .healthy("Running on 127.0.0.1:47815 (\(label))")
                } catch {
                    return .unavailable(
                        "Not running locally (install tacit-prover-v0.7.1 or use remote CUDA node)"
                    )
                }
            } onCancel: {
                session.invalidateAndCancel()
            }
            guard let self, self.proverRunID == runID, !Task.isCancelled else { return }
            self.proverState = next
        }
    }

    private func cancelProverProbe() {
        proverRunID &+= 1
        proverTask?.cancel()
        proverTask = nil
    }

    private func cancelArchiveVerification() {
        archiveRunID &+= 1
        archiveTask?.cancel()
        archiveTask = nil
    }

    private nonisolated static func sanitizeSingleLine(_ text: String) -> String {
        let stripped = text.unicodeScalars.filter { scalar in
            let v = scalar.value
            let isForbidden = (0x202A...0x202E).contains(v)
                || (0x2066...0x2069).contains(v)
                || (v < 0x20 && v != 0x09 && v != 0x0A && v != 0x0D)
                || v == 0x7F
            return !isForbidden
        }
        return String(String.UnicodeScalarView(stripped))
            .components(separatedBy: .whitespacesAndNewlines)
            .filter { !$0.isEmpty }
            .joined(separator: " ")
    }
}
#endif
