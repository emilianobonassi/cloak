import CloakControl
import CloakFFI
import CryptoKit
import Foundation

public struct CloudReceiptBundle: Codable, Equatable, Sendable {
    public struct BuildPosture: Codable, Equatable, Sendable {
        public let release, securityProfile: String
        public let binarySHA256, appleCDHash, appleTeamID, pqKeyFingerprint: String?
        public init(release: String, securityProfile: String, binarySHA256: String? = nil, appleCDHash: String? = nil, appleTeamID: String? = nil, pqKeyFingerprint: String? = nil) {
            self.release = release; self.securityProfile = securityProfile; self.binarySHA256 = binarySHA256
            self.appleCDHash = appleCDHash; self.appleTeamID = appleTeamID; self.pqKeyFingerprint = pqKeyFingerprint
        }
    }

    public struct AttestationSummary: Codable, Equatable, Sendable {
        public let modelID: String; public let checkedAt: Date
        public let tlsProtocol, tlsKeyExchange: String?; public let isHybridPostQuantumTLS: Bool
        public init(modelID: String, checkedAt: Date, tlsProtocol: String? = nil, tlsKeyExchange: String? = nil, isHybridPostQuantumTLS: Bool = false) {
            self.modelID = modelID; self.checkedAt = checkedAt; self.tlsProtocol = tlsProtocol
            self.tlsKeyExchange = tlsKeyExchange; self.isHybridPostQuantumTLS = isHybridPostQuantumTLS
        }
    }

    public struct SignatureSummary: Codable, Equatable, Sendable {
        public let kind: String; public let verified: Bool
        public let signingAlgo, signingAddress, requestHash, responseHash, chatId: String?
        public init(from signature: NearResponseSignature) {
            kind = signature.kind?.rawValue ?? "unverified"; verified = signature.isVerified
            signingAlgo = signature.signingAlgo; signingAddress = signature.signingAddress
            requestHash = signature.requestHash; responseHash = signature.responseHash; chatId = signature.chatId
        }
    }

    public struct PhalaSummary: Codable, Equatable, Sendable {
        public let passedAt: Date
        public let keysetDigest, appId, composeSha256, repoUrl, repoCommit: String
        public let receiptId: String
        public let servedAt: Date
        public let keyId, requestSha256, responseSha256: String
        public let upstreamHosts: [String]
        public let tlsProtocol, tlsKeyExchange: String?

        public init(from evidence: PhalaEvidence) {
            passedAt = evidence.proof.passedAt
            keysetDigest = evidence.proof.keysetDigest
            appId = evidence.proof.appId
            composeSha256 = evidence.proof.composeSha256
            repoUrl = evidence.proof.repoUrl
            repoCommit = evidence.proof.repoCommit
            receiptId = evidence.receipt.id
            servedAt = evidence.receipt.servedAt
            keyId = evidence.receipt.keyId
            requestSha256 = evidence.receipt.requestSha256
            responseSha256 = evidence.receipt.responseSha256
            upstreamHosts = evidence.receipt.upstream.map(\.host)
            tlsProtocol = evidence.proof.tlsProtocol
            tlsKeyExchange = evidence.proof.tlsKeyExchange
        }
    }

    public enum UsageProvenance: String, Codable, Equatable, Sendable {
        case measured, providerReported, estimated
    }

    public struct ObservationBounds: Codable, Equatable, Sendable {
        public let requestedModel: String
        public let providerReportedModel: String?
        public let verifiedExecutionScope: String?
        public let usageProvenance: UsageProvenance
        public let scrubbingDetectorVersion: String
        public let scrubbingLimitationsNote: String
        public let observedInterfaces: [String]
        public let confinedExecution: Bool
        public let coverageCaveat: String
        public let retentionCaveat: String

        public static let defaultScrubbingLimitations =
            "No detected secret does not establish absence of disclosure or novel secret formats."
        public static let defaultCoverageCaveat =
            "Covers only interfaces and requests routed through Cloak; unconfined OS processes are outside observation scope."
        public static let defaultRetentionCaveat =
            "Client trace_capture=off settings and provider ZDR flags do not cryptographically prove upstream non-retention."
    }

