import Foundation

enum BioSubTab: String, CaseIterable, Identifiable {
    case explore = "Explore"
    case research = "Research"
    case labs = "Labs"
    var id: Self { self }
}

enum BioPrivacyProfileOption: String, CaseIterable, Identifiable {
    case localOnly = "localOnly"
    case researchNetwork = "researchNetwork"
    case publish = "publish"
    case financial = "financial"
    case legal = "legal"
    var id: Self { self }
    var title: String {
        switch self {
        case .localOnly: "Local-only"
        case .researchNetwork: "Research Network"
        case .publish: "Publish"
        case .financial: "Financial"
        case .legal: "Legal"
        }
    }
}

struct ScienceNetworkGateDTO: Codable, Sendable {
    let allowed: Bool
    let viaTor: Bool
    let reason: String?
}

struct ScienceIdentityStatusDTO: Codable, Sendable, Identifiable {
    var id: String { kind }
    let kind: String
    let label: String
    let configured: Bool
}

struct OpenLabsProjectDTO: Codable, Sendable, Identifiable {
    var id: String { projectId }
    let projectId: String
    let title: String
    let hypothesisSummary: String
    let evidenceState: String
    let citationCount: UInt32
    let browserUrl: String
}

struct BiosResearchResultDTO: Codable, Sendable, Identifiable {
    var id: String { researchId }
    let researchId: String
    let question: String
    let synthesisMarkdown: String
    let authorIdentity: String
    let peerReviewStatus: String
    let correctnessAssessment: String
    let citations: [String]
}

struct MoleculeLabDTO: Codable, Sendable, Identifiable {
    var id: String { labId }
    let labId: String
    let name: String
    let category: String
    let summary: String
    let chainId: UInt64
    let contractAddress: String
    let evidenceState: String
    let privacyNote: String
}

struct LabFileEntryDTO: Codable, Sendable, Identifiable {
    var id: String { fileId }
    let fileId: String
    let path: String
    let version: UInt32
    let sizeBytes: UInt64
    let contentSha256: String
    let encryptedLocally: Bool
    let encryptionLabel: String
    let agentContributionBadge: String?
}

struct ContractManifestEntryDTO: Codable, Sendable, Identifiable {
    var id: String { "\(chainId):\(address)" }
    let name: String
    let chainId: UInt64
    let address: String
    let evidenceState: String
}

struct ScienceOperationDTO: Codable, Sendable, Identifiable {
    var id: String { opId }
    let opId: String
    let phase: String
    let payloadSha256: String
    let summary: String
    let exactEffect: String
}

struct ScienceWorkspaceSnapshotDTO: Codable, Sendable {
    let networkGate: ScienceNetworkGateDTO
    let envelopeVerified: Bool
    let rightsInterpretation: String
    let identities: [ScienceIdentityStatusDTO]
    let openlabs: [OpenLabsProjectDTO]
    let cachedResearch: [BiosResearchResultDTO]
    let labs: [MoleculeLabDTO]
    let contracts: [ContractManifestEntryDTO]
    let operations: [ScienceOperationDTO]
}

struct BioResearchPreviewResponseDTO: Codable, Sendable {
    let mode: String
    let note: String
    let disclosurePreview: BioDisclosurePreviewDTO
}

struct ArtifactLeakScanDTO: Codable, Sendable {
    let passed: Bool
    let secretCount: Int
    let piiCount: Int
    let binaryUnscanned: Bool
    let privateTermHits: [String]
    let corpusOverlapHits: [String]
    let findings: [String]

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        passed = (try? c.decode(Bool.self, forKey: .passed)) ?? true
        secretCount = (try? c.decode(Int.self, forKey: .secretCount)) ?? 0
        piiCount = (try? c.decode(Int.self, forKey: .piiCount)) ?? 0
        binaryUnscanned = (try? c.decode(Bool.self, forKey: .binaryUnscanned)) ?? false
        privateTermHits = (try? c.decode([String].self, forKey: .privateTermHits)) ?? []
        corpusOverlapHits = (try? c.decode([String].self, forKey: .corpusOverlapHits)) ?? []
        findings = (try? c.decode([String].self, forKey: .findings)) ?? []
    }
}

struct MetadataScrubReportDTO: Codable, Sendable {
    let scrubbed: Bool
    let format: String
    let removedFields: [String]
    let warning: String?
}

struct BioDisclosurePreviewDTO: Codable, Sendable {
    let payloadSha256: String
    let exactPreview: String
    let reversible: Bool
    let leakScan: ArtifactLeakScanDTO?
    let metadataScrubbed: MetadataScrubReportDTO?
}

struct StagedSciencePayloadDTO: Codable, Sendable, Identifiable {
    var id: String { stageId }
    let stageId: String
    let labId: String?
    let fileName: String
    let sizeBytes: Int
    let frozenSha256: String
    let readyForReview: Bool
    let disclosure: BioDisclosurePreviewDTO?
}
