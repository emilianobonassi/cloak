import CloakChat
import CloakDoor
import CloakSupervisor
import Foundation
import Observation
import os
import Synchronization

/// Shared Tor identity pair + Keychain lifecycle for NEAR-helper-backed modes (`NearMode`, `PhalaMode`).
@MainActor
protocol NearKeyedMode: AnyObject {
    var supervisor: Supervisor { get }
    var settings: AppSettings { get }
    var hasKey: Bool? { get set }
    var keyGeneration: UInt64 { get set }
    var serviceIdentity: String { get set }
    var intelIdentity: String { get set }
    var modeLogger: Logger { get }
    static var keyLabel: String { get }
    static func checkHasKey() async throws(Keychain.Failure) -> Bool
    static func storeKey(_ key: String) async throws(Keychain.Failure)
    static func removeKey() async throws(Keychain.Failure)
    func didSaveKey()
    func didRemoveKey()
}

extension NearKeyedMode {
    func rotateTorIdentities() { serviceIdentity = Chat.newIdentity(); intelIdentity = Chat.newIdentity() }
    func rotateTorIfNeeded(after stop: NearStop, useTor: Bool) {
        if useTor, [.fetch, .connect, .send, .status].contains(stop.kind) { rotateTorIdentities() }
    }
    func resolveRoute(allowed: Bool, useTor: Bool) -> NearRoute? {
        guard allowed, !settings.offlineSessionEnforced else { return nil }
        guard useTor else { return .direct }
        return supervisor.torSocket.map { .tor(socket: $0, service: serviceIdentity, intel: intelIdentity) }
    }
    func find() async throws(Keychain.Failure) {
        keyGeneration &+= 1; let gen = keyGeneration
        do throws(Keychain.Failure) {
            let found = try await Self.checkHasKey()
            if keyGeneration == gen { hasKey = found }
        } catch { modeLogger.error("cannot read whether a \(Self.keyLabel, privacy: .public) key is kept: \(error.description, privacy: .public)"); throw error }
    }
    func save(_ key: String) async throws(Keychain.Failure) {
        do throws(Keychain.Failure) {
            try await Self.storeKey(key); keyGeneration &+= 1; hasKey = true; didSaveKey()
        } catch { modeLogger.error("cannot keep the \(Self.keyLabel, privacy: .public) key: \(error.description, privacy: .public)"); throw error }
    }
    func remove() async throws(Keychain.Failure) {
        do throws(Keychain.Failure) {
            try await Self.removeKey(); keyGeneration &+= 1; hasKey = false; didRemoveKey()
        } catch { modeLogger.error("cannot remove the \(Self.keyLabel, privacy: .public) key: \(error.description, privacy: .public)"); throw error }
    }
    func didSaveKey() {}
    func didRemoveKey() {}
}

@MainActor
@Observable
final class NearMode: NearKeyedMode {
    static let keyLabel = "NEAR"
    static func checkHasKey() async throws(Keychain.Failure) -> Bool { try await NearKeychain.has() }
    static func storeKey(_ key: String) async throws(Keychain.Failure) { try await NearKeychain.store(key) }
    static func removeKey() async throws(Keychain.Failure) { try await NearKeychain.remove() }
    enum KeyVerification: Equatable, Sendable { case unchecked, verified, rejected }
    struct CryptoSessionEntry: Identifiable, Sendable, Equatable {
        let id = UUID(); let recordedAt: Date; let routeLabel, tlsProtocol, tlsKeyExchange: String
        let tlsCipherSuite: String?; let isHybridPostQuantum: Bool
    }