    public struct Entry: Codable, Equatable, Identifiable, Sendable {
        public var id: UUID { receiptID }
        public let receiptID: UUID; public let sentAt: Date
        public let providerName, modelName, destination, transport: String; public let rewrittenLocally: Bool
        public let replacementCount: Int; public let replacedKinds: [String]; public let restoredPlaceholderCount: Int
        public let outgoingTextSHA256: String; public let priorTurnCount: Int
        public let spendingMethod, spendingDetail: String; public let degradedNotice: String?
        public let nearSignature: SignatureSummary?; public let phala: PhalaSummary?; public let providerEvidenceNote: String?; public let usage: CloudUsageReceipt?
        public let observationBounds: ObservationBounds?

        public init(from receipt: SentCloudReceipt) {
            receiptID = receipt.turnID; sentAt = receipt.sentAt; providerName = receipt.providerName
            modelName = receipt.modelName; destination = receipt.destination; transport = receipt.transport
            rewrittenLocally = receipt.rewrittenLocally; replacementCount = receipt.replacementCount
            replacedKinds = Array(Set(receipt.replacements.map(\.kind))).sorted()
            restoredPlaceholderCount = receipt.restoredPlaceholderCount
            outgoingTextSHA256 = CloudReceiptBundleExporter.sha256Hex(receipt.outgoingText)
            priorTurnCount = receipt.includedContext.priorTurnCount
            spendingMethod = receipt.spending.method; spendingDetail = receipt.spending.detail
            degradedNotice = receipt.degradedNotice
            nearSignature = receipt.nearSignature.map(SignatureSummary.init(from:))
            phala = receipt.phala.map(PhalaSummary.init(from:))
            providerEvidenceNote = receipt.providerEvidenceNote
            usage = receipt.usage
            let execScope: String? = if receipt.nearSignature?.isVerified == true {
                "Verified NEAR response signature (Intel TDX + NVIDIA GPU enclave attested; "
                    + "proves enclave server & Ed25519 key, not model weights or host non-retention)."
            } else if receipt.nearProof != nil {
                "Intel TDX + NVIDIA GPU enclave attested "
                    + "(proves enclave server & key, not model weights or host non-retention)."
            } else if receipt.phala != nil {
                "Verified Phala gateway hardware attestation and receipt; downstream serving hosts are vouched by the gateway."
            } else {
                nil
            }
            let prov: UsageProvenance = switch receipt.usage?.costSource {
            case .reported: .providerReported
            case .estimated: .estimated
            case .unknown, nil: .estimated
            }
            observationBounds = ObservationBounds(
                requestedModel: receipt.modelName,
                providerReportedModel: nil,
                verifiedExecutionScope: execScope,
                usageProvenance: prov,
                scrubbingDetectorVersion: "privacy-shield-v2",
                scrubbingLimitationsNote: ObservationBounds.defaultScrubbingLimitations,
                observedInterfaces: ["cloak-chat"],
                confinedExecution: false,
                coverageCaveat: ObservationBounds.defaultCoverageCaveat,
                retentionCaveat: ObservationBounds.defaultRetentionCaveat
            )
        }
    }

    public let schemaVersion: Int; public let exportedAt: Date; public let redactionPolicy: String
    public let build: BuildPosture; public let teeAttestation: AttestationSummary?
    public let entries: [Entry]; public let bundleSHA256: String

    public init(exportedAt: Date = .now, build: BuildPosture, teeAttestation: AttestationSummary? = nil, entries: [Entry]) {
        self.schemaVersion = 1; self.exportedAt = exportedAt
        self.redactionPolicy = "Redacted observation audit metadata only: raw PII originals, secrets, and plaintext prompts are omitted. Signed receipts prove record integrity, not upstream non-retention or absence of disclosure."
        self.build = build; self.teeAttestation = teeAttestation
        self.entries = entries.sorted { $0.sentAt > $1.sentAt }
        self.bundleSHA256 = CloudReceiptBundleExporter.computeDigest(schemaVersion: 1, exportedAt: exportedAt, build: build, teeAttestation: teeAttestation, entries: self.entries)
    }

