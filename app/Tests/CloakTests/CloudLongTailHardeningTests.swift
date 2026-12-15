import CloakChat
import CloakControl
import CloakDoor
import CloakFFI
import Foundation
import Testing

@Suite("Cloud Long-Tail Hardening (DeepInfra, AkashML, Prime, Chutes, Engy)")
struct CloudLongTailHardeningTests {
    private static let auditedRoutes: [(route: Door.MacRoute, ffiRoute: String, providerID: String, origin: String)] = [
        (.deepInfra, "deepInfra", "deepinfra", "https://api.deepinfra.com/v1/openai"),
        (.akashMl, "akashMl", "akashml", "https://api.akashml.com/v1"),
        (.primeInference, "primeInference", "prime_inference", "https://api.pinference.ai/api/v1"),
        (.chutes, "chutes", "chutes", "https://llm.chutes.ai/v1"),
        (.engy, "engy", "engy", "https://api.engy.ai/v1"),
    ]

    @Test("CloakDoor.Failure exposes plain human errorDescription and accurate pre-charge classification")
    func failureLocalizedErrorAndPreChargeCodes() {
        let samples: [(Int, String, String, Bool)] = [
            (401, "provider_unauthorized", "deepinfra rejected your API key.", true),
            (402, "insufficient_funds", "akashml account has insufficient balance.", true),
            (403, "offline_session_enforced", "Cloud routes are disabled while Offline Session is enabled.", true),
            (404, "model_not_found", "prime_inference does not serve the requested model.", true),
            (422, "invalid_request", "Invalid chat payload.", true),
            (429, "rate_limited", "engy rate limit exceeded.", true),
            (501, "chutes_e2ee_not_configured", "Chutes Attested E2EE requires an attested session.", true),
            (502, "redirect_refused", "DeepInfra returned an HTTP 302 redirect, which Cloak blocks automatically.", true),
            (503, "engy_no_eligible_worker", "Engy has no eligible worker matching your ZDR/region constraints.", true),
            (503, "provider_connect_failed", "Couldn't reach AkashML. Check your connection and try again.", true),
            (401, "keychain_error", "Could not read Prime Inference API key from macOS Keychain.", true),
            (500, "provider_upstream_error", "deepinfra returned HTTP 500.", false),
            (502, "provider_failed", "Upstream dropped mid-response.", false),
            (504, "provider_timed_out", "Engy timed out or dropped the connection before answering.", false),
        ]
        for (status, code, msg, expectedPreCharge) in samples {
            let err = CloakDoor.Failure(status, code, msg)
            #expect(err.localizedDescription == msg)
            #expect(!err.localizedDescription.contains("CloakDoor.Failure error"))
            #expect(Door.isDefinitePreChargeFailure(err) == expectedPreCharge)
        }
    }

    @Test("LocalOnly and AnonCloud security profiles block all 5 long-tail providers")
    func securityProfilesHardBlockAllFiveProviders() {
        for item in Self.auditedRoutes {
            #expect(item.route.isCloud)
            #expect(item.route.isCompatCloud)
            #expect(!SecurityProfile.localOnly.allowsTokenInference)
            #expect(!SecurityProfile.anonCloud.allowsTokenInference)
            #expect(SecurityProfile.privateCloud.allowsTokenInference)
            let localMsg = SecurityProfile.localOnly.refusalMessage(for: item.route.providerName)
            let anonMsg = SecurityProfile.anonCloud.refusalMessage(for: item.route.providerName)
            #expect(localMsg.contains(item.route.providerName))
            #expect(anonMsg.contains(item.route.providerName))
        }
    }

