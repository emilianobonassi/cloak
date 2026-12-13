#if CLOAK_DEV_PRIVATE_FUNDS
import CloakChat
import CloakControl
import CloakDarkbloom
import CloakFFI
import Foundation
import Observation

struct StarfishMoveDTO: Decodable, Equatable, Sendable, Identifiable {
    let block, position: Int; let bookmark, destination, item: String; let totals: [String: String]
    var id: String { "\(block):\(position):\(item)" }
}
struct StarfishArchiveReportDTO: Decodable, Equatable, Sendable {
    let example: Bool; let chainId: UInt64; let blockCount: Int; let moves: [StarfishMoveDTO]
}
struct TacitContractEntryDTO: Decodable, Equatable, Sendable, Identifiable {
    let label, address, category, note: String
    var id: String { address }
}
struct TacitRegistrySnapshotDTO: Decodable, Equatable, Sendable {
    let quantumStatusNotice, ceremonyTransportDisclosure: String
    let contracts: [TacitContractEntryDTO]
}

/// Strictly volatile in-memory `@MainActor` session for dev-gated Tacit V2 STARFISH,
/// Swarm Node (`tacit.finance/prove/`), and local Pay/PQ review.
/// Explicit FSMs prevent stale async results, clear races, and post-teardown leaks.
@MainActor @Observable
final class TacitPreviewSession {
    static let shared = TacitPreviewSession()
    static let fallbackQuantumNotice = "V2 block proofs on the Ziren leg are hash-based, with no known quantum attack. Their parameters are chosen for a stated target under named assumptions, and a complete quantum security proof does not exist yet. Note memos are hybrid ML-KEM-768 and secp256k1, so reading one takes breaking both."
    private static let maxLoopbackBytes = 1_048_576

    enum Tab: String, CaseIterable, Identifiable, Sendable {
        case starfish = "STARFISH V2", swarm = "Swarm Node", payPQ = "Pay & PQ"
        var id: Self { self }
    }
    enum ArchiveState: Equatable, Sendable {
        case idle, verifying, verified(StarfishArchiveReportDTO), failed(String)
        var isVerifying: Bool { if case .verifying = self { true } else { false } }
    }
    enum ProverState: Equatable, Sendable {
        case unchecked, probing, healthy(String), unavailable(String)
        var isProbing: Bool { if case .probing = self { true } else { false } }
        var isHealthy: Bool { if case .healthy = self { true } else { false } }
        var statusText: String {
            switch self {
            case .unchecked: "Not checked (on-demand loopback probe only)"
            case .probing: "Checking http://127.0.0.1:47815/health…"
            case .healthy(let s), .unavailable(let s): s
            }
        }
    }

    var selectedTab: Tab = .starfish
    let registry: TacitRegistrySnapshotDTO? = try? CloakFFI.invoke("starfish.registry")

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
    @ObservationIgnored private var proverRunID: UInt64 = 0
    @ObservationIgnored private var archiveRunID: UInt64 = 0

    private init() {
        PrivateFundsLifecycle.shared.registerAdapter(.init(
            id: "tacit",
            deactivate: { [weak self] _ in self?.teardownVolatileState() },
            profileChanged: { [weak self] _ in
                guard let self else { return }
                if AppSettings.standard.offlineSessionEnforced || AppSettings.standard.securityProfile == .localOnly {
                    self.teardownVolatileState()
                } else {
                    self.proverRunID &+= 1; self.proverTask?.cancel(); self.proverTask = nil
                    if self.proverState.isProbing { self.proverState = .unchecked }
                }
            },
            stopForQuit: { [weak self] in self?.teardownVolatileState() }
        ))
    }

    func teardownVolatileState() {
        proverRunID &+= 1; proverTask?.cancel(); proverTask = nil
        archiveRunID &+= 1; archiveTask?.cancel(); archiveTask = nil
        selectedTab = .starfish
        archiveInput = ""; archiveFilter = ""; archiveState = .idle
        proverState = .unchecked; ceremonyTransportOptIn = false
        payAmount = ""; payMemo = ""; payDraft = nil; payError = nil
    }

    func clearArchive() {
        archiveRunID &+= 1; archiveTask?.cancel(); archiveTask = nil
        archiveInput = ""; archiveFilter = ""; archiveState = .idle
    }

    func didEditArchiveInput() {
        guard archiveState != .idle else { return }
        archiveRunID &+= 1; archiveTask?.cancel(); archiveTask = nil
        archiveState = .idle; archiveFilter = ""
    }