    struct Partial: Sendable, Equatable { let press: UInt64; let text: String }
    let near: Near; let supervisor: Supervisor; let settings: AppSettings; let traces: NearTraces
    var hasKey: Bool?
    private(set) var partial: [UUID: Partial] = [:]
    private(set) var keyVerification = KeyVerification.unchecked
    private(set) var cryptoSessions: [CryptoSessionEntry] = []
    private(set) var models: [NearModel] = NearModel.defaultCatalog
    private(set) var loadingModels = false
    private(set) var hasLoadedLiveModels = false
    private(set) var modelsError: String?
    private var proofsByModel: [String: NearProof] = [:]
    private(set) var checking: Date?
    private(set) var checkStop: NearStop?
    @ObservationIgnored private var checks = 0
    @ObservationIgnored private var checkGeneration: UInt64 = 0
    @ObservationIgnored private var modelsGeneration: UInt64 = 0
    @ObservationIgnored private var presses: UInt64 = 0
    @ObservationIgnored private var activeStreamTasks: [UUID: Task<(text: String, proof: NearProof, tokens: Tokens?, signature: NearResponseSignature?), any Error>] = [:]
    @ObservationIgnored var keyGeneration: UInt64 = 0
    var serviceIdentity = Chat.newIdentity()
    var intelIdentity = Chat.newIdentity()
    @ObservationIgnored let modeLogger = Logger(subsystem: "sh.regents.cloak.app", category: "near")
    private static let maxCryptoSessions = 12

    init(near: Near, supervisor: Supervisor, settings: AppSettings) {
        self.near = near; self.supervisor = supervisor; self.settings = settings; self.traces = NearTraces(settings: settings)
        Task { try? await find() }
    }

    var negotiatedCryptoSummary: String? {
        guard !cryptoSessions.isEmpty else { return nil }
        let fmt = ISO8601DateFormatter()
        return cryptoSessions.map { e in
            "\(fmt.string(from: e.recordedAt)) | \(e.routeLabel) | \(e.tlsProtocol) · \(e.tlsKeyExchange)\(e.tlsCipherSuite.map { " · \($0)" } ?? "") [\(e.isHybridPostQuantum ? "hybrid-PQ" : "classical-ECC")]"
        }.joined(separator: "\n")
    }

    private func recordCryptoSession(from proof: NearProof, route: NearRoute) {
        guard let kex = proof.tlsKeyExchange else { return }
        cryptoSessions.insert(CryptoSessionEntry(recordedAt: .now, routeLabel: route == .direct ? "Direct" : "Tor",
            tlsProtocol: proof.tlsProtocol ?? "TLS", tlsKeyExchange: kex, tlsCipherSuite: proof.tlsCipherSuite,
            isHybridPostQuantum: proof.isHybridPostQuantumTLS), at: 0)
        if cryptoSessions.count > Self.maxCryptoSessions { cryptoSessions.removeLast(cryptoSessions.count - Self.maxCryptoSessions) }
    }

    var selectedModelID: String { settings.nearModel }
    var selectedModel: NearModel {
        models.first { $0.id == selectedModelID } ?? NearModel.defaultCatalog.first { $0.id == selectedModelID } ?? NearModel(id: selectedModelID, name: NearModel.displayName(for: selectedModelID))
    }
    var standardModels: [NearModel] { models.filter { !$0.isRedTeam } }
    var redTeamModels: [NearModel] { models.filter(\.isRedTeam) }
    var allowedModelIDs: Set<String> { Set(NearModel.defaultCatalog.map(\.id)).union(models.map(\.id)).union([selectedModelID]) }
    var proof: NearProof? { proofsByModel[selectedModelID] }
    func proof(for modelID: String) -> NearProof? { proofsByModel[modelID] }
    func isProofStale(for modelID: String? = nil, now: Date = .now) -> Bool {
        guard let p = proofsByModel[modelID ?? selectedModelID] else { return false }
        let limit: TimeInterval = settings.proofFreshness == .everyMessage ? 300 : TimeInterval(settings.proofFreshness.rawValue)
        return now.timeIntervalSince(p.passedAt) >= limit
    }

    var currentCheckGeneration: UInt64 { checkGeneration }
    var route: NearRoute? { resolveRoute(allowed: settings.effectiveSecurityProfile.allowsNear, useTor: settings.nearTor) }

