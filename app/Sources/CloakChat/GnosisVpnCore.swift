import CloakControl
import CloakFFI
import Foundation

public struct GnosisVpnPostureDecisionDTO: Codable, Equatable, Sendable {
    public let connectAllowed: Bool
    public let disconnectAllowed: Bool
    public let code: String
    public let reason: String?
    public let securityProfile: String
    public let offlineSessionEnforced: Bool
    public let cloakTorRunning: Bool
    public let requiresTeardown: Bool
}

public struct GnosisVpnBinaryStatusDTO: Codable, Equatable, Identifiable, Sendable {
    public let role: String
    public let binaryName: String
    public let privilegeSummary: String
    public let state: String
    public let resolvedPath: String?
    public let observedSha256: String?
    public let pinnedSha256: String?
    public let detail: String?

    public var id: String { role }
}

public struct GnosisVpnInstallStepDTO: Codable, Equatable, Identifiable, Sendable {
    public let label: String
    public let command: String

    public var id: String { label }
}

public struct GnosisVpnInstallGuideDTO: Codable, Equatable, Sendable {
    public let platform: String
    public let nativeDaemonSupported: Bool
    public let latestReleaseVersion: String
    public let genesisUrl: String
    public let releasesUrl: String
    public let repoUrl: String
    public let gpgKeyId: String
    public let gpgFingerprint: String
    public let summary: String
    public let steps: [GnosisVpnInstallStepDTO]
}

public struct GnosisVpnBinaryReportDTO: Codable, Equatable, Sendable {
    public let ctlVerified: Bool
    public let allDiscoveredVerified: Bool
    public let socketPath: String
    public let socketExists: Bool
    public let binaries: [GnosisVpnBinaryStatusDTO]
    public let installGuide: GnosisVpnInstallGuideDTO
}

public struct GnosisVpnDaemonInfoDTO: Codable, Equatable, Sendable {
    public let serviceVersion: String?
    public let packageVersion: String?
    public let logFile: String?
    public let workerLogDir: String?
}

public struct GnosisVpnConnectionSummaryDTO: Codable, Equatable, Sendable {
    public let phase: String
    public let destinationId: String?
    public let sinceUnixMs: UInt64?
    public let stepLabel: String?
    public let tunnelPingRttMs: UInt64?
    public let stalled: Bool
    public let pixPhase: String?
    public let issue: String?
}

public struct GnosisVpnDestinationDTO: Codable, Equatable, Identifiable, Sendable {
    public let id: String
    public let displayName: String
    public let description: String?
    public let country: String?
    public let address: String
    public let hops: UInt8
    public let source: String
    public let healthState: String
    public let readyToConnect: Bool
    public let percentOfBest: UInt8?
    public let quickProbeRttMs: UInt64?
    public let slotsAvailable: UInt32?
    public let slotsTotal: UInt32?
    public let serverVersion: String?
    public let lastError: String?
    public let isRecent: Bool
    public let isActive: Bool
}

public struct GnosisVpnFundingSummaryDTO: Codable, Equatable, Sendable {
    public let readiness: String
    public let chainId: UInt64
    public let chainName: String
    public let nodeAddress: String?
    public let safeAddress: String?
    public let nodeXdaiWei: String?
    public let nodeXdaiDisplay: String?
    public let safeWxhoprWei: String?
    public let safeWxhoprDisplay: String?
    public let pixPoolWxhoprDisplay: String?
    public let channelsOutCount: Int
    public let needsSafeFunding: Bool
    public let needsNodeGas: Bool
    public let summary: String
}

public struct GnosisVpnDaemonSnapshotDTO: Codable, Equatable, Sendable {
    public let reachability: String
    public let serviceErrorCode: String?
    public let message: String?
    public let daemonInfo: GnosisVpnDaemonInfoDTO?
    public let runMode: String?
    public let hoprStatus: String?
    public let mode: String
    public let connection: GnosisVpnConnectionSummaryDTO
    public let destinations: [GnosisVpnDestinationDTO]
    public let otherVpns: [String]
    public let funding: GnosisVpnFundingSummaryDTO
}

