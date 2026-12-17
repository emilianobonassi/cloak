import CloakChat
import CloakControl
import CloakFFI
import Foundation
import Observation

struct BlackthornVerifyCheckDTO: Decodable, Equatable, Identifiable, Sendable {
    let name: String
    let ok: Bool
    let detail: String
    var id: String { "\(name)-\(detail)" }
}

struct BlackthornPolicySummaryDTO: Decodable, Equatable, Sendable {
    let policySha256: String
    let gpuRootSha384: String
    let secretLabel: String?
    let requiresMeasurements: Bool
    let pinnedProgramWrites: Int
    let pinnedLaunchWrites: Int
    let modelWeightsSha256: String?
    let memoryRegionCount: Int
}

struct BlackthornAttestationBundleDTO: Decodable, Equatable, Sendable {
    let verified: Bool
    let verifiedAt: String
    let host: String
    let viaTor: Bool
    let cpuTeeInTrustChain: Bool
    let trustModelSummary: String
    let policy: BlackthornPolicySummaryDTO
    let transparencyLogged: Bool
    let transparencyReleaseDate: String?
    let transparencySourceRevision: String?
    let transparencyModelName: String?
    let rekorLogIndex: Int64?
    let rekorIntegratedTime: Int64?
    let mpcPartyCount: Int
    let mpcRosterMatchesPinned: Bool
    let checks: [BlackthornVerifyCheckDTO]
    let cliChecks: [BlackthornVerifyCheckDTO]
    let summary: String
}

struct BlackthornModelSpecDTO: Decodable, Equatable, Identifiable, Sendable {
    let id: String
    let displayName: String
    let weightsSha256: String
    let contextTokens: UInt64
    let maxOutputTokens: UInt64
    let defaultTemperature: String
    let hardware: String
    let huggingfaceUrl: String?
    let textOnly: Bool
    let supportsTools: Bool
    let supportsStreaming: Bool
    let supportsPrefixCache: Bool
}

struct BlackthornReceiptDTO: Decodable, Equatable, Identifiable, Sendable {
    let id: String
    let timestamp: String
    let model: String
    let promptTokens: UInt64
    let cachedPromptTokens: UInt64
    let completionTokens: UInt64
    let estimatedMicroUsd: UInt64
    let policySha256: String?
    let weightsSha256: String?
    let gpuHardware: String
    let mpcPartyCount: Int
    let verified: Bool
}

struct BlackthornConfigDTO: Decodable, Equatable, Sendable {
    let bridgePort: Int
    let attestationHost: String
    let selectedModelId: String
    let viaTorAttestation: Bool
    let requireVerifiedAttestation: Bool
    let dailySpendCapMicroUsd: UInt64
    let perRequestCapMicroUsd: UInt64
}

struct BlackthornPersistedStateDTO: Decodable, Equatable, Sendable {
    let revision: UInt64
    let config: BlackthornConfigDTO
    let lastAttestation: BlackthornAttestationBundleDTO?
    let lastBridgeModels: [String]
    let lastBridgeCheckedAt: String?
    let receipts: [BlackthornReceiptDTO]
}

struct BlackthornSpendSummaryDTO: Decodable, Equatable, Sendable {
    let utcDay: String
    let settledTodayMicroUsd: UInt64
    let dailyCapMicroUsd: UInt64
    let remainingTodayMicroUsd: UInt64?
    let totalRequests: UInt64
    let totalCachedTokens: UInt64
}

struct BlackthornCliInfoDTO: Decodable, Equatable, Sendable {
    let installed: Bool
    let path: String?
    let version: String?
    let supportsFullAttestation: Bool
    let platformNote: String
}

struct BlackthornBridgeProbeDTO: Decodable, Equatable, Sendable {
    let reachable: Bool
    let baseUrl: String
    let models: [String]
    let checkedAt: String
    let detail: String
}

struct BlackthornStatusSnapshotDTO: Decodable, Equatable, Sendable {
    let state: BlackthornPersistedStateDTO
    let spend: BlackthornSpendSummaryDTO
    let cli: BlackthornCliInfoDTO
    let knownModels: [BlackthornModelSpecDTO]
}

@MainActor
@Observable
final class BlackthornStore {
    static let shared = BlackthornStore()

    private(set) var snapshot: BlackthornStatusSnapshotDTO?
    private(set) var bridgeProbe: BlackthornBridgeProbeDTO?
    private(set) var hasKey: Bool?
    private(set) var busyOp: String?
    private(set) var statusBanner: String?
    private(set) var errorMessage: String?

    private var statusGen: UInt64 = 0
    private var verifyGen: UInt64 = 0
    private var probeGen: UInt64 = 0
    private var saveGen: UInt64 = 0

    private var dataDir: String { Launch.layout.support.path }

    func invalidatePending(clearTransient: Bool) {
        statusGen &+= 1
        verifyGen &+= 1
        probeGen &+= 1
        saveGen &+= 1
        busyOp = nil
        if clearTransient {
            bridgeProbe = nil
            errorMessage = nil
            statusBanner = nil
        }
    }

    func setValidationError(_ message: String) {
        errorMessage = message
        statusBanner = nil
    }

