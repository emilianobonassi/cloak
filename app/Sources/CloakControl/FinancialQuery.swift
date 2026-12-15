import CloakFFI
import Foundation

// MARK: - Canonical Shared Financial Query Contract (Milestone B)
// Thin typed Swift wrapper over Rust `cloak_core::financial_query` via `CloakFFI`.
// Never duplicates balance math or freshness reduction locally.

public enum PrivacyCompartment: String, CaseIterable, Codable, Hashable, Sendable {
    case publicOperating, bridgeTransit, providerAccount
    case privatePoolEvm, privatePoolUtxo, devExperimental
}

public enum CustodyKind: String, CaseIterable, Codable, Hashable, Sendable {
    case localIsolatedWallet, shieldedPool, paymentChannel, providerCreditAccount, bridgeEscrow
}

public struct FinancialAccountRef: Codable, Equatable, Hashable, Sendable {
    public let compartment: PrivacyCompartment
    public let accountId: String
    public let chainId: UInt64?
    public let label: String
    public let custodyKind: CustodyKind
}

public struct CanonicalAssetId: Codable, Equatable, Hashable, Sendable {
    public let canonicalId: String
    public let displaySymbol: String
    public let decimals: UInt8
    public let isUsdPeggedUnit: Bool
}

public struct ExactQuantity: Codable, Equatable, Hashable, Sendable {
    public let atomic: String
    public let decimals: UInt8
    public let formatted: String
    public let usdMicroEquivalent: UInt64?
}

public struct FiatValuation: Codable, Equatable, Hashable, Sendable {
    public let usdMicro: UInt64
    public let observedAt: String
    public let source: String
    public let stale: Bool
}

public enum FreshnessState: String, CaseIterable, Codable, Hashable, Sendable {
    case current, cached, partial, unknown, blockedByPolicy, reconciliationRequired
}

public enum BalanceCategory: String, CaseIterable, Codable, Hashable, Sendable {
    case available, reserved, channelLocked, awaitingSettlement
    case shieldedPendingConditions, refundableAfterDelay, providerCredit, estimatedStale
}

public enum CoverageStatus: String, CaseIterable, Codable, Hashable, Sendable {
    case queried, queriedEmpty, neverQueried, refreshFailedPreservedCache
    case refreshFailedNoCache, blockedByPolicy, staleSnapshot, reconciliationRequired
}

public struct CoverageRecord: Codable, Equatable, Hashable, Sendable {
    public let source: String
    public let compartment: PrivacyCompartment
    public let status: CoverageStatus
    public let freshness: FreshnessState
    public let observedAt: String?
    public let confirmedCheckpoint: String?
    public let policyEpoch: UInt64
    public let generation: UInt64
    public let failureReason: String?
}

public struct FinancialPosition: Codable, Equatable, Hashable, Sendable {
    public let positionId: String
    public let account: FinancialAccountRef
    public let asset: CanonicalAssetId
    public let category: BalanceCategory
    public let quantity: ExactQuantity
    public let fiatValuation: FiatValuation?
    public let freshness: FreshnessState
    public let spendableNow: Bool
    public let restrictions: [String]
    public let recoveryAction: String?
    public let evidenceRefs: [String]
    public let source: String

    private enum CodingKeys: String, CodingKey {
        case positionId, account, asset, category, quantity, fiatValuation
        case freshness, spendableNow, restrictions, recoveryAction, evidenceRefs, source
    }

    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        positionId = try c.decode(String.self, forKey: .positionId)
        account = try c.decode(FinancialAccountRef.self, forKey: .account)
        asset = try c.decode(CanonicalAssetId.self, forKey: .asset)
        category = try c.decode(BalanceCategory.self, forKey: .category)
        quantity = try c.decode(ExactQuantity.self, forKey: .quantity)
        fiatValuation = try c.decodeIfPresent(FiatValuation.self, forKey: .fiatValuation)
        freshness = try c.decode(FreshnessState.self, forKey: .freshness)
        spendableNow = try c.decode(Bool.self, forKey: .spendableNow)
        restrictions = try c.decodeIfPresent([String].self, forKey: .restrictions) ?? []
        recoveryAction = try c.decodeIfPresent(String.self, forKey: .recoveryAction)
        evidenceRefs = try c.decodeIfPresent([String].self, forKey: .evidenceRefs) ?? []
        source = try c.decode(String.self, forKey: .source)
    }
}

public enum AttentionSeverity: String, CaseIterable, Codable, Hashable, Sendable {
    case info, warning, actionRequired
}