public struct GnosisVpnProposalDTO: Codable, Equatable, Identifiable, Sendable {
    public let proposalId: String
    public let action: String
    public let destinationId: String?
    public let proposedBy: String
    public let rationale: String
    public let status: String
    public let policyEpoch: UInt64
    public let postureHash: String
    public let stepADigest: String
    public let stepBDigest: String
    public let createdAt: String
    public let expiresAt: String

    public var id: String { proposalId }
}

public struct GnosisVpnAuditEventDTO: Codable, Equatable, Identifiable, Sendable {
    public let eventId: String
    public let revision: UInt64
    public let action: String
    public let destinationId: String?
    public let outcome: String
    public let detail: String
    public let recordedAt: String

    public var id: String { eventId }
}

public struct TorVsMixnetRowDTO: Codable, Equatable, Identifiable, Sendable {
    public let dimension: String
    public let cloakTor: String
    public let gnosisVpnHopr: String

    public var id: String { dimension }
}

public struct GnosisVpnWorkspaceSnapshotDTO: Codable, Equatable, Sendable {
    public let revision: UInt64
    public let policyEpoch: UInt64
    public let posture: GnosisVpnPostureDecisionDTO
    public let verification: GnosisVpnBinaryReportDTO
    public let daemon: GnosisVpnDaemonSnapshotDTO
    public let proposals: [GnosisVpnProposalDTO]
    public let recentEvents: [GnosisVpnAuditEventDTO]
    public let torVsMixnet: [TorVsMixnetRowDTO]
    public let boundaryNotice: String
}

public struct GnosisVpnApprovalBindingDTO: Codable, Equatable, Sendable {
    public let schemaVersion: UInt32
    public let approvalId: String
    public let operationKind: String
    public let stage: String
    public let destination: String
    public let artifactOrArgsSha256: String
    public let maxCostMicroUsd: UInt64
    public let currency: String
    public let expiresAtRfc3339: String
    public let policyEpoch: UInt64
    public let postureHash: String
    public let challengeNonce: String
    public let approvingPrincipalId: String
    public let approvingDeviceId: String
}

public struct GnosisVpnApprovalReviewDTO: Codable, Equatable, Identifiable, Sendable {
    public let binding: GnosisVpnApprovalBindingDTO
    public let bindingSha256: String
    public let summary: String
    public let privilegeNotice: String
    public let keepAlive: String

    public var id: String { binding.approvalId }
}

public struct GnosisVpnActionOutcomeDTO: Codable, Equatable, Sendable {
    public let revision: UInt64
    public let message: String
    public let snapshot: GnosisVpnWorkspaceSnapshotDTO
}

public struct GnosisVpnTeardownOutcomeDTO: Codable, Equatable, Sendable {
    public let disconnected: Bool
    public let note: String
    public let revision: UInt64
}

public struct GnosisVpnPinnedBinaryDTO: Codable, Equatable, Sendable {
    public let role: String
    public let path: String
    public let sha256: String
    public let pinnedAt: String
    public let releaseTag: String?
}

public struct GnosisVpnGenerationGuard: Equatable, Sendable {
    public private(set) var generation: UInt64 = 0
    public private(set) var lastCommittedRevision: UInt64 = 0

    public init() {}

    @discardableResult
    public mutating func invalidate() -> UInt64 {
        generation &+= 1
        return generation
    }

    public func isCurrent(_ token: UInt64) -> Bool {
        token == generation
    }

    public mutating func accept(token: UInt64, revision: UInt64) -> Bool {
        guard token == generation, revision >= lastCommittedRevision else {
            return false
        }
        lastCommittedRevision = revision
        return true
    }
}

public enum GnosisVpnDestinationFilter {
    public static func apply(
        destinations: [GnosisVpnDestinationDTO],
        query: String,
        readyOnly: Bool
    ) -> [GnosisVpnDestinationDTO] {
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return destinations.filter { dest in
            if readyOnly && !dest.readyToConnect {
                return false
            }
            guard !needle.isEmpty else { return true }
            if dest.id.lowercased().contains(needle) { return true }
            if dest.displayName.lowercased().contains(needle) { return true }
            if dest.address.lowercased().contains(needle) { return true }
            if let country = dest.country, country.lowercased().contains(needle) { return true }
            if dest.healthState.lowercased().contains(needle) { return true }
            return false
        }
    }
}