    func clearSensitiveState() {
        checkGeneration &+= 1
        modelsGeneration &+= 1
        checks = 0
        proofsByModel = [:]
        checkStop = nil
        checking = nil
        loadingModels = false
        activeStreamTasks.values.forEach { $0.cancel() }
        activeStreamTasks = [:]
        partial = [:]
        keyVerification = .unchecked
        cryptoSessions = []
        modelsError = nil
        hasLoadedLiveModels = false
        models = NearModel.defaultCatalog
    }
    func recordVerifiedProof(_ proof: NearProof, model: String, route: NearRoute, generation: UInt64) {
        guard checkGeneration == generation, self.route == route, !settings.offlineSessionEnforced else { return }
        let target = allowedModelIDs.contains(model) ? model : selectedModelID
        proofsByModel[target] = proof
        recordCryptoSession(from: proof, route: route)
        checkStop = nil
        noteKeyVerified()
    }
    func stop(_ turn: UUID) {
        partial[turn] = nil
        activeStreamTasks[turn]?.cancel()
    }
    func noteKeyVerified() { if hasKey == true { keyVerification = .verified } }
    func noteKeyRejected(generation: UInt64? = nil) {
        if let generation, checkGeneration != generation { return }
        if hasKey == true { keyVerification = .rejected }
    }

    func refreshModels(force: Bool = false) async {
        guard let route, (!loadingModels || force), (!hasLoadedLiveModels || force) else { return }
        modelsGeneration &+= 1
        let mGen = modelsGeneration
        let gen = checkGeneration
        loadingModels = true
        modelsError = nil
        defer { if modelsGeneration == mGen { loadingModels = false } }
        do throws(NearStop) {
            let live = try await near.models(route: route)
            guard mGen == modelsGeneration, gen == checkGeneration, self.route != nil, !Task.isCancelled else { return }
            CloudModelFreshnessStore.shared.observe(
                provider: "near",
                items: live.map { CloudModelFreshness.Item(id: $0.id, createdAt: $0.createdAt) }
            )
            models = live
            hasLoadedLiveModels = true
            modelsError = nil
        } catch {
            guard mGen == modelsGeneration, gen == checkGeneration, self.route != nil, !Task.isCancelled else { return }
            modeLogger.error("NEAR model catalog refresh stopped: \(error.kind.rawValue, privacy: .public) \(error.text, privacy: .private)")
            rotateTorIfNeeded(after: error, useTor: settings.nearTor)
            modelsError = settings.nearTor && [.fetch, .connect, .send, .status].contains(error.kind)
                ? "Couldn't reach NEAR over Tor; showing verified default models. Try again for a fresh circuit."
                : "Couldn't refresh live NEAR catalog; showing verified default models."
        }
    }

    var sendBlock: String? {
        if settings.offlineSessionEnforced { return "NEAR AI is disabled while Offline Session is enabled." }
        if !settings.effectiveSecurityProfile.allowsNear { return settings.effectiveSecurityProfile.refusalMessage(for: "NEAR AI") }
        if hasKey == nil { return "Checking NEAR key…" }
        if hasKey == false { return "Add your NEAR key to send." }
        if keyVerification == .rejected { return "NEAR rejected your API key. Update it in Settings." }
        return route == nil ? "Start Tor to send through Tor." : nil
    }

    func check(model: String? = nil, fresh: Bool = false) async {
        guard let route else { return }
        let target = model ?? selectedModelID, proofAge: ProofFreshness = fresh ? .everyMessage : settings.proofFreshness
        checkGeneration &+= 1
        let gen = checkGeneration
        if checking == nil { checking = .now }; checks += 1
        defer { if checks > 0 { checks -= 1 }; if checks == 0 { checking = nil } }
        do throws(NearStop) {
            let verified = try await near.check(model: target, route: route, proofAge: proofAge)
            guard gen == checkGeneration, self.route == route, !Task.isCancelled else { return }
            proofsByModel[target] = verified; recordCryptoSession(from: verified, route: route); checkStop = nil
        } catch {
            guard gen == checkGeneration, self.route == route, !Task.isCancelled else { return }
            modeLogger.error("a NEAR check stopped: \(error.kind.rawValue, privacy: .public) \(error.text, privacy: .private)")
            rotateTorIfNeeded(after: error, useTor: settings.nearTor)
            proofsByModel.removeValue(forKey: target); checkStop = error
        }
    }

