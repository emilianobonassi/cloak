@testable import CloakChat
import Foundation
import Testing

struct CloudModelMetadataTests {
    private let baseNow = Date(timeIntervalSince1970: 1_797_281_700) // 2026-12-14

    @Test func upstreamCreatedTimestampShowsNewForSevenDaysAndExpires() {
        var ledger = CloudModelFreshnessLedger()
        let oldModelDate = baseNow.addingTimeInterval(-30 * 86_400)
        let launchDate = baseNow.addingTimeInterval(-2 * 86_400)

        ledger.observe(
            provider: "venice",
            items: [
                .init(id: "llama-3.3-70b", createdAt: oldModelDate),
                .init(id: "glm-5-3-flash", createdAt: baseNow.addingTimeInterval(-90 * 86_400)),
                .init(id: "deepseek-v4.1-flash-1214", createdAt: launchDate),
            ],
            now: baseNow
        )

        #expect(ledger.badge(provider: "venice", modelID: "llama-3.3-70b", now: baseNow) == nil)
        let badge = ledger.badge(provider: "venice", modelID: "deepseek-v4.1-flash-1214", now: baseNow)
        #expect(badge?.source == .upstreamCreated)
        #expect(badge?.daysAgo == 2)
        #expect(badge?.daysRemaining == 5)
        #expect(badge?.tooltip.contains("2 days ago") == true)
        #expect(badge?.tooltip.contains("5 days") == true)

        // Still active at 6.9 days, gone after 7 days.
        let justBeforeExpiry = launchDate.addingTimeInterval(CloudModelFreshness.badgeWindow - 60)
        #expect(ledger.badge(provider: "venice", modelID: "deepseek-v4.1-flash-1214", now: justBeforeExpiry)?.daysRemaining == 1)
        let afterExpiry = launchDate.addingTimeInterval(CloudModelFreshness.badgeWindow + 60)
        #expect(ledger.badge(provider: "venice", modelID: "deepseek-v4.1-flash-1214", now: afterExpiry) == nil)
    }

    @Test func uniformCatalogTimestampsFallbackToLocalFirstSeenWithoutFlood() {
        var ledger = CloudModelFreshnessLedger()
        // Buggy provider stamps current wall-clock time on every model.
        let uniformItems = (1...5).map { idx in
            CloudModelFreshness.Item(id: "model-\(idx)", createdAt: baseNow.addingTimeInterval(Double(idx)))
        }
        #expect(!CloudModelFreshness.hasReliableUpstreamTimestamps(uniformItems, now: baseNow))

        ledger.observe(provider: "deepinfra", items: uniformItems, now: baseNow)
        for idx in 1...5 {
            #expect(ledger.badge(provider: "deepinfra", modelID: "model-\(idx)", inlineCreatedAt: baseNow, now: baseNow) == nil)
        }

        // Subsequent catalog refresh adds model-6 while still stamping current server time on all models -> ONLY model-6 lights up New for 7 days.
        let dayLater = baseNow.addingTimeInterval(86_400)
        let updated = (1...6).map { idx in
            CloudModelFreshness.Item(id: "model-\(idx)", createdAt: dayLater.addingTimeInterval(Double(idx)))
        }
        ledger.observe(provider: "deepinfra", items: updated, now: dayLater)

        #expect(ledger.badge(provider: "deepinfra", modelID: "model-1", now: dayLater) == nil)
        let badge = ledger.badge(provider: "deepinfra", modelID: "model-6", now: dayLater)
        #expect(badge?.source == .localFirstSeen)
        #expect(badge?.daysRemaining == 7)
        #expect(ledger.badge(provider: "deepinfra", modelID: "model-6", now: dayLater.addingTimeInterval(8 * 86_400)) == nil)
    }

    @Test func emptyFetchDoesNotPrematurelySeedProvider() {
        var ledger = CloudModelFreshnessLedger()
        let changedEmpty = ledger.observe(provider: "pearl", items: [], now: baseNow)
        #expect(!changedEmpty)
        #expect(!ledger.seededProviders.contains("pearl"))

        let changedSeed = ledger.observe(provider: "pearl", items: [.init(id: "existing-model")], now: baseNow)
        #expect(changedSeed)
        #expect(ledger.badge(provider: "pearl", modelID: "existing-model", now: baseNow) == nil)
    }