    func refreshStatus(settings: AppSettings, torRunning: Bool) async {
        statusGen &+= 1
        let gen = statusGen
        let keyPresent = (try? await ProviderKeychain.blackthorn.has()) ?? false
        guard gen == statusGen else { return }
        hasKey = keyPresent
        struct Params: Encodable, Sendable {
            let dataDir: String
            let securityProfile: String
            let offlineSessionEnforced: Bool
            let hasApiKey: Bool
            let torRunning: Bool
        }
        let params = Params(
            dataDir: dataDir,
            securityProfile: settings.effectiveSecurityProfile.rawValue,
            offlineSessionEnforced: settings.offlineSessionEnforced,
            hasApiKey: keyPresent,
            torRunning: torRunning
        )
        do {
            let next: BlackthornStatusSnapshotDTO = try await CloakFFI.invokeDetached(
                "blackthorn.status",
                params: params
            )
            guard gen == statusGen else { return }
            snapshot = next
            errorMessage = nil
        } catch {
            guard gen == statusGen else { return }
            errorMessage = error.localizedDescription
        }
    }

    func verifyLiveAttestation(settings: AppSettings, torSocket: String?) async {
        verifyGen &+= 1
        let gen = verifyGen
        busyOp = "verify"
        errorMessage = nil
        statusBanner = nil
        struct Params: Encodable, Sendable {
            let dataDir: String
            let securityProfile: String
            let offlineSessionEnforced: Bool
            let viaTor: Bool
            let torSocksProxy: String?
            let includeCliVerify: Bool
        }
        let proxy = torSocket
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .flatMap { $0.isEmpty ? nil : $0 }
        let torUp = proxy != nil
        let params = Params(
            dataDir: dataDir,
            securityProfile: settings.effectiveSecurityProfile.rawValue,
            offlineSessionEnforced: settings.offlineSessionEnforced,
            viaTor: settings.blackthornTor,
            torSocksProxy: proxy,
            includeCliVerify: true
        )
        do {
            let bundle: BlackthornAttestationBundleDTO = try await CloakFFI.invokeDetached(
                "blackthorn.verify_live",
                params: params
            )
            guard gen == verifyGen else { return }
            statusBanner = bundle.summary
            await refreshStatus(settings: settings, torRunning: torUp)
        } catch {
            guard gen == verifyGen else { return }
            errorMessage = error.localizedDescription
        }
        if gen == verifyGen {
            busyOp = nil
        }
    }

    func probeLocalBridge(settings: AppSettings, torRunning: Bool) async {
        probeGen &+= 1
        let gen = probeGen
        busyOp = "probe"
        errorMessage = nil
        struct Params: Encodable, Sendable {
            let dataDir: String
            let securityProfile: String
            let offlineSessionEnforced: Bool
            let bridgePort: Int
        }
        let params = Params(
            dataDir: dataDir,
            securityProfile: settings.effectiveSecurityProfile.rawValue,
            offlineSessionEnforced: settings.offlineSessionEnforced,
            bridgePort: settings.blackthornPort
        )
        do {
            let probe: BlackthornBridgeProbeDTO = try await CloakFFI.invokeDetached(
                "blackthorn.probe_bridge",
                params: params
            )
            guard gen == probeGen else { return }
            bridgeProbe = probe
            statusBanner = probe.detail
            await refreshStatus(settings: settings, torRunning: torRunning)
        } catch {
            guard gen == probeGen else { return }
            errorMessage = error.localizedDescription
        }
        if gen == probeGen {
            busyOp = nil
        }
    }

    func saveConfig(
        settings: AppSettings,
        torRunning: Bool,
        bridgePort: Int? = nil,
        selectedModelID: String? = nil,
        viaTorAttestation: Bool? = nil,
        requireVerifiedAttestation: Bool? = nil,
        dailySpendCapMicroUSD: UInt64? = nil
    ) async {
        saveGen &+= 1
        let gen = saveGen
        busyOp = "save"
        errorMessage = nil
        struct Params: Encodable, Sendable {
            let dataDir: String
            let bridgePort: Int?
            let selectedModelId: String?
            let viaTorAttestation: Bool?
            let requireVerifiedAttestation: Bool?
            let dailySpendCapMicroUsd: UInt64?
        }
        let params = Params(
            dataDir: dataDir,
            bridgePort: bridgePort,
            selectedModelId: selectedModelID,
            viaTorAttestation: viaTorAttestation,
            requireVerifiedAttestation: requireVerifiedAttestation,
            dailySpendCapMicroUsd: dailySpendCapMicroUSD
        )
        do {
            let _: BlackthornPersistedStateDTO = try await CloakFFI.invokeDetached(
                "blackthorn.save_config",
                params: params
            )
            guard gen == saveGen else { return }
            if let bridgePort {
                settings.blackthornPort = bridgePort
            }
            if let selectedModelID {
                settings.setCompatModel(selectedModelID, for: .blackthorn)
            }
            if let viaTorAttestation {
                settings.blackthornTor = viaTorAttestation
            }
            if let requireVerifiedAttestation {
                settings.blackthornRequireAttestation = requireVerifiedAttestation
            }
            statusBanner = "Saved Arcium Blackthorn settings."
            await refreshStatus(settings: settings, torRunning: torRunning)
        } catch {
            guard gen == saveGen else { return }
            errorMessage = error.localizedDescription
        }
        if gen == saveGen {
            busyOp = nil
        }
    }

    func clearReceipts(settings: AppSettings, torRunning: Bool) async {
        saveGen &+= 1
        let gen = saveGen
        busyOp = "clear"
        errorMessage = nil
        do {
            let _: BlackthornPersistedStateDTO = try await CloakFFI.invokeDetached(
                "blackthorn.clear_receipts",
                params: CloakFFIDataDirParams(dataDir: dataDir)
            )
            guard gen == saveGen else { return }
            statusBanner = "Cleared Blackthorn receipt history (daily spend total preserved)."
            await refreshStatus(settings: settings, torRunning: torRunning)
        } catch {
            guard gen == saveGen else { return }
            errorMessage = error.localizedDescription
        }
        if gen == saveGen {
            busyOp = nil
        }
    }
}
