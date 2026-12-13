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
/// Zero external network calls (loopback-only on-demand health probe), zero disk/UserDefaults writes.
@MainActor @Observable
final class TacitPreviewSession {
    static let shared = TacitPreviewSession()
    private static let maxLoopbackBytes = 1_048_576

    enum Tab: String, CaseIterable, Identifiable, Sendable {
        case starfish = "STARFISH V2", swarm = "Swarm Node", payPQ = "Pay & PQ"
        var id: Self { self }
    }

    var selectedTab: Tab = .starfish
    let registry: TacitRegistrySnapshotDTO? = try? CloakFFI.invoke("starfish.registry")

    var archiveInput = "", archiveFilter = ""
    private(set) var archiveReport: StarfishArchiveReportDTO?
    private(set) var archiveError: String?
    private(set) var verifyingArchive = false

    private(set) var probingProver = false
    private(set) var localProverStatus = "Not checked (on-demand loopback probe only)"
    private(set) var localProverReachable = false
    var ceremonyTransportOptIn = false

    var payAsset: TacitAsset = .eth
    var payAmount = "", payMemo = ""
    private(set) var payDraft: TacitPayDraft?
    private(set) var payError: String?

    @ObservationIgnored private var proverTask, archiveTask: Task<Void, Never>?

    private init() {
        PrivateFundsLifecycle.shared.registerAdapter(.init(
            id: "tacit",
            deactivate: { [weak self] _ in self?.teardownVolatileState() },
            profileChanged: { [weak self] _ in
                guard let self else { return }
                if AppSettings.standard.offlineSessionEnforced || AppSettings.standard.securityProfile == .localOnly {
                    self.teardownVolatileState()
                } else {
                    self.proverTask?.cancel()
                }
            },
            stopForQuit: { [weak self] in self?.teardownVolatileState() }
        ))
    }

    func teardownVolatileState() {
        proverTask?.cancel(); proverTask = nil
        archiveTask?.cancel(); archiveTask = nil
        archiveInput = ""; archiveFilter = ""; archiveReport = nil; archiveError = nil; verifyingArchive = false
        payAmount = ""; payMemo = ""; payDraft = nil; payError = nil
        ceremonyTransportOptIn = false; probingProver = false
    }

    func rebuildPayDraft() {
        guard !payAmount.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { payDraft = nil; payError = nil; return }
        do { payDraft = try TacitPayDraft.build(asset: payAsset, amountText: payAmount, memo: payMemo); payError = nil }
        catch { payDraft = nil; payError = error.localizedDescription }
    }

    func verifyArchive() {
        archiveTask?.cancel()
        let raw = archiveInput; archiveError = nil; archiveReport = nil; verifyingArchive = true
        struct Req: Encodable, Sendable { let rawJson: String }
        archiveTask = Task { [weak self] in
            defer { self?.verifyingArchive = false }
            do {
                let r: StarfishArchiveReportDTO = try await CloakFFI.invokeDetached("starfish.verify_archive", params: Req(rawJson: raw))
                if !Task.isCancelled { self?.archiveReport = r }
            } catch { if !Task.isCancelled { self?.archiveError = error.localizedDescription } }
        }
    }

    var filteredArchiveMoves: [StarfishMoveDTO] {
        guard let moves = archiveReport?.moves else { return [] }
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
        guard !AppSettings.standard.offlineSessionEnforced else {
            localProverReachable = false; localProverStatus = "Loopback probe paused while Offline Session is enforced."; return
        }
        proverTask?.cancel(); probingProver = true
        let url = URL(string: "http://127.0.0.1:47815/health")!
        proverTask = Task { [weak self] in
            guard let self else { return }
            defer { self.probingProver = false }
            let session = URLSession.cloakEphemeralNoRedirect(requestTimeout: 3, resourceTimeout: 4, bypassProxies: true)
            defer { session.invalidateAndCancel() }
            let result: (Bool, String) = await withTaskCancellationHandler {
                do {
                    let (data, resp) = try await session.data(from: url)
                    let code = (resp as? HTTPURLResponse)?.statusCode ?? 0
                    guard (200..<300).contains(code), data.count <= Self.maxLoopbackBytes else { return (false, "HTTP \(code) from local prover") }
                    let preview = String(data: data.prefix(120), encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "ok"
                    return (true, "Running on 127.0.0.1:47815 (\(preview.isEmpty ? "healthy" : preview))")
                } catch { return (false, "Not running locally (install tacit-prover-v0.7.1 or use remote CUDA node)") }
            } onCancel: { session.invalidateAndCancel() }
            guard !Task.isCancelled else { return }
            self.localProverReachable = result.0; self.localProverStatus = result.1
        }
    }
}
#endif
