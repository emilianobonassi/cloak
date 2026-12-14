@testable import CloakChat
import Foundation

/// Test-only preview data sources for Phase 2 & Phase 3 Shielded Wallet unit tests
/// (kept strictly in `CloakTests` so hardcoded mock 0zk addresses & fake tx hashes never ship in production).
struct ShieldedWalletPhase2PreviewSource: ShieldedWalletPhase2DataSource {
    let referenceNowUnix: Int64; let simulateStalePoolStats: Bool
    init(referenceNowUnix: Int64 = Int64(Date().timeIntervalSince1970), simulateStalePoolStats: Bool = false) {
        self.referenceNowUnix = referenceNowUnix; self.simulateStalePoolStats = simulateStalePoolStats
    }

    func loadPoolStats(chainId: UInt64) async throws -> PoolAnonymitySnapshot {
        PoolAnonymitySnapshot(chainId: chainId, asOfUnix: simulateStalePoolStats ? referenceNowUnix - 7200 : referenceNowUnix - 180, staleAfterSeconds: 1800, buckets: [
            .init(tokenSymbol: "USDC", bucketAmountDecimal: "100", depositCount: 64, exitCount: 51, windowDays: 30),
            .init(tokenSymbol: "USDC", bucketAmountDecimal: "500", depositCount: 42, exitCount: 38, windowDays: 30),
            .init(tokenSymbol: "USDC", bucketAmountDecimal: "1000", depositCount: 89, exitCount: 74, windowDays: 30),
            .init(tokenSymbol: "USDC", bucketAmountDecimal: "5000", depositCount: 23, exitCount: 19, windowDays: 30),
            .init(tokenSymbol: "ETH", bucketAmountDecimal: "0.1", depositCount: 53, exitCount: 44, windowDays: 30),
            .init(tokenSymbol: "ETH", bucketAmountDecimal: "0.5", depositCount: 31, exitCount: 27, windowDays: 30),
            .init(tokenSymbol: "ETH", bucketAmountDecimal: "1", depositCount: 72, exitCount: 65, windowDays: 30),
        ], isDistinctDepositorEstimate: false)
    }

    func loadNotesAndUTXOs(chainId: UInt64) async throws -> ShieldedNotesSnapshot {
        ShieldedNotesSnapshot(chainId: chainId, asOfBlock: 26_610_420, asOfUnix: referenceNowUnix - 45, notes: [
            .init(id: "note-usdc-100", tokenSymbol: "USDC", amountDecimal: "100", chainId: chainId, lockReason: .spendable, receivedAtUnix: referenceNowUnix - 90_000, commitmentPrefix: "0x8a4f91c2b0e1"),
            .init(id: "note-usdc-500", tokenSymbol: "USDC", amountDecimal: "498.75", chainId: chainId, lockReason: .poiStandby(remainingSeconds: 1620, standbyEndsAtUnix: referenceNowUnix + 1620), receivedAtUnix: referenceNowUnix - 1980, commitmentPrefix: "0x3c11d4a7e904"),
            .init(id: "note-eth-01", tokenSymbol: "ETH", amountDecimal: "0.1", chainId: chainId, lockReason: .unconfirmedBlock(confirmations: 4, required: 12), receivedAtUnix: referenceNowUnix - 96, commitmentPrefix: "0x91be07f24a61"),
            .init(id: "note-usdc-inflight", tokenSymbol: "USDC", amountDecimal: "50", chainId: chainId, lockReason: .inFlightBroadcast(txRef: "0xabcdef1234567890abcdef1234567890abcdef1234567890abcdef1234567890"), receivedAtUnix: referenceNowUnix - 180_000, commitmentPrefix: "0x6f20a8d112ce"),
            .init(id: "note-usdc-spent", tokenSymbol: "USDC", amountDecimal: "25", chainId: chainId, lockReason: .spent, receivedAtUnix: referenceNowUnix - 400_000, commitmentPrefix: "0x04de9b77c103"),
        ])
    }

    func loadActivityHistory(chainId: UInt64) async throws -> ShieldedActivitySnapshot {
        ShieldedActivitySnapshot(chainId: chainId, asOfUnix: referenceNowUnix - 45, isEncryptedAtRest: true, entries: [
            .init(id: "act-01", kind: .shield, tokenSymbol: "USDC", amountDecimal: "500", feeDecimal: "1.25", status: .poiStandby, timestampUnix: referenceNowUnix - 1980, txHash: "0x111122223333444455556666777788889999aaaabbbbccccddddeeeeffff0001", counterpartyLabel: "Self (0x71C7656EC7ab88b098defB751B7401B5f6d8976F)", broadcastMode: .selfEoa),
            .init(id: "act-02", kind: .privateTransfer, tokenSymbol: "USDC", amountDecimal: "100", feeDecimal: "0.35", status: .confirmed, timestampUnix: referenceNowUnix - 90_000, txHash: "0x22223333444455556666777788889999aaaabbbbccccddddeeeeffff00000002", counterpartyLabel: "0zk1qyq8examplepartneraddress9876543210abcdefghijklm", broadcastMode: .publicBroadcaster),
            .init(id: "act-03", kind: .privateAiFund, tokenSymbol: "USDC", amountDecimal: "25", feeDecimal: "0.10", status: .confirmed, timestampUnix: referenceNowUnix - 172_800, txHash: "0x3333444455556666777788889999aaaabbbbccccddddeeeeffff000000000003", counterpartyLabel: "Private AI rail", broadcastMode: .relayAdapt7702),
            .init(id: "act-04", kind: .unshield, tokenSymbol: "ETH", amountDecimal: "0.1", feeDecimal: "0.00025", status: .confirmed, timestampUnix: referenceNowUnix - 259_200, txHash: "0x444455556666777788889999aaaabbbbccccddddeeeeffff0000000000000004", counterpartyLabel: "0xAb5801a7D398351b8bE11C439e05C5B3259aeC9B", broadcastMode: .publicBroadcaster),
        ])
    }
}