    public var hasValidIntegrityDigest: Bool {
        CloudReceiptBundleExporter.computeDigest(schemaVersion: schemaVersion, exportedAt: exportedAt, build: build, teeAttestation: teeAttestation, entries: entries) == bundleSHA256
    }

    public var totalReportedDiemMicroUSD: UInt64 { entries.reduce(0) { $0.saturatingAdd($1.usage?.diemCreditsMicroUSD ?? 0) } }
    public var totalReportedUSDCreditsMicroUSD: UInt64 { entries.reduce(0) { $0.saturatingAdd($1.usage?.usdCreditsMicroUSD ?? 0) } }
    public var totalComputeValueMicroUSD: UInt64 { entries.reduce(0) { $0.saturatingAdd($1.usage?.computeValueMicroUSD ?? 0) } }
    public var totalEthSpentGwei: UInt64 { entries.reduce(0) { $0.saturatingAdd($1.usage?.ethSpentGwei ?? 0) } }
    public var unresolvedUsageCount: Int { entries.count { $0.usage.map { $0.status == .unresolved || $0.costSource == .unknown } ?? false } }
    public var accountCreditEntryCount: Int { entries.count { $0.usage?.fundingKind == .accountCredit } }
    public var walletPaymentEntryCount: Int { entries.count { $0.usage?.fundingKind == .walletPayment } }

    public var usageSummaryLine: String? {
        guard entries.contains(where: { $0.usage != nil }) else { return nil }
        let parts = [
            totalReportedDiemMicroUSD > 0 ? "\(SpendReceipt.formatDIEM(microUnits: totalReportedDiemMicroUSD)) DIEM" : nil,
            totalReportedUSDCreditsMicroUSD > 0 ? "\(ArcUSDC(microUnits: totalReportedUSDCreditsMicroUSD).formattedUSD) credits" : nil,
            totalEthSpentGwei > 0 ? UnifiedBalanceSummary.formatETH(gwei: totalEthSpentGwei) : nil,
            totalComputeValueMicroUSD > 0 ? "\(ArcUSDC(microUnits: totalComputeValueMicroUSD).formattedUSD) compute" : nil,
            unresolvedUsageCount > 0 ? "\(unresolvedUsageCount) unresolved" : nil,
        ].compactMap { $0 }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }
}

public enum CloudReceiptBundleExporter {
    public struct VerificationResult: Equatable, Sendable {
        public let bundle: CloudReceiptBundle; public let digestMatches, unsupportedSchemaVersion: Bool
        public var isValid: Bool { digestMatches && !unsupportedSchemaVersion }
        public var verifiedNearSignatureCount: Int { bundle.entries.count { $0.nearSignature?.verified == true } }
    }

    public static func makeBundle(receipts: [SentCloudReceipt], build: CloudReceiptBundle.BuildPosture, teeAttestation: CloudReceiptBundle.AttestationSummary? = nil, exportedAt: Date = .now) -> CloudReceiptBundle {
        var seen = Set<UUID>()
        let unique = receipts.sorted { $0.sentAt > $1.sentAt }.compactMap { seen.insert($0.turnID).inserted ? CloudReceiptBundle.Entry(from: $0) : nil }
        return CloudReceiptBundle(exportedAt: exportedAt, build: build, teeAttestation: teeAttestation, entries: unique)
    }

