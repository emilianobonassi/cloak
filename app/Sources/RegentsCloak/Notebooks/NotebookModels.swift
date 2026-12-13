import Foundation

enum NotebookInspectorTab: String, CaseIterable, Identifiable {
    case runtime = "Runtime"
    case access = "Access"
    case provenance = "Provenance"
    case agent = "Agent"
    case export = "Export"
    var id: Self { self }
}

enum NotebookTrustOption: String, CaseIterable, Identifiable {
    case sourceOnly = "sourceOnly"
    case wasm = "wasm"
    case sealed = "sealed"
    case localTrusted = "localTrusted"
    var id: Self { self }
}

enum NotebookRuntimeOption: String, CaseIterable, Identifiable {
    case localPython = "localPython"
    case sealedVm = "sealedVm"
    case wasm = "wasm"
    var id: Self { self }
}

enum NotebookNetworkPolicyDTO: Codable, Sendable, Equatable {
    case off
    case approvedDomains([String])
    case userApproved

    private enum CodingKeys: String, CodingKey { case approvedDomains }

    init(from decoder: Decoder) throws {
        if let single = try? decoder.singleValueContainer(), let raw = try? single.decode(String.self) {
            self = raw == "userApproved" ? .userApproved : .off
            return
        }
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self = .approvedDomains((try? c.decode([String].self, forKey: .approvedDomains)) ?? [])
    }

    func encode(to encoder: Encoder) throws {
        switch self {
        case .off:
            var c = encoder.singleValueContainer()
            try c.encode("off")
        case .userApproved:
            var c = encoder.singleValueContainer()
            try c.encode("userApproved")
        case .approvedDomains(let d):
            var c = encoder.container(keyedBy: CodingKeys.self)
            try c.encode(d, forKey: .approvedDomains)
        }
    }

    var label: String {
        switch self {
        case .off: "Network Off"
        case .approvedDomains(let d): "Approved (\(d.count))"
        case .userApproved: "User-Approved"
        }
    }
}

struct NotebookCellDTO: Codable, Sendable, Identifiable {
    var id: String { cellId }
    let cellId: String
    let name: String
    let cellType: String
    let code: String
}

struct NotebookFileGrantDTO: Codable, Sendable, Identifiable {
    var id: String { grantId }
    let grantId: String
    let path: String
    let label: String
    let readOnly: Bool
}

struct NotebookPermissionDTO: Codable, Sendable {
    var readSource: Bool
    var proposeEdits: Bool
    var commitEdits: Bool
    var runCells: Bool
    var installPackages: Bool
    var readGrantedFiles: Bool
    var authorizedCapabilityFingerprint: String?
}

struct NotebookProvenanceDTO: Codable, Sendable {
    let origin: String
    let marimoVersion: String
    let pythonVersion: String
}

struct NotebookExecutionRecordDTO: Codable, Sendable, Identifiable {
    var id: String { recordId }
    let recordId: String
    let exitStatus: String
}

struct NotebookDocumentDTO: Codable, Sendable, Identifiable {
    var id: String { documentId }
    let documentId: String
    let title: String
    let sourceSha256: String
    let trustState: String
    let runtimeKind: String
    let networkPolicy: NotebookNetworkPolicyDTO
    let dependencies: [String]
    let fileGrants: [NotebookFileGrantDTO]
    let permission: NotebookPermissionDTO
    let provenance: NotebookProvenanceDTO
    let localDocumentRevision: UInt64
    let cells: [NotebookCellDTO]
    let executionHistory: [NotebookExecutionRecordDTO]
    let dirtyTransientOutputsLost: Bool
    let conversionWarnings: [String]
}

struct NotebookLibrarySnapshotDTO: Codable, Sendable {
    let notebooks: [NotebookDocumentDTO]
    let pinnedMarimoVersion: String
    let sandboxHonestyNotice: String
}

struct MarimoLaunchSpecDTO: Codable, Sendable {
    let documentId: String
    let port: UInt16
    let loopbackUrl: String
    let workspaceDir: String
    let args: [String]
    let env: [String: String]
}

struct NotebookExportOutcomeDTO: Codable, Sendable {
    let format: String
    let outputPath: String
    let byteLen: Int
    let sha256: String
}

struct WasmCompatibilityReportDTO: Codable, Sendable {
    let compatible: Bool
    let incompatiblePackages: [String]
    let equivalenceNotice: String
}
