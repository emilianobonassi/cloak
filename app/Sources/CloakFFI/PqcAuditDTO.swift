// Swift 6 FFI DTOs & presentation helpers for Regents Cloak's offline-first PQC Audit.
// Inspired by disler/post-quantum-cryptography-migrator (MIT License, Copyright (c) 2026 IndyDevDan).

import Foundation

public enum PqcStatusDTO: String, Codable, Equatable, Hashable, Sendable, CaseIterable {
    case upgradeRecommended
    case manualCheck
    case quantumReady

    public var title: String {
        switch self {
        case .upgradeRecommended:
            "Upgrade Recommended"
        case .manualCheck:
            "Manual Check"
        case .quantumReady:
            "Quantum-Ready"
        }
    }
}

public enum PqcAuditModeDTO: String, Codable, Equatable, Sendable {
    case offlineMachine
    case offlineRepo
    case liveTlsProbe
}

public struct PqcFindingDTO: Codable, Equatable, Sendable, Identifiable {
    public let id: String
    public let technology: String
    public let title: String
    public let source: String
    public let evidence: String
    public let status: PqcStatusDTO
    public let urgency: String
    public let owner: String
    public let summary: String
    public let verifyCommand: String
    public let cookbookId: String
}

public struct PqcAuditSummaryDTO: Codable, Equatable, Sendable {
    public let quantumReady: Int
    public let upgradeRecommended: Int
    public let manualCheck: Int
    public let notInUseCount: Int
    public let filesScanned: Int
    public let symlinksSkipped: Int
    public let bytesSent: UInt64
}

public struct PqcAuditReportDTO: Codable, Equatable, Sendable {
    public let schemaVersion: String
    public let mode: PqcAuditModeDTO
    public let offlineOnly: Bool
    public let targetLabel: String
    public let scannedAt: String
    public let platform: String
    public let summary: PqcAuditSummaryDTO
    public let findings: [PqcFindingDTO]
    public let notInUse: [String]
    public let notes: [String]
}

public struct PqcCookbookEntryDTO: Codable, Equatable, Sendable, Identifiable {
    public let technology: String
    public let title: String
    public let bucket: String
    public let urgency: String
    public let owner: String
    public let summary: String
    public let problemAlgorithm: String
    public let solutionAlgorithm: String
    public let steps: [String]
    public let verifyCommand: String
    public let quietFailures: [String]
    public let sources: [String]

    public var id: String { technology }
}

public struct PqcTlsProbeResultDTO: Codable, Equatable, Sendable {
    public let host: String
    public let port: UInt16
    public let status: PqcStatusDTO
    public let negotiatedTlsVersion: String?
    public let negotiatedGroup: String?
    public let hybridPqSupported: Bool?
    public let routeLabel: String
    public let summary: String
    public let verifyCommand: String
    public let opensslTool: String?
    public let finding: PqcFindingDTO
}

public struct PqcScorecardGroup: Equatable, Sendable, Identifiable {
    public let status: PqcStatusDTO
    public let findings: [PqcFindingDTO]

    public var id: PqcStatusDTO { status }
}

public enum PqcAuditPhase: Equatable, Sendable {
    case idle
    case scanning(target: String)
    case ready(report: PqcAuditReportDTO)
    case failed(message: String)
}

public struct PqcLiveProbeGate: Equatable, Sendable {
    public let allowed: Bool
    public let useTor: Bool
    public let reason: String?
}

public enum PqcAuditPresentation {
    public static func groupedFindings(from report: PqcAuditReportDTO) -> [PqcScorecardGroup] {
        [PqcStatusDTO.upgradeRecommended, .manualCheck, .quantumReady].compactMap { status in
            let items = report.findings.filter { $0.status == status }
            return items.isEmpty ? nil : PqcScorecardGroup(status: status, findings: items)
        }
    }