    func rebuildPayDraft() {
        guard !payAmount.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { payDraft = nil; payError = nil; return }
        do { payDraft = try TacitPayDraft.build(asset: payAsset, amountText: payAmount, memo: payMemo); payError = nil }
        catch { payDraft = nil; payError = error.localizedDescription }
    }

    func verifyArchive() {
        archiveRunID &+= 1; let runID = archiveRunID
        archiveTask?.cancel()
        let raw = archiveInput; archiveState = .verifying
        struct Req: Encodable, Sendable { let rawJson: String }
        archiveTask = Task { [weak self] in
            do {
                let r: StarfishArchiveReportDTO = try await CloakFFI.invokeDetached("starfish.verify_archive", params: Req(rawJson: raw))
                guard let self, self.archiveRunID == runID, !Task.isCancelled else { return }
                self.archiveState = .verified(r)
            } catch {
                guard let self, self.archiveRunID == runID, !Task.isCancelled else { return }
                self.archiveState = .failed(error.localizedDescription)
            }
        }
    }

    func filteredMoves(from moves: [StarfishMoveDTO]) -> [StarfishMoveDTO] {
        let q = archiveFilter.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !q.isEmpty else { return moves }
        return moves.filter { $0.bookmark.lowercased().contains(q) || $0.destination.lowercased().contains(q) || $0.item.lowercased().contains(q) }
    }

    func currentPreFlight() -> TacitCeremonyPreFlight {
        let s = AppSettings.standard
        let free = (try? URL(fileURLWithPath: NSHomeDirectory()).resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey]).volumeAvailableCapacityForImportantUsage) ?? 0
        let policy = ServingQoSPolicy(
            pauseOnBattery: s.servingPauseOnBattery, pauseOnHighThermal: s.servingPauseOnHighThermal,
            quietHoursEnabled: s.servingQuietHoursEnabled, quietStartHour: s.servingQuietStartHour,
            quietEndHour: s.servingQuietEndHour, idleAfterMinutes: s.servingIdleAfterMinutes
        )
        let pause: String? = if case .pause(let r) = ServingQoS.evaluate(policy: policy, condition: AppDelegate.liveServingHostCondition()) { r.summary } else { nil }
        return TacitCeremonyPreFlight(freeBytes: free, cpuCores: ProcessInfo.processInfo.activeProcessorCount, qosPauseReason: pause, transportOptIn: ceremonyTransportOptIn)
    }

    func probeLocalProver() {
        guard !AppSettings.standard.offlineSessionEnforced && AppSettings.standard.securityProfile != .localOnly else {
            proverRunID &+= 1; proverTask?.cancel(); proverTask = nil
            proverState = .unavailable("Loopback probe paused while Offline / Local only is active.")
            return
        }
        proverRunID &+= 1; let runID = proverRunID
        proverTask?.cancel(); proverState = .probing
        let url = URL(string: "http://127.0.0.1:47815/health")!
        proverTask = Task { [weak self] in
            let session = URLSession.cloakEphemeralNoRedirect(requestTimeout: 3, resourceTimeout: 4, bypassProxies: true)
            defer { session.invalidateAndCancel() }
            let next: ProverState = await withTaskCancellationHandler {
                do {
                    let (data, resp) = try await session.data(from: url)
                    let code = (resp as? HTTPURLResponse)?.statusCode ?? 0
                    guard (200..<300).contains(code), data.count <= Self.maxLoopbackBytes else { return .unavailable("HTTP \(code) from local prover") }
                    let raw = String(data: data.prefix(120), encoding: .utf8) ?? ""
                    let clean = Self.sanitizeSingleLine(raw)
                    return .healthy("Running on 127.0.0.1:47815 (\(clean.isEmpty ? "healthy" : clean))")
                } catch { return .unavailable("Not running locally (install tacit-prover-v0.7.1 or use remote CUDA node)") }
            } onCancel: { session.invalidateAndCancel() }
            guard let self, self.proverRunID == runID, !Task.isCancelled else { return }
            self.proverState = next
        }
    }

    private nonisolated static func sanitizeSingleLine(_ text: String) -> String {
        let stripped = text.unicodeScalars.filter { s in
            let v = s.value
            return !((0x202A...0x202E).contains(v) || (0x2066...0x2069).contains(v) || (v < 0x20 && v != 0x09 && v != 0x0A && v != 0x0D) || v == 0x7F)
        }
        return String(String.UnicodeScalarView(stripped))
            .components(separatedBy: .whitespacesAndNewlines)
            .filter { !$0.isEmpty }
            .joined(separator: " ")
    }
}
#endif
