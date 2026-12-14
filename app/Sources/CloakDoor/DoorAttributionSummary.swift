import CloakChat
import Foundation

/// Honest live Cloak Incognito attribution derived from `Door.requests` (zero hallucinated models).
public struct DoorAttributionSummary: Equatable, Sendable {
    public let requestCount: Int
    public let models: [String]
    public let totalPromptTokens: Int
    public let totalCompletionTokens: Int
    public let totalChargedMicroUSD: UInt64
    public let teeVerifiedCount: Int

    public var modelSummary: String {
        models.isEmpty ? "Actual model: Unknown" : models.joined(separator: ", ")
    }

    /// Returns `true` strictly when the receipt carries verified hardware TEE evidence
    /// (verified NEAR `.providerTee` response signature or verified Phala TEE evidence).
    public static func hasVerifiedTEEEvidence(_ receipt: SentCloudReceipt) -> Bool {
        if let sig = receipt.nearSignature, sig.status == .verified, sig.kind == .providerTee {
            return true
        }
        if let phala = receipt.phala, !phala.receipt.responseSha256.isEmpty, !phala.proof.composeSha256.isEmpty {
            return true
        }
        return false
    }

    public static func summarize(_ requests: [AgentRequest]) -> DoorAttributionSummary {
        var seenModels: [String] = []
        var promptSum = 0
        var completionSum = 0
        var chargedSum: UInt64 = 0
        var teeCount = 0
        for req in requests {
            if let m = req.model?.trimmingCharacters(in: .whitespacesAndNewlines), !m.isEmpty, !seenModels.contains(m) {
                seenModels.append(m)
            }
            let (nextPrompt, promptOverflow) = promptSum.addingReportingOverflow(max(0, req.promptTokens ?? 0))
            promptSum = promptOverflow ? Int.max : nextPrompt
            let (nextComp, compOverflow) = completionSum.addingReportingOverflow(max(0, req.completionTokens ?? 0))
            completionSum = compOverflow ? Int.max : nextComp
            let (nextCharged, chargedOverflow) = chargedSum.addingReportingOverflow(req.chargedMicroUSD ?? 0)
            chargedSum = chargedOverflow ? UInt64.max : nextCharged
            if let receipt = req.sentReceipt, hasVerifiedTEEEvidence(receipt) {
                teeCount += 1
            }
        }
        return DoorAttributionSummary(
            requestCount: requests.count,
            models: seenModels,
            totalPromptTokens: promptSum,
            totalCompletionTokens: completionSum,
            totalChargedMicroUSD: chargedSum,
            teeVerifiedCount: teeCount
        )
    }
}
