import CloakChat
import CloakSupervisor
import Foundation
import Observation
import os

/// Phala in Cloud AI: the key, the live model list and the gateway's hardware check, all through the pinned helper NEAR AI uses.
@MainActor
@Observable
final class PhalaMode: NearKeyedMode {
    static let keyLabel = "Phala"
    static func checkHasKey() async throws(Keychain.Failure) -> Bool { try await ProviderKeychain.phala.has() }
    static func storeKey(_ key: String) async throws(Keychain.Failure) { try await ProviderKeychain.phala.store(key) }
    static func removeKey() async throws(Keychain.Failure) { try await ProviderKeychain.phala.remove() }
    let near: Near; let supervisor: Supervisor; let settings: AppSettings
    var hasKey: Bool?
    private(set) var models: [PhalaModel] = []
    private(set) var loadingModels = false
    private(set) var modelsError: String?
    private(set) var proof: PhalaProof?
    private(set) var checking = false
    private(set) var checkStop: NearStop?
    @ObservationIgnored var keyGeneration: UInt64 = 0
    @ObservationIgnored private var checkGeneration = 0
    var serviceIdentity = Chat.newIdentity()
    var intelIdentity = Chat.newIdentity()
    @ObservationIgnored let modeLogger = Logger(subsystem: "sh.regents.cloak.app", category: "phala")

    init(near: Near, supervisor: Supervisor, settings: AppSettings) {
        self.near = near; self.supervisor = supervisor; self.settings = settings
        Task { try? await find() }
    }

    var selectedModelID: String { settings.compatModel(for: .phala) }
    var selectedModel: PhalaModel { models.first { $0.id == selectedModelID } ?? PhalaModel(id: selectedModelID, name: selectedModelID) }
    var standardModels: [PhalaModel] { models.filter { !$0.isUncensored } }
    var uncensoredModels: [PhalaModel] { models.filter(\.isUncensored) }

    /// Follows the shared "Tor for cloud providers" choice; nil while Tor is meant but not running.
    var route: NearRoute? { resolveRoute(allowed: settings.effectiveSecurityProfile.allowsTokenInference, useTor: settings.tokenTor) }

    var sendBlock: String? {
        if settings.offlineSessionEnforced { return "Phala is disabled while Offline Session is enabled." }
        if !settings.effectiveSecurityProfile.allowsTokenInference { return settings.effectiveSecurityProfile.refusalMessage(for: "Phala") }
        if hasKey == nil { return "Checking Phala key…" }
        if hasKey == false { return "Add your Phala key to send." }
        return route == nil ? "Start Tor to send through Tor." : nil
    }

    func clearSensitiveState() {
        checkGeneration += 1
        proof = nil
        checkStop = nil
        models = []
        modelsError = nil
    }

    func didSaveKey() {
        checkGeneration += 1
        rotateTorIdentities()
        checkStop = nil
    }

    func didRemoveKey() {
        clearSensitiveState()
        rotateTorIdentities()
    }

    func refreshModels(force: Bool = false) async {
        guard let route, !loadingModels, models.isEmpty || force else { return }
        let gen = checkGeneration
        loadingModels = true; modelsError = nil; defer { loadingModels = false }
        do throws(NearStop) {
            let live = try await near.phalaModels(route: route)
            guard gen == checkGeneration, self.route != nil, !Task.isCancelled else { return }
            CloudModelFreshnessStore.shared.observe(
                provider: "phala",
                items: live.map { CloudModelFreshness.Item(id: $0.id, createdAt: $0.createdAt) }
            )
            models = live
        } catch {
            guard gen == checkGeneration, self.route != nil, !Task.isCancelled else { return }
            modeLogger.error("Phala model list stopped: \(error.kind.rawValue, privacy: .public) \(error.text, privacy: .private)")
            rotateTorIfNeeded(after: error, useTor: settings.tokenTor); modelsError = "Couldn't load Phala's models."
        }
    }

