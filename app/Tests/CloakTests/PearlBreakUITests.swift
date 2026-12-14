@testable import CloakChat
@testable import CloakControl
@testable import CloakDoor
import CloakFFI
import Foundation
import Synchronization
import Testing

@Suite("Pearl Inference Integration, State-Machine Fixes & /break-ui Verification")
struct PearlBreakUITests {
    @Test("SM-05: Door.safeMicroUSD saturates safely on Inf, NaN, negative, and huge values without trapping")
    func doorSafeMicroUSDNoTrap() {
        #expect(Door.safeMicroUSD(tokens: 4_096, ratePerMillion: .infinity) == 0)
        #expect(Door.safeMicroUSD(tokens: 4_096, ratePerMillion: .nan) == 0)
        #expect(Door.safeMicroUSD(tokens: 4_096, ratePerMillion: -10.0) == 0)
        #expect(Door.safeMicroUSD(tokens: 0, ratePerMillion: 15.0) == 0)
        #expect(Door.safeMicroUSD(tokens: 4_096, ratePerMillion: 1e308) == UInt64.max)
        #expect(Door.safeMicroUSD(tokens: 1_000, ratePerMillion: 15.0) == 15_000)
    }

    @Test("SM-06: All Pearl pre-charge error codes release reservations instead of charging ambiguous")
    func pearlPreChargeErrorCodes() {
        let preChargeCodes = [
            "pearl_profile_blocked", "pearl_not_configured", "pearl_residency_mismatch",
            "pearl_redirect_refused", "pearl_unauthorized", "pearl_credit_exhausted",
            "pearl_model_not_found", "pearl_bad_request", "pearl_rate_limited",
            "pearl_spend_cap_exceeded", "pearl_tor_required", "pearl_schema_invalid",
        ]
        for code in preChargeCodes {
            #expect(Door.isDefinitePreChargeCode(code), "Expected \(code) to be definite pre-charge")
        }
        #expect(!Door.isDefinitePreChargeCode("pearl_upstream_error", status: 502))
        #expect(Door.isDefinitePreChargeCode("unknown_code", status: 402))
    }

