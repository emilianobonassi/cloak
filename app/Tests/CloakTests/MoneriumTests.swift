import CloakChat
import Foundation
import Testing

@Suite("Monerium Core Policy, IBAN, Amount, Token & DTO Parity")
struct MoneriumTests {
    @Test("Policy evaluator enforces Offline, LocalOnly, AnonCloud, Tor, and Production gate")
    func policyEvaluatorMatrix() {
        #expect(
            MoneriumPolicyEvaluator.decide(
                profile: .privateCloud,
                offlineSessionEnforced: true,
                preferTor: false,
                torAvailable: false,
                environment: .sandbox,
                productionOptedIn: false,
                isConsequentialWrite: false
            ) == .blockedOffline
        )
        #expect(
            MoneriumPolicyEvaluator.decide(
                profile: .localOnly,
                offlineSessionEnforced: false,
                preferTor: false,
                torAvailable: false,
                environment: .sandbox,
                productionOptedIn: false,
                isConsequentialWrite: false
            ) == .blockedLocalOnly
        )
        #expect(
            MoneriumPolicyEvaluator.decide(
                profile: .anonCloud,
                offlineSessionEnforced: false,
                preferTor: true,
                torAvailable: true,
                environment: .sandbox,
                productionOptedIn: false,
                isConsequentialWrite: false
            ) == .blockedAnonKycLinked
        )
        #expect(
            MoneriumPolicyEvaluator.decide(
                profile: .privateCloud,
                offlineSessionEnforced: false,
                preferTor: true,
                torAvailable: false,
                environment: .sandbox,
                productionOptedIn: false,
                isConsequentialWrite: false
            ) == .blockedTorUnavailable
        )
        #expect(
            MoneriumPolicyEvaluator.decide(
                profile: .privateCloud,
                offlineSessionEnforced: false,
                preferTor: true,
                torAvailable: true,
                environment: .sandbox,
                productionOptedIn: false,
                isConsequentialWrite: true
            ) == .allowedTor
        )
        #expect(
            MoneriumPolicyEvaluator.decide(
                profile: .privateCloud,
                offlineSessionEnforced: false,
                preferTor: false,
                torAvailable: false,
                environment: .production,
                productionOptedIn: false,
                isConsequentialWrite: true
            ) == .blockedProductionOptInRequired
        )
        #expect(
            MoneriumPolicyEvaluator.decide(
                profile: .privateCloud,
                offlineSessionEnforced: false,
                preferTor: false,
                torAvailable: false,
                environment: .production,
                productionOptedIn: true,
                isConsequentialWrite: true
            ) == .allowedDirect
        )
    }

    @Test("ISO 13616 IBAN MOD-97 validator normalizes valid IBANs and rejects bad checksums")
    func ibanValidation() {
        #expect(
            MoneriumIbanValidator.validate("de89 3704-0044 0532 0130 00")
                == "DE89370400440532013000"
        )
        #expect(
            MoneriumIbanValidator.validate("IS14 0159 2600 7654 5510 7303 39")
                == "IS140159260076545510730339"
        )
        #expect(MoneriumIbanValidator.validate("DE89370400440532013001") == nil)
        #expect(MoneriumIbanValidator.validate("DE89370400440532") == nil)
        #expect(MoneriumIbanValidator.validate("123456789012345") == nil)
        #expect(
            MoneriumIbanValidator.formatGrouped("DE89370400440532013000")
                == "DE89 3704 0044 0532 0130 00"
        )
    }

    @Test("EUR amount parser uses exact integer cents with zero float drift")
    func amountParser() {
        #expect(MoneriumAmountParser.parseEurToCents("125.50") == 12_550)
        #expect(MoneriumAmountParser.parseEurToCents("€0.01") == 1)
        #expect(MoneriumAmountParser.parseEurToCents("42.5") == 4_250)
        #expect(MoneriumAmountParser.parseEurToCents("1000") == 100_000)
        #expect(MoneriumAmountParser.parseEurToCents("0") == nil)
        #expect(MoneriumAmountParser.parseEurToCents("0.00") == nil)
        #expect(MoneriumAmountParser.parseEurToCents("-10.00") == nil)
        #expect(MoneriumAmountParser.parseEurToCents("1.234") == nil)
        #expect(MoneriumAmountParser.parseEurToCents("99999999999999999999999") == nil)
        #expect(MoneriumAmountParser.formatCents(250_005) == "€2,500.05")
        #expect(MoneriumAmountParser.formatCents(0) == "€0.00")
    }

    @Test("Monotonic (generation, revision) session token invalidates stale async completions")
    func sessionTokenMonotonicity() {
        var token = MoneriumSessionToken()
        let first = token.bumpRevision()
        #expect(token.matches(first))
        let second = token.bumpRevision()
        #expect(!token.matches(first))
        #expect(token.matches(second))
        #expect(token.matchesGeneration(first))
        let nextGen = token.bumpGeneration()
        #expect(nextGen.generation == 2)
        #expect(nextGen.revision == 0)
        #expect(!token.matchesGeneration(first))
        #expect(token.matches(nextGen))
    }

    @Test("Chain metadata pins official EURe v2 mainnet contract addresses and sandbox defaults")
    func chainMetadata() {
        #expect(MoneriumEnvironment.sandbox.apiBaseURLString == "https://api.monerium.dev")
        #expect(MoneriumEnvironment.production.apiBaseURLString == "https://api.monerium.app")
        #expect(
            MoneriumChain.gnosis.eureContractAddress(for: .production)
                == "0x420CA0f9B9b604cE0fd9C18EF134C705e5Fa3430"
        )
        #expect(
            MoneriumChain.base.eureContractAddress(for: .production)
                == "0xbf6e2966A9C3D99C9E4D069E04f7Bdb9C8aa762C"
        )
        #expect(
            MoneriumChain.ethereum.eureContractAddress(for: .production)
                == "0x39b8B6385416f4cA36a20319F70D28621895279D"
        )
        #expect(
            MoneriumChain.polygon.eureContractAddress(for: .production)
                == "0xE0aEa583266584DafBB3f9C3211d5588c73fEa8d"
        )
        #expect(MoneriumChain.gnosis.eureContractAddress(for: .sandbox) == nil)
        #expect(MoneriumChain.base.chainID(for: .production) == 8_453)
        #expect(MoneriumChain.base.chainID(for: .sandbox) == 84_532)
    }

    @Test("MoneriumStatusDTO decodes Rust FFI camelCase payload cleanly")
    func statusDtoDecoding() throws {
        let json = """
        {
          "environment": "sandbox",
          "apiBase": "https://api.monerium.dev",
          "apiVersionHeader": "application/vnd.monerium.api-v2+json",
          "egress": {
            "allowed": true,
            "useTor": true,
            "environment": "sandbox",
            "productionOptInRequired": false,
            "code": "allowed_tor",
            "reason": null,
            "privacyNotice": "Monerium links a KYC-verified SEPA IBAN."
          },
          "session": {
            "environment": "sandbox",
            "connected": true,
            "hasPendingOauth": false,
            "clientId": "cloak-monerium-desktop",
            "expiresAtUnix": 1900000000,
            "userId": "usr_1",
            "email": "alice@example.com",
            "name": "Alice",
            "defaultProfile": "prof_1",
            "profileState": "approved"
          },
          "journal": {
            "schemaVersion": 1,
            "ibans": [],
            "balances": [],
            "orders": [],
            "intents": [],
            "drafts": [],
            "knownIbans": [],
            "lastSyncedAt": null
          },
          "dailySpend": {
            "environment": "sandbox",
            "utcDay": "2026-12-16",
            "usedCents": 12550,
            "limitCents": 500000,
            "remainingCents": 487450,
            "usedFormatted": "€125.50",
            "limitFormatted": "€5,000.00",
            "remainingFormatted": "€4,874.50"
          },
          "supportedChains": [
            {
              "chain": "gnosis",
              "wireChain": "chiado",
              "displayName": "Gnosis",
              "chainId": 10200,
              "eureContract": null
            }
          ]
        }
        """
        let decoded = try JSONDecoder().decode(
            MoneriumStatusDTO.self,
            from: Data(json.utf8)
        )
        #expect(decoded.environment == "sandbox")
        #expect(decoded.apiVersionHeader == "application/vnd.monerium.api-v2+json")
        #expect(decoded.egress.useTor)
        #expect(decoded.session.connected)
        #expect(decoded.dailySpend.remainingCents == 487_450)
        #expect(decoded.supportedChains.count == 1)
    }
}