public enum GnosisVpnDisplayHelpers {
    public static func shortMiddle(_ raw: String, head: Int = 8, tail: Int = 6) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.count > head + tail + 2 else { return trimmed }
        return "\(trimmed.prefix(head))…\(trimmed.suffix(tail))"
    }

    public static func binaryStateLabel(_ state: String) -> String {
        switch state {
        case "verified": "Verified"
        case "notInstalled": "Not installed"
        case "unpinned": "Pin required"
        case "hashMismatch": "Checksum mismatch"
        case "unsafePath": "Unsafe path"
        default: "Unreadable"
        }
    }

    public static func statusHeadline(for snapshot: GnosisVpnWorkspaceSnapshotDTO) -> String {
        switch snapshot.daemon.reachability {
        case "notInstalled":
            return "Gnosis VPN not installed"
        case "unverifiedBinary":
            return "Verify gnosis_vpn-ctl checksum"
        case "inUseByOtherUser":
            return "In use by another local user"
        case "rootCannotOwnWorker":
            return "Run as standard user account"
        case "protocolMismatch":
            return "Client and daemon version mismatch"
        case "daemonStopped":
            return "Gnosis VPN service stopped"
        case "workerOffline":
            return "Worker idle — ready to start"
        case "workerRestarting":
            return "Worker restarting…"
        case "ready":
            switch snapshot.daemon.connection.phase {
            case "connected":
                let dest = snapshot.daemon.connection.destinationId ?? "HOPR exit"
                return snapshot.daemon.connection.stalled
                    ? "Tunnel stalled (\(dest))"
                    : "Connected to \(dest)"
            case "connecting":
                return snapshot.daemon.connection.stepLabel ?? "Connecting through HOPR mixnet…"
            case "reconnecting":
                return "Reconnecting through HOPR mixnet…"
            case "disconnecting":
                return "Disconnecting tunnel…"
            default:
                return "Worker ready — disconnected"
            }
        default:
            return "Daemon status unavailable"
        }
    }
}

public enum GnosisVpnEngine {
    private struct StatusParams: Encodable, Sendable {
        let dataDir: String
        let securityProfile: String
        let offlineSessionEnforced: Bool
        let cloakTorRunning: Bool
        let socketPath: String?
    }

    private struct PinParams: Encodable, Sendable {
        let dataDir: String
        let role: String
        let binaryPath: String
        let expectedSha256: String
        let releaseTag: String?
    }

    private struct UnpinParams: Encodable, Sendable {
        let dataDir: String
        let role: String
    }

    private struct PrepareParams: Encodable, Sendable {
        let dataDir: String
        let securityProfile: String
        let offlineSessionEnforced: Bool
        let cloakTorRunning: Bool
        let action: String
        let destinationId: String?
        let keepAlive: String?
        let approvingPrincipalId: String
        let approvingDeviceId: String
        let ttlSeconds: Int64
    }

    private struct ExecuteParams: Encodable, Sendable {
        let dataDir: String
        let securityProfile: String
        let offlineSessionEnforced: Bool
        let cloakTorRunning: Bool
        let socketPath: String?
        let action: String
        let destinationId: String?
        let keepAlive: String?
        let expectedRevision: UInt64?
        let approvalBinding: GnosisVpnApprovalBindingDTO?
        let sourceProposalId: String?
    }

    private struct TeardownParams: Encodable, Sendable {
        let dataDir: String
        let reason: String
        let socketPath: String?
    }

    private struct ResolveProposalParams: Encodable, Sendable {
        let dataDir: String
        let proposalId: String
        let status: String
    }

    private struct UnpinResponse: Decodable, Sendable {
        let removed: Bool
    }