    @Test func timestampParserHandlesSecondsMillisecondsAndISO8601() {
        let sec = CloudModelFreshness.parseTimestamp(1_797_281_700)
        let ms = CloudModelFreshness.parseTimestamp(1_797_281_700_000)
        let iso = CloudModelFreshness.parseTimestamp("2026-12-14T20:55:00Z")
        let bogus = CloudModelFreshness.parseTimestamp(0)
        let pre2020 = CloudModelFreshness.parseTimestamp(1_200_000_000)

        #expect(sec != nil)
        #expect(ms == sec)
        #expect(iso != nil)
        #expect(bogus == nil)
        #expect(pre2020 == nil)
    }

    @Test func veniceCatalogDecodesCreatedTimestampForNewlyLaunchedModel() async throws {
        let createdUnix = Int64(baseNow.timeIntervalSince1970)
        let body = """
        {"object":"list","data":[
          {"id":"deepseek-v4.1-flash-1214","type":"text","created":\(createdUnix),
           "model_spec":{"name":"DeepSeek V4.1 Flash 1214","privacy":"private","offline":false,
                         "availableContextTokens":131072,"capabilities":{"supportsTeeAttestation":false},
                         "pricing":{"input":{"usd":0.25},"output":{"usd":0.90}}}}
        ]}
        """
        let transport: VeniceTransport = { _ throws(VeniceUnreachable) in
            VeniceResponse(status: 200, headers: [:], body: AsyncThrowingStream { c in
                c.yield(Data(body.utf8))
                c.finish()
            })
        }
        let models = try await Venice.models(transport: transport)
        #expect(models.count == 1)
        #expect(models[0].id == "deepseek-v4.1-flash-1214")
        #expect(models[0].tier == .private)
        #expect(models[0].createdAt == Date(timeIntervalSince1970: Double(createdUnix)))
    }

    @Test func nearSurplusPhalaAndPayModelsDecodeOptionalCreated() throws {
        let ts = Int64(baseNow.timeIntervalSince1970)
        let nearJSON = """
        {"data":[{"id":"deepseek-ai/DeepSeek-V4.1-Flash-1214","owned_by":"nearai","is_ready":true,"created":\(ts),
         "input_modalities":["text"],"output_modalities":["text"],"context_length":131072,
         "pricing":{"input":0.30,"output":1.20}}]}
        """
        let nearModels = NearModel.parseConfidentialTEEModels(from: Data(nearJSON.utf8))
        #expect(nearModels.first?.createdAt == Date(timeIntervalSince1970: Double(ts)))

        let surplusJSON = """
        {"data":[{"id":"deepseek/deepseek-v4.1-flash","name":"DeepSeek V4.1 Flash","created":\(ts),
         "pricing":{"prompt":"0.0000003","completion":"0.0000012"}}]}
        """
        let surplusModels = try Surplus.decodeModels(from: Data(surplusJSON.utf8), discounts: [:])
        #expect(surplusModels.first?.createdAt == Date(timeIntervalSince1970: Double(ts)))

        let phalaJSON = #"{"id":"qwen/qwen3.8-27b","name":"Qwen 3.8 27B","created":1797281700}"#
        let phalaModel = try JSONDecoder().decode(PhalaModel.self, from: Data(phalaJSON.utf8))
        #expect(phalaModel.createdAt == Date(timeIntervalSince1970: 1_797_281_700))

        let payJSON = #"{"id":"deepseek/deepseek-v4.1-flash","oaRequestLimitMicroUsd":100000,"created":1797281700}"#
        let payModel = try JSONDecoder().decode(PayModel.self, from: Data(payJSON.utf8))
        #expect(payModel.createdAt == Date(timeIntervalSince1970: 1_797_281_700))
    }