    @Test("FFI compat_prepare_request & compat_postprocess enforce redirects, 401/402/429/500/501/503, and provider rules")
    func ffiCompatHooksAcrossAllFiveProviders() throws {
        struct PrepReq: Encodable {
            let route, suffix, method, securityProfile: String
            let primeTeamId: String?
            let primeShowGatewayModels, engyRequireZdr, engyRequestToploc, chutesE2eeEnabled: Bool
            let engyAllowedRegions: [String]
            let body: CloakFFIRawValue?
        }
        struct PrepRes: Decodable { let url: String; let headers: [String: String] }
        struct PostReq: Encodable {
            let route, securityProfile, bodyBase64: String
            let status: Int
            let isModels, primeShowGatewayModels, engyRequireZdr, engyRequestToploc, chutesE2eeEnabled: Bool
            let headers: [String: String]
        }
        struct PostRes: Decodable { let bodyBase64: String }

        // 1. All 5 providers pin their compiled origin and reject HTTP 302 redirects fail-closed.
        for item in Self.auditedRoutes {
            let prep: PrepRes = try CloakFFI.invoke(
                "providers.compat_prepare_request",
                params: PrepReq(
                    route: item.ffiRoute, suffix: "/models", method: "GET", securityProfile: "privateCloud",
                    primeTeamId: item.ffiRoute == "primeInference" ? "team-alpha" : nil,
                    primeShowGatewayModels: false, engyRequireZdr: true, engyRequestToploc: true,
                    chutesE2eeEnabled: false, engyAllowedRegions: ["eu"], body: nil
                )
            )
            #expect(prep.url == "\(item.origin)/models")
            if item.ffiRoute == "primeInference" {
                #expect(prep.headers["x-prime-team-id"] == "team-alpha")
            }

            // HTTP 302 redirect must fail closed as redirect_refused on every provider.
            do {
                let _: PostRes = try CloakFFI.invoke(
                    "providers.compat_postprocess",
                    params: PostReq(
                        route: item.ffiRoute, securityProfile: "privateCloud", bodyBase64: "",
                        status: 302, isModels: false, primeShowGatewayModels: true,
                        engyRequireZdr: true, engyRequestToploc: false, chutesE2eeEnabled: false,
                        headers: ["location": "https://evil.example/steal"]
                    )
                )
                Issue.record("Expected HTTP 302 redirect refusal for \(item.ffiRoute)")
            } catch let err as CloakFFIError {
                #expect(err.code == "redirect_refused")
            }

            // HTTP 401/402/429/500 map to distinct structured error codes.
            for (httpStatus, expectedCode) in [(401, "provider_unauthorized"), (402, "insufficient_funds"), (429, "rate_limited"), (500, "provider_upstream_error")] {
                do {
                    let body = Data(#"{"error":{"message":"upstream failure"}}"#.utf8).base64EncodedString()
                    let _: PostRes = try CloakFFI.invoke(
                        "providers.compat_postprocess",
                        params: PostReq(
                            route: item.ffiRoute, securityProfile: "privateCloud", bodyBase64: body,
                            status: httpStatus, isModels: false, primeShowGatewayModels: true,
                            engyRequireZdr: true, engyRequestToploc: false, chutesE2eeEnabled: false,
                            headers: [:]
                        )
                    )
                    Issue.record("Expected HTTP \(httpStatus) failure for \(item.ffiRoute)")
                } catch let err as CloakFFIError {
                    #expect(err.code == expectedCode)
                }
            }
        }

        // 2. Chutes E2EE enabled fails closed on POST /chat/completions with chutes_e2ee_not_configured.
        do {
            let _: PrepRes = try CloakFFI.invoke(
                "providers.compat_prepare_request",
                params: PrepReq(
                    route: "chutes", suffix: "/chat/completions", method: "POST", securityProfile: "privateCloud",
                    primeTeamId: nil, primeShowGatewayModels: true, engyRequireZdr: false,
                    engyRequestToploc: false, chutesE2eeEnabled: true, engyAllowedRegions: [],
                    body: CloakFFIRawValue(#"{"model":"deepseek-ai/DeepSeek-V3-0324","messages":[{"role":"user","content":"hi"}]}"#)
                )
            )
            Issue.record("Expected Chutes E2EE POST to fail closed")
        } catch let err as CloakFFIError {
            #expect(err.code == "chutes_e2ee_not_configured")
        }

        // 3. DeepInfra tags third-party routed models honestly while keeping direct models untouched.
        let deepInfraModels = Data(#"{"object":"list","data":[{"id":"deepseek-ai/DeepSeek-V3","owned_by":"deepinfra"},{"id":"openai/gpt-5","owned_by":"openai"}]}"#.utf8).base64EncodedString()
        let diRes: PostRes = try CloakFFI.invoke(
            "providers.compat_postprocess",
            params: PostReq(
                route: "deepInfra", securityProfile: "privateCloud", bodyBase64: deepInfraModels,
                status: 200, isModels: true, primeShowGatewayModels: true,
                engyRequireZdr: false, engyRequestToploc: false, chutesE2eeEnabled: false,
                headers: [:]
            )
        )
        let diJSON = try #require(Data(base64Encoded: diRes.bodyBase64))
        let diObj = try #require(try JSONSerialization.jsonObject(with: diJSON) as? [String: Any])
        let diList = try #require(diObj["data"] as? [[String: Any]])
        #expect(diList.count == 2)
        #expect(diList[0]["thirdPartyRouted"] == nil)
        #expect((diList[1]["thirdPartyRouted"] as? Bool) == true)
        #expect((diList[1]["hostBadge"] as? String)?.contains("Third-party") == true)

        // 4. Engy TOPLOC proof extraction returns proofReceivedUnverified only for valid proofs, never for empty/false/malformed values.
        let validEngyRaw = try CloakFFI.invokeRawJSONData(
            "providers.compat_postprocess",
            params: PostReq(
                route: "engy", securityProfile: "privateCloud", bodyBase64: Data("{}".utf8).base64EncodedString(),
                status: 200, isModels: false, primeShowGatewayModels: true,
                engyRequireZdr: true, engyRequestToploc: true, chutesE2eeEnabled: false,
                headers: ["x-engy-toploc-proof": "0xabc123proof"]
            )
        )
        let validRoot = try #require(try JSONSerialization.jsonObject(with: validEngyRaw) as? [String: Any])
        let validEv = try #require(validRoot["evidenceStatus"] as? [String: Any])
        #expect((validEv["status"] as? String) == "proofReceivedUnverified")
        #expect((validEv["kind"] as? String) == "toploc")
        #expect((validEv["note"] as? String)?.contains("rerunning the model") == true)
        let parsedNote = try #require(CloudRequestInspector.parseCompatEvidenceNote(from: validEngyRaw))
        #expect(parsedNote.contains("TOPLOC proof received (not locally verified)"))
        #expect(parsedNote.contains("rerunning the model"))

        for bogusHeader in ["", "   ", "false", "null", "none", "0", "bad\u{0007}ctrl"] {
            let bogusRaw = try CloakFFI.invokeRawJSONData(
                "providers.compat_postprocess",
                params: PostReq(
                    route: "engy", securityProfile: "privateCloud",
                    bodyBase64: Data(#"{"toploc_proof":false}"#.utf8).base64EncodedString(),
                    status: 200, isModels: false, primeShowGatewayModels: true,
                    engyRequireZdr: true, engyRequestToploc: true, chutesE2eeEnabled: false,
                    headers: ["x-engy-toploc-proof": bogusHeader]
                )
            )
            let bogusRoot = try #require(try JSONSerialization.jsonObject(with: bogusRaw) as? [String: Any])
            let bogusEv = try #require(bogusRoot["evidenceStatus"] as? [String: Any])
            #expect((bogusEv["status"] as? String) == "none")
            #expect(CloudRequestInspector.parseCompatEvidenceNote(from: bogusRaw) == nil)
        }
    }

    @Test("Pre-send Privacy Shield masks PII and blocks leaked secrets before cloud dispatch")
    func privacyShieldMasksPIIAndBlocksSecrets() {
        let turnID = UUID()
        let piiConv = Conversation(turns: [
            Turn(id: turnID, original: "Email bartholomew.fitzgerald@northwind-industries-holdings.example.com about Project Helios.", reworded: nil)
        ])
        var map = RedactionMap()
        let policy = PrivacyShieldPolicy(blockSecrets: true, maskEntities: true, neuralPII: false, privateTerms: ["Project Helios"])
        let piiOutcome = ChatPrivacyProtector.prepareOutbound(piiConv, targetTurn: turnID, map: &map, policy: policy)
        guard case .ready(let wire, let count, _) = piiOutcome else {
            Issue.record("Expected PII masking ready outcome")
            return
        }
        #expect(count >= 2)
        let sentText = wire.turns[0].sent
        #expect(!sentText.contains("bartholomew.fitzgerald@northwind-industries-holdings.example.com"))
        #expect(!sentText.contains("Project Helios"))

        let secretTurnID = UUID()
        let secretConv = Conversation(turns: [
            Turn(id: secretTurnID, original: "Use key sk-proj-abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGH to call DeepInfra.", reworded: nil)
        ])
        var secretMap = RedactionMap()
        let secretOutcome = ChatPrivacyProtector.prepareOutbound(secretConv, targetTurn: secretTurnID, map: &secretMap, policy: policy)
        if case .blockedSecrets(let kinds) = secretOutcome {
            #expect(!kinds.isEmpty)
        } else {
            Issue.record("Expected leaked secret to be blocked pre-send")
        }
    }

    @Test("Engy TOPLOC receipt note exports honestly without claiming local verification and detects tampering")
    func engyProofReceiptBundleHonestyAndTamperDetection() throws {
        let now = Date(timeIntervalSince1970: 1_765_000_000)
        let prepared = PreparedCloudRequest(
            conversationID: UUID(), turnID: UUID(),
            providerName: "Engy", modelName: "meta-llama/Llama-3.3-70B-Instruct",
            destination: "Engy · Llama-3.3-70B-Instruct", transport: "Direct HTTPS · Engy",
            outgoingText: "Summarize [TERM_1].",
            wireMessages: [CloudWireMessage(index: 0, role: "user", content: "Summarize [TERM_1].")],
            replacements: [CloudRequestReplacement(alias: "[TERM_1]", original: "Project Helios", kind: "TERM")],
            replacementCount: 1,
            includedContext: CloudIncludedContext(priorTurnCount: 0),
            spending: CloudSpendingSummary(method: "Engy (SN53) · API Key", detail: "ZDR & TOPLOC toggles"),
            rewrittenLocally: false, restoresInReply: true
        )
        let proofNote = "TOPLOC proof received (not locally verified) — Verifying TOPLOC requires rerunning the model on suitable hardware."
        let receipt = SentCloudReceipt(from: prepared, sentAt: now, providerEvidenceNote: proofNote)
        let bundle = CloudReceiptBundleExporter.makeBundle(
            receipts: [receipt],
            build: CloudReceiptBundle.BuildPosture(release: "0.11.0-1188", securityProfile: "All modes"),
            exportedAt: now
        )
        let entry = try #require(bundle.entries.first)
        #expect(entry.providerEvidenceNote == proofNote)
        // TOPLOC is NOT locally verified — verifiedExecutionScope MUST remain nil.
        #expect(entry.observationBounds?.verifiedExecutionScope == nil)

        let json = try CloudReceiptBundleExporter.encodeJSON(bundle)
        let verified = try CloudReceiptBundleExporter.decodeAndVerify(data: json)
        #expect(verified.isValid)

        let tamperedStr = String(decoding: json, as: UTF8.self).replacingOccurrences(of: "not locally verified", with: "locally verified")
        let tampered = try CloudReceiptBundleExporter.decodeAndVerify(data: Data(tamperedStr.utf8))
        #expect(!tampered.digestMatches)
    }

    @Test("CloudSpendAnalytics filters all 5 long-tail providers and handles /break-ui worst-case strings safely")
    func spendAnalyticsFiltersAndBreakUIWorstCases() throws {
        let filters: [(CloudSpendAnalytics.ProviderFilter, String, String)] = [
            (.primeInference, "prime_inference", "Prime"),
            (.engy, "engy", "Engy"),
            (.deepInfra, "deepinfra", "DeepInfra"),
            (.akashMl, "akashml", "AkashML"),
            (.chutes, "chutes", "Chutes"),
        ]
        for (filter, id, expectedTitle) in filters {
            #expect(filter.matches(providerID: id))
            #expect(!filter.matches(providerID: "venice"))
            #expect(filter.title == expectedTitle)
            #expect(CloudSpendAnalytics.displayName(for: id) == expectedTitle)
        }

        // /break-ui worst-case strings: Polish diacritics, unbreakable email, formula-injection service name, 1-char name, zero/one counts.
        let now = Date(timeIntervalSince1970: 1_765_000_000)
        var conv = Conversation(turns: [
            Turn(
                original: "Aleksandra Wiśniewska-Kowalczyk · bartholomew.fitzgerald@northwind-industries-holdings.example.com · Jo",
                reworded: nil,
                answer: "Done",
                cloudUsage: CloudUsageReceipt.forProviderCompletion(
                    rail: "DeepInfra · Direct API Key",
                    promptTokens: 12_345,
                    answerTokens: 6_789,
                    inputPerMillionUSD: 0.30,
                    outputPerMillionUSD: 0.90
                ),
                answeredAt: now
            )
        ])
        conv.token = true
        conv.tokenProvider = "deepInfra"

        let summary = CloudSpendAnalytics.summarize(conversations: [conv], spendReceipts: [], timeframe: .allTime, provider: .deepInfra, now: now)
        #expect(summary.totalRequests == 1)
        #expect(summary.providerBreakdowns.count == 1)
        #expect(summary.providerBreakdowns[0].id == "deepinfra")
        #expect(summary.providerBreakdowns[0].providerName == "DeepInfra")

        let csv = CloudSpendAnalytics.exportCSV(summary: summary)
        #expect(csv.contains("DeepInfra"))
        #expect(!csv.contains("Aleksandra"))
        #expect(!csv.contains("northwind-industries"))

        // Formula-injection neutralization on adversarial provider/note labels.
        #expect(CloudSpendAnalytics.escapeCSVFieldFallback("=HYPERLINK(\"http://evil\",\"click\")").hasPrefix("\"'="))
        #expect(CloudSpendAnalytics.escapeCSVFieldFallback("@SUM(1+1)*cmd|' /C calc'!A0").hasPrefix("\"'@"))
    }
}