    public static func encodeJSON(_ bundle: CloudReceiptBundle) throws -> Data {
        let enc = JSONEncoder(); enc.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]; enc.dateEncodingStrategy = .iso8601
        return try enc.encode(bundle)
    }

    public static func decodeAndVerify(data: Data) throws -> VerificationResult {
        let dec = JSONDecoder(); dec.dateDecodingStrategy = .iso8601
        let bundle = try dec.decode(CloudReceiptBundle.self, from: data)
        return VerificationResult(bundle: bundle, digestMatches: bundle.hasValidIntegrityDigest, unsupportedSchemaVersion: !(1...2).contains(bundle.schemaVersion))
    }

    public static func verifyFile(at url: URL) throws -> VerificationResult { try decodeAndVerify(data: Data(contentsOf: url)) }
    public static func saveOwnerOnly(_ bundle: CloudReceiptBundle, to url: URL) throws { try Places.writeOwnerOnlyAtomically(try encodeJSON(bundle), to: url) }
    public static func sha256Hex(_ text: String) -> String { SHA256.hash(data: Data(text.utf8)).map { String(format: "%02x", $0) }.joined() }

    static func computeDigest(schemaVersion: Int, exportedAt: Date, build: CloudReceiptBundle.BuildPosture, teeAttestation: CloudReceiptBundle.AttestationSummary?, entries: [CloudReceiptBundle.Entry]) -> String {
        struct CanonicalPayload: Encodable {
            let schemaVersion: Int; let exportedAt: Date; let build: CloudReceiptBundle.BuildPosture
            let teeAttestation: CloudReceiptBundle.AttestationSummary?; let entries: [CloudReceiptBundle.Entry]
        }
        let enc = JSONEncoder(); enc.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]; enc.dateEncodingStrategy = .iso8601
        guard let bytes = try? enc.encode(CanonicalPayload(schemaVersion: schemaVersion, exportedAt: exportedAt, build: build, teeAttestation: teeAttestation, entries: entries)) else {
            preconditionFailure("CloudReceiptBundle canonical JSON encoding failed; refusing to hash empty Data")
        }
        return SHA256.hash(data: bytes).map { String(format: "%02x", $0) }.joined()
    }
}

public enum FormalVerificationCatalog {
    public struct SpecItem: Identifiable, Equatable, Decodable, Sendable {
        public let id, name, engine, mappedCode: String
        public let title: String?
        public let scope: String?
        public let platforms: [String]?
        public let configCount: Int?
        public let evidenceStatus: String?
        public let traceConformanceChecked: Bool?
        public let devOnly: Bool?
        public let summary: String?
        public let invariants: [String]
    }
    public struct StatusLegend: Equatable, Decodable, Sendable {
        public let modeled, checked, implemented: String
    }
    private struct WireCatalog: Decodable {
        let tlaModelCount: Int?
        let tlaConfigCount, z3EvaluatedCount, z3UnsupportedCount: Int
        let lean4TheoremCount: Int?
        let lean4Toolchain: String?
        let z3SummaryNote: String
        let scopeDisclaimer: String?
        let statusLegend: StatusLegend?
        let stateMachines, containmentPolicies: [SpecItem]
        let lean4Models: [SpecItem]?
    }
    private static let wire: WireCatalog? = try? CloakFFI.invoke("trust_bundle.formal_catalog")
    public static var isAvailable: Bool { wire != nil }
    public static var tlaModelCount: Int { wire?.tlaModelCount ?? stateMachines.count }
    public static var tlaConfigCount: Int { wire?.tlaConfigCount ?? 0 }
    public static var z3EvaluatedCount: Int { wire?.z3EvaluatedCount ?? 0 }
    public static var z3UnsupportedCount: Int { wire?.z3UnsupportedCount ?? 0 }
    public static var lean4TheoremCount: Int { wire?.lean4TheoremCount ?? 0 }
    public static var lean4Toolchain: String { wire?.lean4Toolchain ?? "" }
    public static var z3SummaryNote: String { wire?.z3SummaryNote ?? "" }
    public static var statusLegend: StatusLegend? { wire?.statusLegend }
    public static var scopeDisclaimer: String {
        wire?.scopeDisclaimer ?? "These Everystate TLA+, OpenShell Z3, and Lean 4 specs are checked in the repository's formal/ suite at build/review time, not executed inside the installed app at runtime. Modeled != checked != implemented; bounded models do not prove shipped code bug-free or replace an independent security audit."
    }
    public static var stateMachines: [SpecItem] { wire?.stateMachines ?? [] }
    public static var containmentPolicies: [SpecItem] { wire?.containmentPolicies ?? [] }
    public static var lean4Models: [SpecItem] { wire?.lean4Models ?? [] }
}
