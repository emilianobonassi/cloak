import Foundation

enum NotebookInspectorTab: String, CaseIterable, Identifiable {
    case runtime = "Runtime"
    case access = "Access"
    case provenance = "Provenance"
    case agent = "Agent"
    case export = "Export"
    case hub = "Hub"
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

enum NotebookRunModeSelection: Hashable {
    case sourceOnly
    case runtime(NotebookRuntimeOption)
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

struct ProposedCellEditDTO: Codable, Sendable, Identifiable {
    var id: String { proposalId }
    let proposalId: String
    let cellId: String
    let proposedCode: String
    let rationale: String
    let proposedBy: String
    let committed: Bool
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
    var publish: Bool?
    var authorizedCapabilityFingerprint: String?

    var activePreset: String {
        if commitEdits || runCells { return "drive" }
        if proposeEdits { return "suggest" }
        return "inspect"
    }

    var runCellsNeedsReapproval: Bool {
        runCells && (authorizedCapabilityFingerprint?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true)
    }
}

struct MarimoHubConfigDTO: Codable, Sendable {
    let hubUrl: String
    let defaultProject: String
    let tokenTtlSecs: UInt32
    let storesHubRefreshToken: Bool
    let configured: Bool
    let tokenHint: String?
    let updatedAt: String?
}

struct HubDisclosurePreviewDTO: Codable, Sendable {
    let hubUrl: String
    let remoteProject: String
    let includedFiles: [String]
    let excludedFiles: [String]
    let excludedPatterns: [String]
    let dependencies: [String]
    let payloadSha256: String
    let byteLen: Int
    let leakScan: ArtifactLeakScanDTO?
    let readyForPublish: Bool
    let disclosureNotice: String
}

struct NotebookPublishProposalDTO: Codable, Sendable, Identifiable {
    var id: String { proposalId }
    let proposalId: String
    let documentId: String
    let hubUrl: String
    let remoteProject: String
    let payloadSha256: String
    let localDocumentRevision: UInt64
    let baseRemoteEtag: String?
    let proposedBy: String
    let status: String
    let disclosure: HubDisclosurePreviewDTO
    let transportNote: String
    let createdAt: String?
    let resolvedAt: String?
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
    let sourcePath: String?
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
    let proposedEdits: [ProposedCellEditDTO]
    let executionHistory: [NotebookExecutionRecordDTO]
    let dirtyTransientOutputsLost: Bool
    let conversionWarnings: [String]
    let remoteHubUrl: String?
    let remoteHubProject: String?
    let remoteHubRevision: String?
    let remoteEtag: String?
    let publishProposals: [NotebookPublishProposalDTO]

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        documentId = try c.decode(String.self, forKey: .documentId)
        title = try c.decode(String.self, forKey: .title)
        sourcePath = try? c.decode(String.self, forKey: .sourcePath)
        sourceSha256 = try c.decode(String.self, forKey: .sourceSha256)
        trustState = try c.decode(String.self, forKey: .trustState)
        runtimeKind = try c.decode(String.self, forKey: .runtimeKind)
        networkPolicy = try c.decode(NotebookNetworkPolicyDTO.self, forKey: .networkPolicy)
        dependencies = (try? c.decode([String].self, forKey: .dependencies)) ?? []
        fileGrants = (try? c.decode([NotebookFileGrantDTO].self, forKey: .fileGrants)) ?? []
        permission = try c.decode(NotebookPermissionDTO.self, forKey: .permission)
        provenance = try c.decode(NotebookProvenanceDTO.self, forKey: .provenance)
        localDocumentRevision = try c.decode(UInt64.self, forKey: .localDocumentRevision)
        cells = (try? c.decode([NotebookCellDTO].self, forKey: .cells)) ?? []
        proposedEdits = (try? c.decode([ProposedCellEditDTO].self, forKey: .proposedEdits)) ?? []
        executionHistory = (try? c.decode([NotebookExecutionRecordDTO].self, forKey: .executionHistory)) ?? []
        dirtyTransientOutputsLost = (try? c.decode(Bool.self, forKey: .dirtyTransientOutputsLost)) ?? false
        conversionWarnings = (try? c.decode([String].self, forKey: .conversionWarnings)) ?? []
        remoteHubUrl = try? c.decode(String.self, forKey: .remoteHubUrl)
        remoteHubProject = try? c.decode(String.self, forKey: .remoteHubProject)
        remoteHubRevision = try? c.decode(String.self, forKey: .remoteHubRevision)
        remoteEtag = try? c.decode(String.self, forKey: .remoteEtag)
        publishProposals = (try? c.decode([NotebookPublishProposalDTO].self, forKey: .publishProposals)) ?? []
    }
}

struct NotebookLibrarySnapshotDTO: Codable, Sendable {
    let notebooks: [NotebookDocumentDTO]
    let pinnedMarimoVersion: String
    let sandboxHonestyNotice: String
    let hubConfig: MarimoHubConfigDTO?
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