    @Test func canonicalModelMatchingSeparatesVariantsAndMatchesEquivalentSlugs() {
        #expect(
            CloudModelCanonicalizer.canonicalKey(for: "meta-llama/Llama-3.3-70B-Instruct")
                == CloudModelCanonicalizer.canonicalKey(for: "llama-3.3-70b")
        )
        #expect(
            CloudModelCanonicalizer.canonicalKey(for: "Meta-Llama-3-3-70B-Instruct")
                == CloudModelCanonicalizer.canonicalKey(for: "llama-3.3-70b")
        )
        #expect(
            CloudModelCanonicalizer.canonicalKey(for: "e2ee-glm-5-3-flash")
                == CloudModelCanonicalizer.canonicalKey(for: "z-ai/glm-5.3-flash")
        )
        #expect(
            CloudModelCanonicalizer.familyKey(for: "deepseek-v4.1-flash-1214")
                == CloudModelCanonicalizer.familyKey(for: "deepseek-ai/DeepSeek-V4.1-Flash-1017")
        )
        // Distinct sizes, versions, and uncensored/abliterated variants MUST NOT collide.
        #expect(
            CloudModelCanonicalizer.canonicalKey(for: "llama-3.3-70b")
                != CloudModelCanonicalizer.canonicalKey(for: "llama-3.1-8b")
        )
        #expect(
            CloudModelCanonicalizer.canonicalKey(for: "deepseek-ai/DeepSeek-V4.1-Flash-1017")
                != CloudModelCanonicalizer.canonicalKey(for: "deepseek-ai/DeepSeek-V4.1-Flash-1017-abliterated")
        )
        #expect(
            CloudModelCanonicalizer.familyKey(for: "deepseek-v4.1-flash-1214")
                != CloudModelCanonicalizer.familyKey(for: "deepseek/deepseek-v3.2")
        )
    }

    @Test func privacyBadgeAndFirstSelectServingOptionsExposeCostLatencyAndSecurityTooltips() {
        let nearCandidate = CloudPrivateRouteMatch(
            providerID: "near",
            providerTitle: "NEAR AI",
            modelID: "deepseek-ai/DeepSeek-V4.1-Flash-1017",
            modelName: "DeepSeek V4.1 Flash",
            strength: .verifiedTEE,
            guaranteeLabel: "Verified TEE",
            priceSummary: "$0.30 / $1.20 per 1M",
            isConfigured: true
        )
        let veniceCandidate = CloudPrivateRouteMatch(
            providerID: "venice",
            providerTitle: "Venice",
            modelID: "deepseek-v4.1-flash-1214",
            modelName: "DeepSeek V4.1 Flash 1214",
            strength: .zeroRetentionContract,
            guaranteeLabel: "Venice Private · zero-retention",
            priceSummary: "$0.25 / $0.90 per 1M",
            isConfigured: true
        )

        // 1. Standard provider (DeepInfra) matched to private routes shows "Can serve privately" + chooser options.
        let matches = CloudModelServingPlanner.findPrivateMatches(
            for: "deepseek-ai/DeepSeek-V4.1-Flash-1214",
            excludingProviderID: "deepInfra",
            candidates: [nearCandidate, veniceCandidate]
        )
        #expect(matches.count == 2)
        #expect(matches[0].providerID == "venice") // Exact 1214 match ranked first.

        let deepInfraCtx = CloudModelServingPlanner.Context(
            providerID: "deepInfra",
            providerTitle: "DeepInfra",
            modelID: "deepseek-ai/DeepSeek-V4.1-Flash-1214",
            modelName: "DeepSeek V4.1 Flash 1214",
            priceSummary: "$0.20 / $0.80 per 1M",
            privateMatches: matches
        )
        let deepInfraBadge = CloudModelServingPlanner.privacyBadge(for: deepInfraCtx)
        #expect(deepInfraBadge?.isCurrentlyPrivate == false)
        #expect(deepInfraBadge?.label == "Can serve privately")

        let deepInfraOptions = CloudModelServingPlanner.servingOptions(for: deepInfraCtx)
        #expect(deepInfraOptions.count == 3)
        #expect(deepInfraOptions[0].isPrivate)
        #expect(deepInfraOptions[0].isRecommended)
        #expect(deepInfraOptions[2].action == .keepModel())
        for opt in deepInfraOptions {
            #expect(!opt.costTooltip.isEmpty)
            #expect(!opt.latencyTooltip.isEmpty)
            #expect(!opt.securityTooltip.isEmpty)
        }

        // 2. Venice Private model shows "Private" + Tor vs Direct + Verified TEE upgrade option.
        let veniceCtx = CloudModelServingPlanner.Context(
            providerID: "venice",
            providerTitle: "Venice",
            modelID: "deepseek-v4.1-flash-1214",
            modelName: "DeepSeek V4.1 Flash 1214",
            priceSummary: "$0.25 / $0.90 per 1M",
            veniceTier: .private,
            torEnabled: true,
            privateMatches: [nearCandidate]
        )
        let veniceBadge = CloudModelServingPlanner.privacyBadge(for: veniceCtx)
        #expect(veniceBadge?.isCurrentlyPrivate == true)
        #expect(veniceBadge?.label == "Private")

        let veniceOptions = CloudModelServingPlanner.servingOptions(for: veniceCtx)
        #expect(veniceOptions.count == 3)
        #expect(veniceOptions[0].action == .keepModel(torEnabled: true))
        #expect(veniceOptions[1].action == .keepModel(torEnabled: false))
        #expect(veniceOptions[2].action == .switchProvider(providerID: "near", modelID: "deepseek-ai/DeepSeek-V4.1-Flash-1017", modelName: "DeepSeek V4.1 Flash"))

        // 3. OpenRouter offers ZDR vs Standard with honest tooltips.
        let orCtx = CloudModelServingPlanner.Context(
            providerID: "openRouter",
            providerTitle: "OpenRouter",
            modelID: "anthropic/claude-sonnet-4",
            modelName: "Claude Sonnet 4",
            priceSummary: "$3.00 / $15.00 per 1M",
            zdrEnabled: false
        )
        #expect(CloudModelServingPlanner.privacyBadge(for: orCtx)?.label == "Can serve privately")
        let orOptions = CloudModelServingPlanner.servingOptions(for: orCtx)
        #expect(orOptions.count == 2)
        #expect(orOptions[0].action == .keepModel(zdrEnabled: true))
        #expect(orOptions[1].action == .keepModel(zdrEnabled: false))
    }

    @Test func nonStreamingProvidersAndPhalaPlaintextAndSharedTorWarningsAreHonest() {
        // Non-streaming TEE/attested providers must NEVER claim streaming; Phala must NOT claim GPU-enclave E2EE.
        for providerID in ["near", "phala", "orbioIncognito"] {
            let ctx = CloudModelServingPlanner.Context(
                providerID: providerID,
                providerTitle: providerID,
                modelID: "qwen/qwen3.8-27b",
                modelName: "Qwen 3.8 27B",
                torEnabled: true
            )
            let badge = CloudModelServingPlanner.privacyBadge(for: ctx)!
            #expect(badge.tooltip.lowercased().contains("non-streaming"))
            let opts = CloudModelServingPlanner.servingOptions(for: ctx)
            #expect(opts.count == 2)
            for opt in opts {
                #expect(!opt.latencyTooltip.lowercased().contains("responsive streaming"))
                #expect(opt.latencyTooltip.lowercased().contains("non-streaming"))
            }
            if providerID == "phala" {
                #expect(badge.tooltip.lowercased().contains("plaintext"))
                #expect(opts.allSatisfy { $0.securityTooltip.lowercased().contains("plaintext") })
                #expect(opts[1].disablesSharedTor)
                #expect(opts[1].scopeNote?.lowercased().contains("shared cloud tor") == true)
            }
        }

        // Direct options on Venice and OpenGradient Private must explicitly warn that shared cloud Tor is turned off.
        for providerID in ["venice", "openGradientPrivate"] {
            let ctx = CloudModelServingPlanner.Context(
                providerID: providerID,
                providerTitle: providerID,
                modelID: "deepseek-v4.1-flash-1214",
                modelName: "DeepSeek V4.1 Flash 1214",
                veniceTier: providerID == "venice" ? .private : nil,
                torEnabled: true
            )
            let opts = CloudModelServingPlanner.servingOptions(for: ctx)
            let directOpt = opts.first { $0.action == .keepModel(torEnabled: false) }
            #expect(directOpt?.disablesSharedTor == true)
            #expect(directOpt?.scopeNote?.lowercased().contains("shared cloud tor") == true)
        }
    }
}