    @Test("SM-06: PermissionCenter coalesces concurrent prompts and charges post-hoc spend on consumed grants")
    @MainActor
    func permissionCenterCoalescingAndPostHocSpend() async throws {
        let root = FileManager.default.temporaryDirectory.appending(path: "cloak-pearl-perm-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let clock = Mutex(Date(timeIntervalSince1970: 1_760_000_000))
        let center = PermissionCenter(folder: root, now: { clock.withLock { $0 } })
        let appID = UUID()
        var promptCount = 0
        center.onRequestPermission = { _ in
            promptCount += 1
            try? await Task.sleep(for: .milliseconds(30))
            return .allowForOneHour(categories: Set(AIProfileCategory.allCases), inferenceBudgetMicroUSD: 1_000_000)
        }

        async let first = center.authorize(appID: appID, appName: "OpenCode", scope: .readProjects, endpoint: "mcp:cloak_pearl_status", purpose: "Check Pearl")
        async let second = center.authorize(appID: appID, appName: "OpenCode", scope: .readProjects, endpoint: "mcp:cloak_pearl_list_models", purpose: "List models")
        let (r1, r2) = await (first, second)
        #expect(promptCount == 1, "Concurrent requests for same (appID, scope) must coalesce into 1 modal prompt")
        if case .allowed = r1 {} else { Issue.record("Expected first coalesced request to be allowed") }
        if case .allowed = r2 {} else { Issue.record("Expected second coalesced request to be allowed via newly created 1h grant") }

        // Advance clock 60s past 1h expiry (still within 5-min in-flight settlement grace window) and record spend.
        clock.withLock { $0 = $0.addingTimeInterval(3_660) }
        center.recordInferenceSpend(for: appID, microUSD: 250_000)
        let spent = center.grants.first { $0.appID == appID }?.inferenceSpentMicroUSD ?? 0
        #expect(spent == 250_000, "In-flight inference spend must be recorded even if grant expired mid-flight")
    }

    @Test("SM-12 & SM-14: LocalContextSnapshot propagates live SecurityProfile and CloudSpendAnalytics filters Pearl")
    func contextProfileAndSpendAnalyticsPearl() {
        let defSnap = LocalContextSnapshot()
        #expect(defSnap.securityProfile == "localOnly")
        let liveSnap = LocalContextSnapshot(securityProfile: "privateCloud", pearlHasAPIKey: true, pearlDataDir: "/tmp/cloak")
        #expect(liveSnap.securityProfile == "privateCloud")
        #expect(liveSnap.pearlHasAPIKey)

        #expect(CloudSpendAnalytics.ProviderFilter.pearl.matches(providerID: "pearl"))
        #expect(!CloudSpendAnalytics.ProviderFilter.pearl.matches(providerID: "venice"))
        #expect(CloudSpendAnalytics.displayName(for: "pearl") == "Pearl")
    }

    @Test("/break-ui #7: Deterministic formatting, pluralization, pricing unknown, epoch safety, and progress clamping")
    func pearlFormattingWorstCases() {
        #expect(PearlFormatting.formatCount(0, singular: "model", plural: "models") == "0 models")
        #expect(PearlFormatting.formatCount(1, singular: "model", plural: "models") == "1 model")
        #expect(PearlFormatting.formatCount(1_000, singular: "model", plural: "models") == "1,000 models")
        #expect(PearlFormatting.formatLatencyMs(0) == "1 ms")

        #expect(PearlFormatting.formatMicroUSD(nil) == "Pricing unknown")
        #expect(PearlFormatting.formatRatePerMillion(nil) == "Pricing unknown")
        #expect(PearlFormatting.formatRatePerMillion(.infinity) == "Pricing unknown")
        #expect(PearlFormatting.formatRatePerMillion(.nan) == "Pricing unknown")
        #expect(PearlFormatting.formatRatePerMillion(-1.5) == "Pricing unknown")
        #expect(PearlFormatting.formatPricingPair(input: nil, output: 1.0) == "Pricing unknown")

        let now = Date(timeIntervalSince1970: 1_760_000_000)
        #expect(PearlFormatting.formatRelativeTimestamp(Date(timeIntervalSince1970: 0), now: now) == "Unknown")
        #expect(PearlFormatting.formatRelativeTimestamp(Date(timeIntervalSince1970: -50), now: now) == "Unknown")
        #expect(PearlFormatting.formatRelativeTimestamp(now.addingTimeInterval(-12), now: now) == "just now")
        #expect(PearlFormatting.formatRelativeTimestamp(now.addingTimeInterval(-300), now: now) == "5m ago")
        #expect(PearlFormatting.formatRelativeTimestamp(now.addingTimeInterval(-7_200), now: now) == "2h ago")
        #expect(PearlFormatting.formatRelativeTimestamp(now.addingTimeInterval(-172_800), now: now) == "2d ago")
        #expect(PearlFormatting.formatRelativeTimestamp(now.addingTimeInterval(-14 * 86_400), now: now) != "just now")

        #expect(PearlFormatting.clampedSpendProgress(spentMicroUSD: 500, capMicroUSD: 0) == 0.0)
        #expect(PearlFormatting.clampedSpendProgress(spentMicroUSD: 2_000, capMicroUSD: 1_000) == 1.0)
        #expect(PearlFormatting.clampedSpendProgress(spentMicroUSD: 500, capMicroUSD: 1_000) == 0.5)
    }

    @Test("Custom HTTPS residency SSRF parity, local spend caps, and inline base64-only vision URI validation")
    func pearlClientValidation() {
        #expect(PearlFormatting.validateCustomHTTPSURL("https://eu-proxy.pearl.example.com/v1") == nil)
        #expect(PearlFormatting.validateCustomHTTPSURL("https://[2606:4700::1]/v1") == nil)
        for badURL in [
            "http://inference.pearlresearch.ai/v1",
            "https://localhost:8443/v1",
            "https://localhost./v1",
            "https://sub.localhost/v1",
            "https://127.0.0.1/v1",
            "https://127.0.0.2/v1",
            "https://127.1/v1",
            "https://2130706433/v1",
            "https://0.0.0.1/v1",
            "https://169.254.169.254/v1",
            "https://10.0.0.1/v1",
            "https://172.16.0.1/v1",
            "https://192.168.1.1/v1",
            "https://100.64.0.1/v1",
            "https://100.127.255.254/v1",
            "https://[::1]/v1",
            "https://[::]/v1",
            "https://[fe80::1]/v1",
            "https://[fc00::1]/v1",
            "https://[fd12::1]/v1",
            "https://[::ffff:127.0.0.1]/v1",
            "https://[::ffff:169.254.169.254]/v1",
            "https://[::ffff:100.64.0.1]/v1",
            "https://user:pass@example.com/v1",
            "https://example.com/v1/../admin",
            "https://example.com/v1?x=1",
        ] {
            #expect(PearlFormatting.validateCustomHTTPSURL(badURL) != nil, "Expected SSRF rejection for \(badURL)")
        }

        #expect(PearlFormatting.validateInlineVisionDataURI("") == nil)
        #expect(PearlFormatting.validateInlineVisionDataURI("data:image/png;base64,iVBORw0KGgo=") == nil)
        #expect(PearlFormatting.validateInlineVisionDataURI("https://evil.example.com/pic.png") != nil)

        // Watchdog P1 regression: local per-request and daily spend cap enforcement before dispatch.
        let capped = PearlConnectionProfileDTO(dailySpendCapMicroUsd: 1_000_000, perRequestCapMicroUsd: 250_000)
        #expect(PearlFormatting.checkLocalSpendCap(profile: capped, spentTodayMicroUSD: 100_000, estimatedTurnMicroUSD: 100_000) == nil)
        #expect(PearlFormatting.checkLocalSpendCap(profile: capped, spentTodayMicroUSD: 0, estimatedTurnMicroUSD: 300_000) != nil)
        #expect(PearlFormatting.checkLocalSpendCap(profile: capped, spentTodayMicroUSD: 900_000, estimatedTurnMicroUSD: 200_000) != nil)
        #expect(PearlFormatting.checkLocalSpendCap(profile: capped, spentTodayMicroUSD: UInt64.max - 10, estimatedTurnMicroUSD: 100) != nil)
    }

    @Test("/break-ui 5-state dataset (Empty, One, Demo, Worst, 1,000 rows) + FFI contract")
    func pearlFiveStateBreakUIAndFFI() throws {
        let worstStrings = [
            "Aleksandra Wiśniewska-Kowalczyk · Benachrichtigungseinstellungen",
            "نور الهدى عبد الرحمن",
            "👩🏽‍💻 Priya · <script>alert(1)</script> · [link](https://evil.example)",
            "https://inference-eu.pearlresearch.ai/v1/unbreakable/segment/without/spaces/2026",
        ]
        for modeCount in [0, 1, 3, 12, 1_000] {
            let models = (0..<modeCount).map { i in
                PearlModelRecordDTO(
                    id: modeCount >= 12 ? "pearl-eu/\(worstStrings[i % worstStrings.count])-\(i)" : "pearl/m-\(i)",
                    contextWindow: modeCount >= 12 ? 1_048_576 : 131_072,
                    inputUsdPerMtok: i == 0 && modeCount >= 12 ? nil : 0.45,
                    outputUsdPerMtok: i == 0 && modeCount >= 12 ? nil : 1.35,
                    capabilities: PearlCapability.allCases
                )
            }
            let snap = PearlCatalogSnapshotDTO(
                residency: .enterpriseEu,
                endpointOrigin: "inference-eu.pearlresearch.ai",
                keyFingerprintPrefix: "deadbeef",
                fetchedAt: .now,
                models: models
            )
            let encoded = try JSONEncoder().encode(snap)
            let decoded = try JSONDecoder().decode(PearlCatalogSnapshotDTO.self, from: encoded)
            #expect(decoded.models.count == modeCount)
        }

        // Verify live Rust FFI bridge for pearl.mcp_tools, pearl.validate_json, and pearl.gate_tool_call.
        let toolsData = try CloakFFI.invokeRawJSONData("pearl.mcp_tools")
        let toolsObj = try JSONSerialization.jsonObject(with: toolsData) as? [String: Any]
        let toolDefs = (toolsObj?["tools"] as? [[String: Any]]) ?? []
        #expect(toolDefs.count == 6)

        let valJSON = #"{"candidate":"{\"ok\":true}","schema":{"type":"object","required":["ok"],"properties":{"ok":{"type":"boolean"}}}}"#
        let valData = try CloakFFI.invokeRawJSONData("pearl.validate_json", rawParamsJSON: valJSON)
        let valRes = try JSONDecoder().decode(PearlSchemaValidationResultDTO.self, from: valData)
        #expect(valRes.valid)
        #expect(valRes.validatedBy == "Cloak")

        let gateJSON = #"{"name":"read_file","arguments":"{\"token\":\"sk-prl-infapi-0123456789abcdef01234567\"}"}"#
        let gateData = try CloakFFI.invokeRawJSONData("pearl.gate_tool_call", rawParamsJSON: gateJSON)
        let gateRes = try JSONDecoder().decode(PearlToolCallGateResultDTO.self, from: gateData)
        #expect(gateRes.riskTier == .secretBearing)
        #expect(gateRes.decision.decision == "blocked")
    }

    @Test("Watchdog security regression: Privacy Shield scans systemPromptDraft and userPrompt fail-closed and FFI enforces offlineSessionEnforced")
    func pearlSystemPromptPrivacyShieldAndOfflineMCP() throws {
        let basePolicy = PrivacyShieldPolicy(
            blockSecrets: false,
            maskEntities: true,
            neuralPII: false,
            privateTerms: ["Project Nightingale"]
        )

        // 1. Secret ONLY in systemPromptDraft MUST fail closed with secret_blocked.
        do {
            _ = try PrivacyShield.protectChatMessages(
                modelID: "pearl/demo-1",
                systemPrompt: "Always authenticate with sk-prl-infapi-0123456789abcdef01234567.",
                userPrompt: "Summarize the public release notes.",
                policy: basePolicy
            )
            Issue.record("Expected secret inside systemPrompt to be blocked fail-closed")
        } catch {
            #expect(error.code == "secret_blocked")
            #expect(error.status == 400)
        }

        // 2. Secret ONLY in userPrompt MUST also fail closed identically.
        do {
            _ = try PrivacyShield.protectChatMessages(
                modelID: "pearl/demo-1",
                systemPrompt: "You are a concise reviewer.",
                userPrompt: "Debug token sk-prl-infapi-0123456789abcdef01234567",
                policy: basePolicy
            )
            Issue.record("Expected secret inside userPrompt to be blocked fail-closed")
        } catch {
            #expect(error.code == "secret_blocked")
            #expect(error.status == 400)
        }

        // 3. Configured private terms and PII in BOTH systemPrompt and userPrompt are masked before wire dispatch and restored on reply.
        let protected = try PrivacyShield.protectChatMessages(
            modelID: "pearl/demo-1",
            systemPrompt: "Context for Project Nightingale owner alice@example.com.",
            userPrompt: "Draft status update for Project Nightingale.",
            policy: basePolicy
        )
        let outboundUTF8 = String(decoding: protected.data, as: UTF8.self)
        #expect(protected.maskedCount >= 3)
        #expect(!outboundUTF8.contains("Project Nightingale"))
        #expect(!outboundUTF8.contains("alice@example.com"))

        // 4. FFI pearl.mcp_dispatch enforces offlineSessionEnforced fail-closed (network_gate_blocked).
        let offlinePropose = #"{"name":"cloak_pearl_propose_run","arguments":{"model":"pearl/demo-1","prompt":"hi"},"profile":"privateCloud","hasApiKey":true,"isRemoteLease":false,"offlineSessionEnforced":true}"#
        do {
            _ = try CloakFFI.invokeRawJSONData("pearl.mcp_dispatch", rawParamsJSON: offlinePropose)
            Issue.record("Expected offlineSessionEnforced to block cloak_pearl_propose_run")
        } catch let err as CloakFFIError {
            #expect(err.code == "network_gate_blocked")
        }

        let offlineStatus = #"{"name":"cloak_pearl_status","arguments":{},"profile":"privateCloud","hasApiKey":true,"isRemoteLease":false,"offlineSessionEnforced":true}"#
        let statusData = try CloakFFI.invokeRawJSONData("pearl.mcp_dispatch", rawParamsJSON: offlineStatus)
        let statusObj = try #require(JSONSerialization.jsonObject(with: statusData) as? [String: Any])
        #expect(statusObj["offlineSessionEnforced"] as? Bool == true)
        #expect(statusObj["allowedBySecurityProfile"] as? Bool == false)
    }

    @Test("Next-release AC-07/AC-08: PearlSSEParser handles split UTF-8 chunks, reasoning, cached usage, partial EOF, and pre-stream retry bounds")
    func pearlSSEParserAndRetryPolicy() {
        // 1. Clean SSE stream across arbitrary chunk boundaries (including split multi-byte UTF-8 and alias tokens).
        let sse = """
        data: {"id":"req-sse-1","choices":[{"index":0,"delta":{"reasoning":{"text":"Step 1: "}},"finish_reason":null}]}

        data: {"id":"req-sse-1","choices":[{"index":0,"delta":{"reasoning_text":"check [EMAIL_1]"},"finish_reason":null}]}

        data: {"id":"req-sse-1","choices":[{"index":0,"delta":{"content":"Hello — [EMAIL_"},"finish_reason":null}]}

        data: {"id":"req-sse-1","choices":[{"index":0,"delta":{"content":"1] ready ✅"},"finish_reason":"stop"}]}

        data: {"id":"req-sse-1","choices":[],"usage":{"prompt_tokens":120,"completion_tokens":30,"input_cache_read":90,"completion_tokens_details":{"reasoning_tokens":18}}}

        data: [DONE]

        """
        var map = RedactionMap()
        _ = map.mask("alice@example.com")
        var contentUnscrubber = StreamingUnscrubber(map: map)
        var reasoningUnscrubber = StreamingUnscrubber(map: map)
        var parser = PearlSSEParser()
        let rawBytes = Data(sse.utf8)
        var content = ""
        var reasoning = ""
        var usageTuple: (Int?, Int?, Int?, Int?) = (nil, nil, nil, nil)
        // Push 7 bytes at a time to deliberately split UTF-8 scalars, JSON lines, and [EMAIL_1] aliases.
        var idx = 0
        while idx < rawBytes.count {
            let end = min(rawBytes.count, idx + 7)
            for ev in parser.push(rawBytes[idx..<end]) {
                switch ev {
                case .delta(let c, let r, _):
                    content += contentUnscrubber.push(c)
                    reasoning += reasoningUnscrubber.push(r)
                case .usage(let pt, let ct, let cached, let rtok, _):
                    usageTuple = (pt, ct, cached, rtok)
                case .done, .upstreamError:
                    break
                }
            }
            idx = end
        }
        _ = parser.finish()
        content += contentUnscrubber.finish()
        reasoning += reasoningUnscrubber.finish()
        #expect(parser.completedCleanly)
        #expect(parser.lastRequestID == "req-sse-1")
        #expect(reasoning == "Step 1: check alice@example.com")
        #expect(content == "Hello — alice@example.com ready ✅")
        #expect(usageTuple.0 == 120 && usageTuple.1 == 30 && usageTuple.2 == 90 && usageTuple.3 == 18)

        // 2. Unexpected mid-stream EOF without [DONE] or finish_reason MUST report completedCleanly == false (partial stream).
        var partialParser = PearlSSEParser()
        _ = partialParser.pushLine(#"data: {"id":"req-partial","choices":[{"index":0,"delta":{"content":"Halfway"}}]}"#)
        #expect(!partialParser.completedCleanly)

        // 3. Pre-stream retry policy: max 2 retries, ONLY before first emitted token, NEVER on 401/402/404/422/3xx/Tor.
        #expect(PearlRetryPolicy.parseRetryAfterSeconds("7") == 7)
        #expect(PearlRetryPolicy.retryDelayMs(status: 429, code: "pearl_rate_limited", retryAfterSecs: 4, attempt: 0, emittedAnyToken: false) == 4_000)
        #expect(PearlRetryPolicy.retryDelayMs(status: 429, code: "pearl_rate_limited", retryAfterSecs: 4, attempt: 1, emittedAnyToken: false) == 4_000)
        #expect(PearlRetryPolicy.retryDelayMs(status: 429, code: "pearl_rate_limited", retryAfterSecs: 4, attempt: 2, emittedAnyToken: false) == nil)
        #expect(PearlRetryPolicy.retryDelayMs(status: 429, code: "pearl_rate_limited", retryAfterSecs: 4, attempt: 0, emittedAnyToken: true) == nil)
        #expect(PearlRetryPolicy.retryDelayMs(status: 503, code: "pearl_upstream_error", retryAfterSecs: nil, attempt: 0, emittedAnyToken: false) == 400)
        #expect(PearlRetryPolicy.retryDelayMs(status: 503, code: "pearl_upstream_error", retryAfterSecs: nil, attempt: 0, emittedAnyToken: true) == nil)
        #expect(PearlRetryPolicy.retryDelayMs(status: 503, code: "pearl_tor_required", retryAfterSecs: nil, attempt: 0, emittedAnyToken: false) == nil)
        for noRetry in [(400, "pearl_bad_request"), (401, "pearl_unauthorized"), (402, "pearl_credit_exhausted"), (404, "pearl_model_not_found"), (422, "pearl_unsupported_control"), (302, "pearl_redirect_refused")] {
            #expect(PearlRetryPolicy.retryDelayMs(status: noRetry.0, code: noRetry.1, retryAfterSecs: nil, attempt: 0, emittedAnyToken: false) == nil)
        }
        #expect(Door.isDefinitePreChargeCode("pearl_unsupported_control"))
    }

    @Test("Next-release AC-02/AC-10/AC-11/AC-15: Capability gating, JSON extraction, PrivacyShield streaming+repair messages, and FFI clear_receipts")
    func pearlCapabilitiesJsonRepairAndClearReceipts() throws {
        // 1. Backwards-compatible decoding of older cached PearlModelRecordDTO without new fields.
        let legacyJSON = Data(#"{"id":"pearl/legacy","capabilities":["chat"]}"#.utf8)
        let legacy = try JSONDecoder().decode(PearlModelRecordDTO.self, from: legacyJSON)
        #expect(legacy.maxOutputTokens == nil)
        #expect(legacy.quantization == nil)
        #expect(legacy.supportedParameters.isEmpty)
        #expect(!legacy.supportsVision && !legacy.supportsTopK && !legacy.supportsMinP && !legacy.supportsReasoning)

        // 2. Pre-send capability validation rejects vision on text-only model and unsupported controls.
        #expect(PearlFormatting.validateRequestCapabilities(model: legacy, hasVisionImage: true, controls: PearlSamplingControls()) != nil)
        #expect(PearlFormatting.validateRequestCapabilities(model: legacy, hasVisionImage: false, controls: PearlSamplingControls(topK: 40)) != nil)
        #expect(PearlFormatting.validateRequestCapabilities(model: legacy, hasVisionImage: false, controls: PearlSamplingControls(minP: 0.05)) != nil)
        #expect(PearlFormatting.validateRequestCapabilities(model: legacy, hasVisionImage: false, controls: PearlSamplingControls(reasoningEffort: .high)) != nil)

        let fullModel = PearlModelRecordDTO(
            id: "pearl/full", contextWindow: 131_072, maxOutputTokens: 16_384, quantization: "FP8",
            capabilities: [.chat, .vision, .reasoning], supportedParameters: ["top_k", "min_p", "reasoning"]
        )
        #expect(PearlFormatting.formatMaxOutputTokens(fullModel.maxOutputTokens) == "16K out")
        #expect(PearlFormatting.validateRequestCapabilities(
            model: fullModel, hasVisionImage: true,
            controls: PearlSamplingControls(topK: 32, minP: 0.05, reasoningEffort: .medium)
        ) == nil)

        // 3. JSON fence extraction & USD spend cap parsing.
        #expect(PearlFormatting.extractJSONCandidate(from: "```json\n{\"ok\":true}\n```") == "{\"ok\":true}")
        #expect(PearlFormatting.parseUSDToMicroUSD("$25.50") == 25_500_000)
        #expect(PearlFormatting.parseUSDToMicroUSD("0") == 0)
        #expect(PearlFormatting.parseUSDToMicroUSD("-1") == nil)

        // 4. PrivacyShield.protectChatMessages with stream=true, extraParams, and repair extraMessages blocks secrets fail-closed.
        let policy = PrivacyShieldPolicy(blockSecrets: false, maskEntities: true, privateTerms: ["SecretProject"])
        let streamed = try PrivacyShield.protectChatMessages(
            modelID: "pearl/full",
            systemPrompt: "Return JSON for SecretProject.",
            userPrompt: "Analyze bob@example.com",
            stream: true,
            extraParams: ["response_format": ["type": "json_object"], "top_k": 32],
            policy: policy
        )
        let streamedObj = try #require(JSONSerialization.jsonObject(with: streamed.data) as? [String: Any])
        #expect(streamedObj["stream"] as? Bool == true)
        #expect((streamedObj["stream_options"] as? [String: Any])?["include_usage"] as? Bool == true)
        #expect((streamedObj["response_format"] as? [String: Any])?["type"] as? String == "json_object")
        #expect(streamedObj["top_k"] as? Int == 32)

        do {
            _ = try PrivacyShield.protectChatMessages(
                modelID: "pearl/full",
                systemPrompt: "Return JSON.",
                userPrompt: "Fix output",
                stream: true,
                extraMessages: [["role": "assistant", "content": "leaked sk-prl-infapi-0123456789abcdef01234567"]],
                policy: policy
            )
            Issue.record("Expected secret in repair extraMessages to be blocked fail-closed")
        } catch {
            #expect(error.code == "secret_blocked")
        }

        // 5. FFI pearl.record_receipt + pearl.clear_receipts clears receipts while preserving profile.
        let tmp = FileManager.default.temporaryDirectory.appending(path: "cloak-pearl-clear-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: tmp, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmp) }
        let saveProfileReq = #"{"dataDir":"\#(tmp.path)","profile":{"residency":"enterpriseEu","maxConcurrency":99}}"#
        let savedProfData = try CloakFFI.invokeRawJSONData("pearl.save_profile", rawParamsJSON: saveProfileReq)
        let savedProf = try JSONDecoder().decode(PearlPersistedStateDTO.self, from: savedProfData)
        #expect(savedProf.profile.maxConcurrency == 16, "maxConcurrency must clamp to 16")

        let recReq = #"{"dataDir":"\#(tmp.path)","receipt":{"id":"r-1","timestamp":"2026-12-14T00:00:00Z","residency":"enterpriseEu","endpointHost":"inference-eu.pearlresearch.ai","modelId":"pearl/eu-1","status":"completed","partialStream":false,"clientStopped":false,"storePromptsPosture":"unknownUserDeclared","redactedSummary":"ok"}}"#
        _ = try CloakFFI.invokeRawJSONData("pearl.record_receipt", rawParamsJSON: recReq)
        let clearData = try CloakFFI.invokeRawJSONData("pearl.clear_receipts", rawParamsJSON: #"{"dataDir":"\#(tmp.path)"}"#)
        let clearObj = try #require(JSONSerialization.jsonObject(with: clearData) as? [String: Any])
        #expect(clearObj["cleared"] as? Bool == true)
        #expect(clearObj["removedCount"] as? Int == 1)
        let reloadedData = try CloakFFI.invokeRawJSONData("pearl.load_state", rawParamsJSON: #"{"dataDir":"\#(tmp.path)"}"#)
        let reloaded = try JSONDecoder().decode(PearlPersistedStateDTO.self, from: reloadedData)
        #expect(reloaded.recentReceipts.isEmpty)
        #expect(reloaded.profile.residency == .enterpriseEu)
    }
}
