@testable import CloakAntseed
import Foundation
import Testing

/// Exhaustive /break-ui worst-case fixture verification for Antseed Colony, Network, Use, Serve, and ANTS contracts.
@Suite(.timeLimit(.minutes(1)))
struct AntseedBreakUIFixturesTests {
    @Test func worstCaseAntscanSnapshotDecodesCleanlyAndHandlesEdgeValues() throws {
        let nowMs = Int(Date().timeIntervalSince1970 * 1000)
        let payload: [String: Any] = [
            "status": "live",
            "source": "local-dht",
            "updatedAt": nowMs - 900_000,
            "totals": ["activePeers": 1284, "activeOfferings": 1_000_000, "uniqueServices": 1072, "sellerCount": 1284],
            "sellers": [[
                "address": "0x412282c48584073c5aee6a79945f105a7777e194",
                "peerId": "f04b5ef3da8b3ea1c2ac635c690bf965b12173f6deadbeef12345678",
                "name": "Aleksandra Wiśniewska-Kowalczyk · Benachrichtigungseinstellungen",
                "onChainReputationScore": 99.876,
                "offeringCount": 39,
                "maxConcurrency": 1284,
                "currentLoad": 1283,
                "onChainChannelCount": 10005,
                "region": "eu-west-1",
                "trust": [
                    "score": 84.13,
                    "washFlagged": true,
                    "verification": ["sameCount": 6, "diffCount": 2],
                    "poolStakeAnts": 298625.5,
                    "usageLastEpochUsdcMicros": 3391741095,
                ],
            ]],
            "offerings": [
                [
                    "id": "w-1",
                    "sellerAddress": "0x412282c48584073c5aee6a79945f105a7777e194",
                    "peerId": "f04b5ef3da8b3ea1c2ac635c690bf965b12173f6deadbeef12345678",
                    "sellerName": "Aleksandra Wiśniewska-Kowalczyk · Benachrichtigungseinstellungen",
                    "provider": "northwind-enterprise",
                    "service": "bartholomew.fitzgerald/deepseek-v4.1-flash-benachrichtigungseinstellungen",
                    "serviceDisplayName": "Đặng Thị Ngọc Hân — DeepSeek V4.1 <script>alert(1)</script>",
                    "sellerOnChainReputationScore": 99.876,
                    "categories": (1...13).map { "capability-tag-\($0)-enterprise" },
                    "protocols": ["openai-chat-completions"],
                    "inputUsdPerMillion": 12345.6789,
                    "outputUsdPerMillion": 98765.4321,
                    "cachedInputUsdPerMillion": 1234.5678,
                    "hasPricedUnits": false,
                    "maxConcurrency": 1284,
                    "currentLoad": 1283,
                    "lastSeenAtMs": 1,
                ],
                [
                    "id": "w-2",
                    "sellerAddress": "0x65f21ca284de7be09696e5758e13ae558b9c988c",
                    "peerId": "",
                    "sellerName": "نور الهدى عبد الرحمن · 👩🏽‍💻 Priya",
                    "provider": "openai",
                    "service": "🦊-fox-rtl-model",
                    "serviceDisplayName": "نور الهدى عبد الرحمن · 王秀英 · Ólafur Darri Ólafsson",
                    "categories": ["chat"],
                    "protocols": ["openai-chat-completions"],
                    "inputUsdPerMillion": 0,
                    "outputUsdPerMillion": 0,
                    "cachedInputUsdPerMillion": 0.25,
                    "hasPricedUnits": false,
                    "maxConcurrency": 1,
                    "currentLoad": 0,
                    "lastSeenAtMs": nowMs - 900_000,
                ],
                [
                    "id": "w-3",
                    "sellerAddress": "0x9999999999999999999999999999999999999999",
                    "peerId": "9999999999999999999999999999999999999999",
                    "sellerName": "   ",
                    "provider": "venice-video",
                    "service": "seedance-2.5",
                    "serviceDisplayName": "   ",
                    "categories": ["video"],
                    "protocols": ["openai-chat-completions"],
                    "inputUsdPerMillion": 0.0000004,
                    "outputUsdPerMillion": 0.0000004,
                    "hasPricedUnits": true,
                    "unitPrices": ["video_seconds": ["minUsd": 0.1113, "maxUsd": 0.495]],
                    "maxConcurrency": 0,
                    "currentLoad": -1,
                    "lastSeenAtMs": nowMs + 86_400_000,
                ],
            ],
        ]
        let data = try JSONSerialization.data(withJSONObject: payload)
        let market = try JSONDecoder().decode(AntseedMarket.self, from: data)
        #expect(market.offerings.count == 3)
        #expect(market.sellers.first?.trust?.washFlagged == true)
        #expect(market.offerings[0].categories.count == 13)
        #expect(Antseed.saneEpochDate(ms: market.offerings[0].lastSeenAtMs) == nil)
        #expect(market.offerings[1].route == "🦊-fox-rtl-model")
        #expect(!market.offerings[1].isFree)
        #expect(Antseed.saneEpochDate(ms: market.offerings[2].lastSeenAtMs) == nil)
        #expect(market.offerings[2].unitPrices?["video_seconds"]?.maxUsd == 0.495)
    }