struct ShieldedWalletPhase3PreviewSource: ShieldedWalletPhase3DataSource {
    static let mainnetUsdcAddress = "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48", baseUsdcAddress = "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"
    static let chainlinkEthUsdFeed = "0x5f4eC3Df9cbd43714FE2740f5E3616155c5b8419", chainlinkUsdcUsdFeed = "0x8fFfFfd4AfB6115b954Bd326cbe7B4BA576818f6"
    static let cowVaultRelayer = "0xC92E8bdf79f0507f65a392b0ab4667716BFE0110"
    static let sampleEphemeralZkApi = "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed", sampleEphemeralVenice = "0xfB6916095ca1df60bB79Ce92cE3Ea74c37c5d359", sampleEphemeralBoundless = "0xdbF03B407c01E7cD3CBea99509d93f8DDDC8C6FB"
    let referenceNowUnix: Int64
    init(referenceNowUnix: Int64 = Int64(Date().timeIntervalSince1970)) { self.referenceNowUnix = referenceNowUnix }

    func loadSupportedChains() async throws -> SupportedChainsResponse {
        SupportedChainsResponse(chains: [
            .init(chainId: .ethereum, availableRails: [.direct, .cow, .across, .cctp], supportedTokens: ["USDC", "ETH", "WETH"]),
            .init(chainId: .arbitrum, availableRails: [.direct, .cow, .across, .cctp], supportedTokens: ["USDC", "ETH"]),
            .init(chainId: .polygon, availableRails: [.direct, .across, .cctp], supportedTokens: ["USDC", "POL"]),
            .init(chainId: .base, availableRails: [.across, .cctp, .cow], supportedTokens: ["USDC", "ETH"]),
            .init(chainId: .arc, availableRails: [.cctp, .across], supportedTokens: ["USDC"]),
            .init(chainId: .tempo, availableRails: [.across], supportedTokens: ["USDC.e"]),
            .init(chainId: .sepolia, availableRails: [.direct, .across], supportedTokens: ["USDC", "ETH"]),
            .init(chainId: .localTestchain, availableRails: [.direct], supportedTokens: ["USDC", "ETH"]),
        ])
    }

    func requestPrivateSwapQuote(_ r: PrivateSwapQuoteRequest) async throws -> PrivateSwapQuote {
        let sell = ShieldedDecimalParser.parsePOSIX(r.sellAmountDecimal) ?? Decimal(100), s = r.sellTokenSymbol.uppercased(), b = r.buyTokenSymbol.uppercased()
        let (rate, feed, pair): (Decimal, String, String) = s == "USDC" && b == "ETH" ? (Decimal(string: "0.0004")!, Self.chainlinkEthUsdFeed, "USDC / ETH")
            : s == "ETH" && b == "USDC" ? (Decimal(2500), Self.chainlinkEthUsdFeed, "ETH / USDC") : (Decimal(1), Self.chainlinkUsdcUsdFeed, "\(s) / \(b)")
        let fee = sell * Decimal(string: "0.0025")!, exp = (sell - fee) * rate, slip = min(max(10, r.maxSlippageBps), 50)
        return PrivateSwapQuote(
            quoteId: "preview-swap-\(r.sourceChainId.rawValue)-\(r.destinationChainId.rawValue)-\(referenceNowUnix)", rail: r.preferredRail ?? (r.sourceChainId == r.destinationChainId ? .cow : .across),
            sourceChainId: r.sourceChainId, destinationChainId: r.destinationChainId, sellTokenSymbol: r.sellTokenSymbol, sellTokenAddress: r.sellTokenAddress,
            buyTokenSymbol: r.buyTokenSymbol, buyTokenAddress: r.buyTokenAddress, sellAmountDecimal: r.sellAmountDecimal,
            expectedBuyAmountDecimal: NSDecimalNumber(decimal: exp).stringValue, minBuyAmountDecimal: NSDecimalNumber(decimal: exp * (Decimal(10_000) - Decimal(slip)) / Decimal(10_000)).stringValue,
            feeDecimal: NSDecimalNumber(decimal: fee).stringValue, slippageBps: slip, priceImpactBps: 18,
            chainlinkOracle: .init(feedAddress: feed, pairLabel: pair, referenceRateDecimal: NSDecimalNumber(decimal: rate).stringValue, updatedAtUnix: referenceNowUnix - 45, heartbeatSeconds: 3600, roundId: "18446744073709561234"),
            isolatedTorCircuitId: "tor-circuit-swap-\(referenceNowUnix)", routerAddress: Self.cowVaultRelayer, recipientAddress: r.recipientAddress, expiresAtUnix: referenceNowUnix + 180)
    }

