import Foundation

enum BioSubTab: String, CaseIterable, Identifiable {
    case explore = "Explore"
    case research = "Research"
    case labs = "Labs"
    case fundingAndIP = "Funding & IP"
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
    let configuredHint: String?
    let configurableInGui: Bool?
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

struct OpenLabsPostDraftDTO: Codable, Sendable, Identifiable {
    var id: String { draftId }
    let draftId: String
    let title: String
    let body: String
    let citations: [String]
    let frozenSha256: String
    let readyForReview: Bool
    let disclosure: BioDisclosurePreviewDTO?
    let browserUrl: String
    let createdAt: String?
}

struct BioLaunchListingDTO: Codable, Sendable, Identifiable {
    var id: String { launchId }
    let launchId: String
    let name: String
    let thesisSummary: String
    let fundingStatus: String
    let chainId: UInt64
    let contractAddress: String
    let evidenceState: String
    let writeSupported: Bool
    let watched: Bool
    let browserUrl: String
}

struct LabRoleAssignmentDTO: Codable, Sendable, Identifiable {
    var id: String { "\(labId):\(memberId)" }
    let labId: String
    let memberId: String
    let role: String
    let assignedBy: String
    let updatedAt: String?
}

struct LabFileRevisionDTO: Codable, Sendable, Identifiable {
    var id: String { "\(version):\(contentSha256)" }
    let version: UInt32
    let contentSha256: String
    let sizeBytes: UInt64
    let authorIdentity: String
    let agentContributionBadge: String?
    let serviceModelProvenance: String?
    let recordedAt: String?
}

struct LabProvenanceRecordDTO: Codable, Sendable, Identifiable {
    var id: String { fileId }
    let fileId: String
    let labId: String
    let path: String
    let latestVersion: UInt32
    let authorIdentity: String
    let agentContributionBadge: String?
    let serviceModelProvenance: String?
    let citations: [String]
    let revisions: [LabFileRevisionDTO]
}

struct OnchainIpStateDTO: Codable, Sendable {
    let `protocol`: String
    let chainId: UInt64
    let chainName: String
    let contractName: String
    let contractAddress: String
    let eip55Verified: Bool
    let evidenceState: String
    let writeSupported: Bool
    let observedSummary: String
}

struct LegalRightsNoticeDTO: Codable, Sendable {
    let rightsInterpretation: String
    let computesPatentOwnershipPct: Bool
    let agentCanAcceptLegalTerms: Bool
    let ownershipWarning: String
    let browserHandoffUrl: String
}

struct MoleculeTokenizationInspectionDTO: Codable, Sendable, Identifiable {
    var id: String { targetId }
    let targetId: String
    let title: String
    let onchainState: OnchainIpStateDTO
    let legalRights: LegalRightsNoticeDTO
}

struct ScienceWorkspaceSnapshotDTO: Codable, Sendable {
    let networkGate: ScienceNetworkGateDTO
    let envelopeVerified: Bool
    let rightsInterpretation: String
    let identities: [ScienceIdentityStatusDTO]
    let openlabs: [OpenLabsProjectDTO]
    let openlabsDrafts: [OpenLabsPostDraftDTO]?
    let cachedResearch: [BiosResearchResultDTO]
    let labs: [MoleculeLabDTO]
    let launches: [BioLaunchListingDTO]?
    let tokenization: [MoleculeTokenizationInspectionDTO]?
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