    @Test func worstCaseAntsAndBalanceNilVsZeroEdgeCases() throws {
        let balJSON = #"{"address":"0x71C7656EC7ab88b098defB751B7401B5f6d8976F","walletUSDC":"12345678.901234","depositsAvailable":null,"depositsReserved":"987654.321098"}"#
        let bal = try JSONDecoder().decode(AntseedBalance.self, from: Data(balJSON.utf8))
        #expect(Antseed.hasPositiveDecimal(bal.depositsAvailable) == nil)
        #expect(Antseed.hasPositiveDecimal(bal.walletUSDC) == true)

        let antsJSON = #"{"phase":"active","epoch":{"current":1284,"epochDuration":604800,"secondsToBoundary":-120},"wallet":{"address":"0x71C7656EC7ab88b098defB751B7401B5f6d8976F","ants":"12345678901234567890123456","eth":"1","canTransfer":false},"notices":["<script>alert(1)</script>"],"rewards":{"total":null}}"#
        let ants = try JSONDecoder().decode(AntseedAntsStatus.self, from: Data(antsJSON.utf8))
        #expect(Antseed.hasPositiveUnits(ants.rewards?.total) == nil)
        #expect(Antseed.hasPositiveUnits(ants.wallet?.eth) == true)
        #expect(Antseed.hasPositiveUnits(ants.wallet?.ants) == true)
    }

    @Test func antseedBreakUIJsonFixturesDecodeAllModes() throws {
        struct Fixture: Decodable {
            let market: AntseedMarket
            let commands: [String: String]
            let localModels: [AntseedLocalModel]
        }
        let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("Fixtures/antseed_break_ui.json")
        let data = try Data(contentsOf: url)
        let decoded = try JSONDecoder().decode([String: Fixture].self, from: data)
        for mode in ["Demo", "Empty", "One", "Worst case", "1,000 rows"] {
            let fx = try #require(decoded[mode], "Missing fixture mode \(mode)")
            #expect(fx.commands["buyer identity list --json"] != nil)
            if mode == "1,000 rows" {
                #expect(fx.market.offerings.count == 1000)
            }
        }
        let worst = try #require(decoded["Worst case"])
        #expect(worst.market.sellers.first?.trust?.washFlagged == true)
        #expect(worst.market.offerings.count == 4)
        #expect(worst.market.offerings[0].categories.count == 13)
    }

    @Test func colonyBreakUISizingScrubbingAndWorstCaseContractInvariants() {
        // Dynamic MemoryGovernor lease tiers
        #expect(ColonyMemorySizing.estimatedLeaseBytes(service: "qwen3.5-2b", pin: "", modelName: "") == 4 * 1_073_741_824)
        #expect(ColonyMemorySizing.estimatedLeaseBytes(service: "qwen3.5-9b", pin: "", modelName: "") == 10 * 1_073_741_824)
        #expect(ColonyMemorySizing.estimatedLeaseBytes(service: "qwen3.5-27b", pin: "", modelName: "") == 24 * 1_073_741_824)
        #expect(ColonyMemorySizing.estimatedLeaseBytes(service: "glm-5.3-flash", pin: "", modelName: "") == 120 * 1_073_741_824)
        #expect(ColonyMemorySizing.estimatedLeaseBytes(service: "custom", pin: "", modelName: "", knownWeightBytes: 8 * 1_073_741_824) == 10 * 1_073_741_824)
        #expect(ColonyMemorySizing.formattedGiB(24 * 1_073_741_824) == "24 GiB")

        // Worst-case 32+ offers cap & RAM-fit estimation
        let sha = String(repeating: "f", count: 40)
        var rawPins: [String: String] = [:]
        for i in 0..<40 {
            rawPins["offer-\(i)-benachrichtigungseinstellungen-27b"] = "mlx-community/Model-\(i)-27B@\(sha)"
        }
        let offers = ColonyOffer.offers(from: rawPins)
        #expect(offers.count == ColonyOffer.maxOffers)
        #expect(offers.first?.estimatedMinMemoryGiB == 32)

        // Diagnostics scrubber strips private URLs, sslip.io tokens, wallet addresses, keys, and payout codes
        let dirty = """
        pool=wss://198-51-100-42.sslip.io/secret-token/colony
        invite=MAL1-S-k1-testuser-SECRETKEY123456
        wallet=0x71C7656EC7ab88b098defB751B7401B5f6d8976F
        priv=0xac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80
        link=antseed-link:eyJ2IjoxLCJwb29sIjoiMHgxIn0
        """
        let clean = ColonyEnvironmentDiagnostics.scrubText(dirty)
        #expect(!clean.contains("sslip.io"))
        #expect(!clean.contains("MAL1-"))
        #expect(!clean.contains("0x71C7656EC7ab88b098defB751B7401B5f6d8976F"))
        #expect(!clean.contains("0xac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80"))
        #expect(!clean.contains("antseed-link:eyJ2"))

        // Payout Ethereum address live validator rejects zero/malformed addresses
        #expect(ColonyPlan.isValidEthereumAddress("0x71C7656EC7ab88b098defB751B7401B5f6d8976F"))
        #expect(!ColonyPlan.isValidEthereumAddress("0x0000000000000000000000000000000000000000"))
        #expect(!ColonyPlan.isValidEthereumAddress("0x1234"))
        #expect(!ColonyPlan.isValidEthereumAddress("not-an-address"))
    }
}