    public static func honestyCaption(for phase: PqcAuditPhase) -> String {
        switch phase {
        case .idle:
            "Not scanned yet. Audits run locally on this Mac and send nothing over the network."
        case .scanning(let target):
            "Scanning \(target) locally (offline, read-only)…"
        case .ready(let report):
            if report.findings.isEmpty {
                "Checked \(report.targetLabel) locally — no cryptographic findings in scope."
            } else {
                "Checked \(report.targetLabel) locally · \(report.summary.bytesSent) bytes sent."
            }
        case .failed(let message):
            "Couldn’t finish scan: \(message)"
        }
    }

    public static func liveProbeGate(
        securityProfileRaw: String,
        offlineSessionEnforced: Bool,
        preferTor: Bool,
        torSocketAvailable: Bool
    ) -> PqcLiveProbeGate {
        if offlineSessionEnforced {
            return PqcLiveProbeGate(
                allowed: false,
                useTor: false,
                reason: "Disabled while Offline Session is active."
            )
        }
        if securityProfileRaw == "localOnly" {
            return PqcLiveProbeGate(
                allowed: false,
                useTor: false,
                reason: "Disabled in Local-only mode. Offline Mac and folder audits remain available."
            )
        }
        let needsTor = securityProfileRaw == "anonCloud" || preferTor
        if needsTor && !torSocketAvailable {
            return PqcLiveProbeGate(
                allowed: false,
                useTor: true,
                reason: "Start Tor first to check a live website while Tor routing is required."
            )
        }
        return PqcLiveProbeGate(allowed: true, useTor: needsTor, reason: nil)
    }

    public static func isValidProbeDomain(_ raw: String) -> Bool {
        let host = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !host.isEmpty, host.count <= 253, host.contains(".") else { return false }
        guard !host.hasPrefix("-"), !host.hasPrefix("."), !host.hasSuffix("."), !host.contains("..") else {
            return false
        }
        let allowed = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyz0123456789.-")
        guard host.unicodeScalars.allSatisfy({ allowed.contains($0) }) else { return false }
        let blocked = [".localhost", ".local", ".internal", ".home.arpa"]
        if host == "localhost" || host == "home.arpa" || blocked.contains(where: { host.hasSuffix($0) }) {
            return false
        }
        let labels = host.split(separator: ".", omittingEmptySubsequences: false)
        guard labels.allSatisfy({ !$0.isEmpty && $0.count <= 63 && !$0.hasPrefix("-") && !$0.hasSuffix("-") }) else {
            return false
        }
        return labels.last.map { !$0.allSatisfy(\.isNumber) } ?? false
    }
}

public extension CloakFFI {
    static func scanPqcMachineAsync() async throws -> PqcAuditReportDTO {
        try await invokeDetached("pqc.scan_machine")
    }

    static func scanPqcRepoAsync(at rootDir: String) async throws -> PqcAuditReportDTO {
        struct Params: Encodable, Sendable {
            let rootDir: String
        }
        return try await invokeDetached("pqc.scan_repo", params: Params(rootDir: rootDir))
    }

    static func pqcCookbook(technology: String) throws -> PqcCookbookEntryDTO {
        struct Params: Encodable, Sendable {
            let technology: String
        }
        return try invoke("pqc.cookbook", params: Params(technology: technology))
    }

    static func listPqcCookbooks() throws -> [PqcCookbookEntryDTO] {
        try invoke("pqc.cookbook")
    }

    static func probePqcTlsEndpoint(
        host: String,
        port: UInt16 = 443,
        securityProfile: String,
        offlineSessionEnforced: Bool,
        viaTor: Bool,
        torSocksProxy: String?
    ) async throws -> PqcTlsProbeResultDTO {
        struct Params: Encodable, Sendable {
            let host: String
            let port: UInt16
            let securityProfile: String
            let offlineSessionEnforced: Bool
            let viaTor: Bool
            let torSocksProxy: String?
        }
        return try await invokeDetached(
            "pqc.probe_tls_endpoint",
            params: Params(
                host: host,
                port: port,
                securityProfile: securityProfile,
                offlineSessionEnforced: offlineSessionEnforced,
                viaTor: viaTor,
                torSocksProxy: torSocksProxy
            )
        )
    }
}