    public static func status(
        dataDir: String,
        profile: SecurityProfile,
        offlineSessionEnforced: Bool,
        cloakTorRunning: Bool,
        socketPath: String? = nil
    ) async throws -> GnosisVpnWorkspaceSnapshotDTO {
        try await CloakFFI.invokeDetached(
            "gnosis_vpn.status",
            params: StatusParams(
                dataDir: dataDir,
                securityProfile: profile.rawValue,
                offlineSessionEnforced: offlineSessionEnforced,
                cloakTorRunning: cloakTorRunning,
                socketPath: socketPath
            )
        )
    }

    public static func pinBinary(
        dataDir: String,
        role: String,
        binaryPath: String,
        expectedSha256: String,
        releaseTag: String? = nil
    ) async throws -> GnosisVpnPinnedBinaryDTO {
        try await CloakFFI.invokeDetached(
            "gnosis_vpn.pin_binary",
            params: PinParams(
                dataDir: dataDir,
                role: role,
                binaryPath: binaryPath,
                expectedSha256: expectedSha256,
                releaseTag: releaseTag
            )
        )
    }

    public static func unpinBinary(dataDir: String, role: String) async throws -> Bool {
        let res: UnpinResponse = try await CloakFFI.invokeDetached(
            "gnosis_vpn.unpin_binary",
            params: UnpinParams(dataDir: dataDir, role: role)
        )
        return res.removed
    }

    public static func prepareApproval(
        dataDir: String,
        profile: SecurityProfile,
        offlineSessionEnforced: Bool,
        cloakTorRunning: Bool,
        action: String,
        destinationId: String?,
        keepAlive: String?,
        approvingPrincipalId: UUID,
        approvingDeviceId: String,
        ttlSeconds: Int64 = 300
    ) async throws -> GnosisVpnApprovalReviewDTO {
        try await CloakFFI.invokeDetached(
            "gnosis_vpn.prepare_approval",
            params: PrepareParams(
                dataDir: dataDir,
                securityProfile: profile.rawValue,
                offlineSessionEnforced: offlineSessionEnforced,
                cloakTorRunning: cloakTorRunning,
                action: action,
                destinationId: destinationId,
                keepAlive: keepAlive,
                approvingPrincipalId: approvingPrincipalId.uuidString,
                approvingDeviceId: approvingDeviceId,
                ttlSeconds: ttlSeconds
            )
        )
    }

    public static func executeAction(
        dataDir: String,
        profile: SecurityProfile,
        offlineSessionEnforced: Bool,
        cloakTorRunning: Bool,
        action: String,
        destinationId: String?,
        keepAlive: String?,
        expectedRevision: UInt64?,
        approvalBinding: GnosisVpnApprovalBindingDTO?,
        sourceProposalId: String? = nil,
        socketPath: String? = nil
    ) async throws -> GnosisVpnActionOutcomeDTO {
        try await CloakFFI.invokeDetached(
            "gnosis_vpn.execute_action",
            params: ExecuteParams(
                dataDir: dataDir,
                securityProfile: profile.rawValue,
                offlineSessionEnforced: offlineSessionEnforced,
                cloakTorRunning: cloakTorRunning,
                socketPath: socketPath,
                action: action,
                destinationId: destinationId,
                keepAlive: keepAlive,
                expectedRevision: expectedRevision,
                approvalBinding: approvalBinding,
                sourceProposalId: sourceProposalId
            )
        )
    }

    public static func teardownForPosture(
        dataDir: String,
        reason: String,
        socketPath: String? = nil
    ) async throws -> GnosisVpnTeardownOutcomeDTO {
        try await CloakFFI.invokeDetached(
            "gnosis_vpn.teardown_for_posture",
            params: TeardownParams(dataDir: dataDir, reason: reason, socketPath: socketPath)
        )
    }

    public static func resolveProposal(
        dataDir: String,
        proposalId: String,
        status: String
    ) async throws -> GnosisVpnProposalDTO {
        try await CloakFFI.invokeDetached(
            "gnosis_vpn.resolve_proposal",
            params: ResolveProposalParams(dataDir: dataDir, proposalId: proposalId, status: status)
        )
    }
}