    func executePrivateSwap(_ r: PrivateSwapExecuteRequest) async throws -> PrivateSwapExecuteResponse {
        .init(quoteId: r.quoteId, exactQuoteSha256: r.exactQuoteSha256, txHash: "0x111122223333444455556666777788889999aaaabbbbccccddddeeeeffff1111", status: .pending, submittedAtUnix: referenceNowUnix)
    }

    func requestPrivateAIFundingQuote(_ r: PrivateAIFundingQuoteRequest) async throws -> PrivateAIFundingQuote {
        let src = ShieldedDecimalParser.parsePOSIX(r.sourceAmountDecimal) ?? Decimal(25), fee = src * Decimal(string: "0.005")!, net = max(Decimal(0), src - fee), isEth = r.sourceTokenSymbol.uppercased() == "ETH"
        let (eph, summary, rate, feed, pair, credits): (String, String, Decimal, String, String, Decimal) = switch r.target {
        case .zkapiEth: (Self.sampleEphemeralZkApi, "\(r.sourceChainId.shortName) RAILGUN → Fresh one-time zkAPI ETH deposit address", isEth ? Decimal(1) : Decimal(string: "0.0004")!, Self.chainlinkEthUsdFeed, isEth ? "ETH / ETH" : "USDC / ETH", isEth ? net * Decimal(2500) : net)
        case .veniceBaseUsdc: (Self.sampleEphemeralVenice, "\(r.sourceChainId.shortName) RAILGUN → Across → Fresh one-time Base USDC address (Venice USD/DIEM)", Decimal(1), Self.chainlinkUsdcUsdFeed, "USDC / USD", net)
        case .boundlessTempoUsdce: (Self.sampleEphemeralBoundless, "\(r.sourceChainId.shortName) RAILGUN → Across → Fresh one-time Tempo USDC.e address (Boundless)", Decimal(1), Self.chainlinkUsdcUsdFeed, "USDC / USDC.e", net)
        }
        let rateText = NSDecimalNumber(decimal: rate).stringValue
        return PrivateAIFundingQuote(
            quoteId: "preview-aifund-\(r.target.rawValue)-\(referenceNowUnix)", target: r.target, sourceChainId: r.sourceChainId, destinationChainId: r.target.destinationChainId,
            sourceTokenSymbol: r.sourceTokenSymbol, sourceTokenAddress: r.sourceTokenAddress, sourceAmountDecimal: r.sourceAmountDecimal,
            destinationTokenSymbol: r.target.destinationTokenSymbol, freshEphemeralAddress: eph, destinationDepositAddress: r.destinationDepositAddress,
            addressIndex: 1, isolatedTorCircuitId: "tor-circuit-aifund-\(r.target.rawValue)-\(referenceNowUnix)", routeSummary: summary,
            estimatedAiCreditsUsd: NSDecimalNumber(decimal: credits).stringValue, minReceivedDecimal: NSDecimalNumber(decimal: net * rate * Decimal(string: "0.995")!).stringValue,
            feeDecimal: NSDecimalNumber(decimal: fee).stringValue, chainlinkReferenceRateDecimal: rateText,
            chainlinkOracle: .init(feedAddress: feed, pairLabel: pair, referenceRateDecimal: rateText, updatedAtUnix: referenceNowUnix - 30, heartbeatSeconds: 3600, roundId: "18446744073709561299"),
            expiresAtUnix: referenceNowUnix + 180,
            privacyGuarantees: ["Derives a fresh single-use ephemeral address that is never reused and never linked to your main public wallet.", "Broadcasts and checks status over a dedicated isolated Tor circuit.", "Verifies Chainlink reference pricing, slippage floor, and exact quote SHA-256 before signing."],
            residualRisks: ["The destination deposit amount and timestamp are visible on \(r.target.destinationChainId.displayName).", "Funding immediately after shielding a matching amount can weaken timing unlinkability."])
    }

    func executePrivateAIFunding(_ r: PrivateAIFundingExecuteRequest) async throws -> PrivateAIFundingExecuteResponse {
        .init(quoteId: r.quoteId, exactQuoteSha256: r.exactQuoteSha256, freshEphemeralAddress: r.freshEphemeralAddress, txHash: "0x22223333444455556666777788889999aaaabbbbccccddddeeeeffff22222222", status: .pending, submittedAtUnix: referenceNowUnix)
    }
}