    func send(
        _ turn: UUID, in conversation: Conversation, route: NearRoute, model: String? = nil, restoreMap: RedactionMap? = nil
    ) async throws -> (text: String, proof: NearProof, tokens: Tokens?, signature: NearResponseSignature?) {
        guard !settings.offlineSessionEnforced else {
            throw NearStop(kind: .request, sent: false, text: "NEAR AI is disabled while Offline Session is enabled.")
        }
        guard settings.effectiveSecurityProfile.allowsNear else { throw NearStop(kind: .request, sent: false, text: settings.effectiveSecurityProfile.refusalMessage(for: "NEAR AI")) }
        let target = model ?? conversation.nearModel ?? selectedModelID, gen = checkGeneration
        let requireSig = settings.nearRequireSignature
        let proofAge = settings.proofFreshness

        presses &+= 1; let press = presses
        partial[turn] = Partial(press: press, text: "")
        struct StreamAcc { var unscrubber: StreamingUnscrubber?; var shown = "" }
        let acc = Mutex(StreamAcc(unscrubber: restoreMap.flatMap { $0.isEmpty ? nil : StreamingUnscrubber(map: $0) }))
        let nearClient = near
        let streamTask = Task<(text: String, proof: NearProof, tokens: Tokens?, signature: NearResponseSignature?), any Error> { [weak self] in
            try await nearClient.askStream(
                model: target, route: route, proofAge: proofAge, key: { try NearKeychain.key() },
                turn: turn, in: conversation, requireSignature: requireSig,
                onDelta: { [weak self] piece in
                    guard !requireSig else { return }
                    let snapshot = acc.withLock { st -> String in
                        let out = st.unscrubber?.push(piece) ?? piece
                        st.shown += out
                        return st.shown
                    }
                    Task { @MainActor [weak self] in
                        guard let self, self.route != nil, let cur = self.partial[turn], cur.press == press, snapshot.count >= cur.text.count else { return }
                        self.partial[turn] = Partial(press: press, text: snapshot)
                    }
                }
            )
        }
        activeStreamTasks[turn] = streamTask
        defer {
            if activeStreamTasks[turn] == streamTask { activeStreamTasks[turn] = nil }
            if partial[turn]?.press == press { partial[turn] = nil }
        }
        do {
            let answer = try await withTaskCancellationHandler {
                try await streamTask.value
            } onCancel: {
                streamTask.cancel()
            }
            if self.route == route && checkGeneration == gen {
                proofsByModel[target] = answer.proof; recordCryptoSession(from: answer.proof, route: route); checkStop = nil; keyVerification = .verified
            }
            return (answer.text, answer.proof, answer.tokens, answer.signature)
        } catch is CancellationError {
            throw CancellationError()
        } catch let error as NearStop {
            if Task.isCancelled || streamTask.isCancelled { throw CancellationError() }
            recordSendFailure(error, for: target, route: route, gen: gen)
            throw error
        }
    }

    private func recordSendFailure(_ error: NearStop, for target: String, route: NearRoute, gen: UInt64) {
        if self.route == route && checkGeneration == gen {
            rotateTorIfNeeded(after: error, useTor: settings.nearTor)
            switch error.kind {
            case .fetch, .refused, .pin, .helper, .ended: proofsByModel.removeValue(forKey: target); checkStop = error
            case .reply, .connect: proofsByModel.removeValue(forKey: target)
            case .status where [401, 403].contains(error.code): keyVerification = .rejected
            case .key, .receipt, .line, .request, .send, .status: break
            }
        }
    }

    func didSaveKey() {
        checkGeneration &+= 1
        rotateTorIdentities()
        keyVerification = .unchecked
        checkStop = nil
    }
    func didRemoveKey() {
        checkGeneration &+= 1
        rotateTorIdentities()
        keyVerification = .unchecked
        proofsByModel = [:]
        checkStop = nil
    }

    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    func applyBreakUIFixture(hasKey: Bool?, keyVerification: KeyVerification, models: [NearModel], modelsError: String?, proof: NearProof?, checkStop: NearStop?) {
        keyGeneration &+= 1
        checkGeneration &+= 1
        self.hasKey = hasKey; self.keyVerification = keyVerification; self.models = models; self.hasLoadedLiveModels = true; self.modelsError = modelsError
        self.proofsByModel = proof.map { [selectedModelID: $0] } ?? [:]; self.checkStop = checkStop
    }
    #endif
}

extension ProofFreshness {
    var title: String { switch self { case .everyMessage: "Every message"; case .tenMinutes: "10 minutes"; case .oneHour: "1 hour" } }
}