    /// A fresh hardware check of Phala's gateway, ignoring any kept proof.
    func check() async {
        guard let route, !checking else { return }
        checkGeneration += 1; let gen = checkGeneration
        checking = true; defer { checking = false }
        do throws(NearStop) {
            let passed = try await near.phalaCheck(route: route, proofAge: .everyMessage)
            guard gen == checkGeneration, self.route == route, !Task.isCancelled else { return }
            proof = passed; checkStop = nil
        } catch {
            guard gen == checkGeneration, self.route == route, !Task.isCancelled else { return }
            modeLogger.error("a Phala check stopped: \(error.kind.rawValue, privacy: .public) \(error.text, privacy: .private)")
            rotateTorIfNeeded(after: error, useTor: settings.tokenTor); proof = nil; checkStop = error
        }
    }

    func send(_ body: Data, route: NearRoute) async throws(NearStop) -> (reply: Data, evidence: PhalaEvidence) {
        guard !settings.offlineSessionEnforced else {
            throw NearStop(kind: .request, sent: false, text: "Phala is disabled while Offline Session is enabled.")
        }
        guard settings.effectiveSecurityProfile.allowsTokenInference else { throw NearStop(kind: .request, sent: false, text: settings.effectiveSecurityProfile.refusalMessage(for: "Phala")) }
        let gen = checkGeneration
        do throws(NearStop) {
            let answer = try await near.phalaAsk(route: route, proofAge: settings.proofFreshness, key: { try ProviderKeychain.phala.key() }, body: body)
            if self.route == route && checkGeneration == gen {
                proof = answer.proof
                checkStop = nil
            }
            return (answer.reply, PhalaEvidence(proof: answer.proof, receipt: answer.receipt))
        } catch {
            if self.route == route && checkGeneration == gen {
                rotateTorIfNeeded(after: error, useTor: settings.tokenTor)
                if [.fetch, .refused, .pin, .helper, .ended].contains(error.kind) { proof = nil; checkStop = error }
            }
            throw error
        }
    }

    /// What a stopped Phala send tells the person, including whether the message went out.
    static func words(for stop: NearStop, viaTor: Bool) -> String {
        let why = switch stop.kind {
        case .receipt: "Phala's receipt for this reply didn't check out, so Cloak withheld the reply."
        case .key: "The keychain didn't give Cloak your Phala key."
        case .status where [401, 403].contains(stop.code): "Phala didn't accept your key. Replace it in Cloud AI."
        case .status where stop.code == 429: "Phala rate-limited this request. Wait a moment and try again."
        case .status where [502, 503, 504].contains(stop.code): "Phala is temporarily unavailable. Try again shortly."
        case .status: "Phala answered with error \(stop.code ?? 0)."
        case .refused, .pin: "Phala's hardware check didn't pass."
        case .fetch, .connect: viaTor ? "Cloak couldn't reach Phala over Tor. Try again for a fresh circuit." : "Cloak couldn't reach Phala."
        case .send: "The connection dropped before Phala's reply came."
        case .reply: "Phala's reply didn't read, so it isn't shown."
        case .line, .request: "Cloak couldn't build this request."
        case .helper, .ended: "The part of Cloak that talks to Phala stopped."
        }
        if stop.kind == .status, [401, 403].contains(stop.code) { return why }
        return why + (stop.sent ? " Your message was sent and may have been charged." : " Nothing was sent.")
    }

    #if DEBUG || CLOAK_SHIELDED_WALLET_DEV
    func applyBreakUIFixture(hasKey: Bool?, models: [PhalaModel], modelsError: String?, proof: PhalaProof?, checkStop: NearStop?) {
        keyGeneration &+= 1; checkGeneration += 1
        self.hasKey = hasKey; self.models = models; self.modelsError = modelsError; self.proof = proof; self.checkStop = checkStop
    }
    #endif
}