public struct FinancialAttentionItem: Codable, Equatable, Hashable, Sendable {
    public let code: String
    public let severity: AttentionSeverity
    public let compartment: PrivacyCompartment
    public let positionId: String?
    public let summary: String
    public let recoveryAction: String
}

public struct CategoryUsdTotals: Codable, Equatable, Hashable, Sendable {
    public let availableMicroUsd: UInt64
    public let reservedMicroUsd: UInt64
    public let channelLockedMicroUsd: UInt64
    public let awaitingSettlementMicroUsd: UInt64
    public let shieldedPendingConditionsMicroUsd: UInt64
    public let refundableAfterDelayMicroUsd: UInt64
    public let providerCreditMicroUsd: UInt64
    public let estimatedStaleMicroUsd: UInt64
    public let totalSpendableNowMicroUsd: UInt64
}

public struct FinancialQuerySnapshot: Codable, Equatable, Hashable, Sendable {
    public let schemaVersion: UInt32
    public let computedAt: String
    public let securityProfile: String
    public let offlineSessionEnforced: Bool
    public let policyEpoch: UInt64
    public let expectedGeneration: UInt64
    public let overallFreshness: FreshnessState
    public let hasUncertainOrMissingSources: Bool
    public let usdTotals: CategoryUsdTotals
    public let positions: [FinancialPosition]
    public let coverage: [CoverageRecord]
    public let attentionItems: [FinancialAttentionItem]
}

public struct ExplainBalanceRequest: Codable, Equatable, Hashable, Sendable {
    public let assetCanonicalId: String?
    public let compartment: PrivacyCompartment?
    public let neededAtomic: String?
    public let neededMicroUsd: UInt64?

    public init(
        assetCanonicalId: String? = nil,
        compartment: PrivacyCompartment? = nil,
        neededAtomic: String? = nil,
        neededMicroUsd: UInt64? = nil
    ) {
        self.assetCanonicalId = assetCanonicalId
        self.compartment = compartment
        self.neededAtomic = neededAtomic
        self.neededMicroUsd = neededMicroUsd
    }
}

public struct BalanceExplanation: Codable, Equatable, Hashable, Sendable {
    public let canFundNow: Bool
    public let overallFreshness: FreshnessState
    public let assetCanonicalId: String?
    public let spendableNowAtomic: String
    public let spendableNowMicroUsd: UInt64
    public let nonSpendableByCategoryMicroUsd: [String: UInt64]
    public let matchingPositionIds: [String]
    public let blockingReasons: [String]
    public let recommendedRecoveryActions: [String]
}

public enum FinancialQueryClient {
    public static func overview(inputJSON: String, nowRfc3339: String? = nil) async throws -> FinancialQuerySnapshot {
        struct Req: Encodable, Sendable { let input: CloakFFIRawValue; let nowRfc3339: String? }
        return try await CloakFFI.invokeDetached("financial_query.overview", params: Req(input: CloakFFIRawValue(inputJSON), nowRfc3339: nowRfc3339))
    }

    public static func explainBalance(
        inputJSON: String,
        request: ExplainBalanceRequest,
        nowRfc3339: String? = nil
    ) async throws -> BalanceExplanation {
        struct Req: Encodable, Sendable { let input: CloakFFIRawValue; let request: ExplainBalanceRequest; let nowRfc3339: String? }
        return try await CloakFFI.invokeDetached(
            "financial_query.explain_balance",
            params: Req(input: CloakFFIRawValue(inputJSON), request: request, nowRfc3339: nowRfc3339)
        )
    }

    public static func localOverview(
        dataDir: String,
        securityProfile: String,
        offlineSessionEnforced: Bool,
        policyEpoch: UInt64? = nil,
        expectedGeneration: UInt64 = 1,
        nowRfc3339: String? = nil
    ) async throws -> FinancialQuerySnapshot {
        struct Req: Encodable, Sendable {
            let dataDir: String; let securityProfile: String; let offlineSessionEnforced: Bool
            let policyEpoch: UInt64?; let expectedGeneration: UInt64; let nowRfc3339: String?
        }
        return try await CloakFFI.invokeDetached(
            "financial_query.local_overview",
            params: Req(
                dataDir: dataDir, securityProfile: securityProfile, offlineSessionEnforced: offlineSessionEnforced,
                policyEpoch: policyEpoch, expectedGeneration: expectedGeneration, nowRfc3339: nowRfc3339
            )
        )
    }
}
