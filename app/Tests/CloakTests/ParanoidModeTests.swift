import CloakChat
import CloakControl
@testable import CloakDoor
import CloakFFI
@testable import CloakSupervisor
import CryptoKit
import Foundation
import Synchronization
import Testing

@Suite("Paranoid Mode Cross-Platform Contract")
struct ParanoidModeTests {
    @Test("Pillar 1 preserves Local Only, Strict Offline, OS honesty, and non-auto-download setup")
    func pillar1StatusAndReadiness() throws {
        let localOnly = try CloakFFI.paranoidStatus(.init(
            paranoidEnabled: true, offlineSessionEnforced: false, localModelReady: true,
            torReady: true, coverRequired: true, zkapiReady: true, rewriterReady: true,
            budgetEnforceable: true, pendingQuestionReview: false, securityProfile: "localOnly",
            platform: "macos", remoteRoute: "zkapi", coverState: "active",
            installedModelLabel: "Inkling 2 Mini", hostRamGb: 24, remainingBudgetMicroUsd: 5_000_000
        ))
        #expect(localOnly.pill == "onThisDevice")
        #expect(localOnly.pillLabel == "On this device")
        #expect(localOnly.localOnlyPreserved)
        #expect(!localOnly.remoteConsultationReady)
        #expect(!localOnly.callerCanWidenPermissions)
        #expect(localOnly.externalCloudAgentCaveat.contains("outside Cloak's local protection"))

        let strictOffline = try CloakFFI.paranoidStatus(.init(
            paranoidEnabled: true, offlineSessionEnforced: true, localModelReady: true,
            torReady: true, coverRequired: true, zkapiReady: true, rewriterReady: true,
            budgetEnforceable: true, pendingQuestionReview: false, securityProfile: "anonCloud",
            platform: "macos", remoteRoute: "zkapi", coverState: "active",
            installedModelLabel: "Inkling 2 Mini", hostRamGb: 24, remainingBudgetMicroUsd: 5_000_000
        ))
        #expect(strictOffline.pill == "onThisDevice")
        #expect(strictOffline.localOnlyPreserved)
        #expect(!strictOffline.remoteConsultationReady)

        let torDown = try CloakFFI.paranoidStatus(.init(
            paranoidEnabled: true, offlineSessionEnforced: false, localModelReady: true,
            torReady: false, coverRequired: true, zkapiReady: true, rewriterReady: true,
            budgetEnforceable: true, pendingQuestionReview: false, securityProfile: "anonCloud",
            platform: "macos", remoteRoute: "zkapi", coverState: "pausedTorDown",
            installedModelLabel: "Inkling 2 Mini", hostRamGb: 24, remainingBudgetMicroUsd: 5_000_000
        ))
        #expect(torDown.pill == "cloudPausedTorDisconnected")
        #expect(torDown.pillLabel == "Cloud paused · Tor disconnected")
        #expect(!torDown.remoteConsultationReady)

        let windowsZkapi = try CloakFFI.paranoidStatus(.init(
            paranoidEnabled: true, offlineSessionEnforced: false, localModelReady: true,
            torReady: true, coverRequired: true, zkapiReady: false, rewriterReady: true,
            budgetEnforceable: true, pendingQuestionReview: false, securityProfile: "anonCloud",
            platform: "windows", remoteRoute: "zkapi", coverState: "active",
            installedModelLabel: "Inkling 2 Mini", hostRamGb: 24, remainingBudgetMicroUsd: 5_000_000
        ))
        #expect(windowsZkapi.pill == "cloudPausedPlatformUnavailable")
        #expect(!windowsZkapi.remoteConsultationReady)

        let setupNeeded = try CloakFFI.paranoidStatus(.init(
            paranoidEnabled: true, offlineSessionEnforced: false, localModelReady: false,
            torReady: false, coverRequired: false, zkapiReady: false, rewriterReady: false,
            budgetEnforceable: true, pendingQuestionReview: false, securityProfile: "localOnly",
            platform: "macos", remoteRoute: "zkapi", coverState: "off",
            installedModelLabel: nil, hostRamGb: 16, remainingBudgetMicroUsd: nil
        ))
        #expect(setupNeeded.pill == "setupNeeded")
        #expect(setupNeeded.missingPrerequisite?.contains("never downloads automatically") == true)
    }

    @Test("Pillar 3 prepares review, flags clues, supports interactive fact removal, and blocks unenforceable ceilings")
    func pillar3ReviewAndInteractiveRemoval() throws {
        let enforceableQuote = CloakFFI.ParanoidQuoteDTO(
            model: "qwen3-235b", provider: "zkAPI", destination: "zkapi.regents.sh",
            privacyBoundaryNote: "zkAPI separates payment credentials from inference.",
            maxChargeMicroUsd: 40_000, remainingBudgetMicroUsd: 1_000_000,
            ceilingEnforceable: true, stoppableNow: true
        )
        let review = try CloakFFI.paranoidPrepareReview(
            question: "Should ops@northwind-bio.example prioritize ProjectHelios on 2026-12-15?",
            staysHere: ["Launch memo stays on device"],
            quote: enforceableQuote,
            viaTor: true,
            privateTerms: ["ProjectHelios"],
            priorUserTurns: ["As VP of Operations in Zurich, how should we sequence cold-chain shipments?"]
        )
        #expect(!review.stillReveals.isEmpty)
        #expect(review.stillReveals.contains(where: { $0.isCombination }))
        #expect(!review.questionSent.contains("ops@northwind-bio.example"))
        #expect(!review.questionSent.contains("ProjectHelios"))

        if let firstFact = review.stillReveals.first(where: { !$0.isCombination }) {
            let updated = try CloakFFI.paranoidRemoveFact(
                review: review,
                factID: firstFact.id,
                privateTerms: ["ProjectHelios"],
                priorUserTurns: ["As VP of Operations in Zurich, how should we sequence cold-chain shipments?"]
            )
            #expect(updated.questionSha256 != review.questionSha256 || updated.stillReveals.count < review.stillReveals.count)
        }

        let unEnforceableQuote = CloakFFI.ParanoidQuoteDTO(
            model: "qwen3-235b", provider: "zkAPI", destination: "zkapi.regents.sh",
            privacyBoundaryNote: "zkAPI separates payment credentials from inference.",
            maxChargeMicroUsd: nil, remainingBudgetMicroUsd: nil,
            ceilingEnforceable: false, stoppableNow: true
        )
        let blocked = try CloakFFI.paranoidPrepareReview(
            question: "How should a team rank delayed orders using deadline and service level?",
            staysHere: ["Customer list stays on device"],
            quote: unEnforceableQuote,
            viaTor: true
        )
        #expect(blocked.blockedReason != nil)
    }

    @Test("Pillar 2 launch-memo analysis, isolated payload verification, and local cited synthesis via FFI")
    func pillar2LaunchMemoDemoViaFFI() throws {
        struct MemoReq: Encodable {
            let memoText, customersCsv, shipmentsCsv, referenceDate, userQuestion: String
        }
        struct AnalysisOut: Codable {
            let totalOrders, callTodayCount: Int
            let proposedAbstractQuestion: String?
            let prohibitedLocalValues: [String]
            let localOnlyAnswer: String
        }
        let req = MemoReq(
            memoText: "CONFIDENTIAL Project Helios (PROJ-9918) target $420,000.",
            customersCsv: "account_id,account_name,service_level,contact\nACC-101,Northwind Bio,Platinum,ops@northwind-bio.example\nACC-102,Vespera Retail,Gold,supply@vespera.example\n",
            shipmentsCsv: "order_id,account,deadline,status,substitute_available,service_level,amount\nORD-8801,Northwind Bio,2026-12-15,Delayed,No,Platinum,$185000\nORD-8802,Vespera Retail,2026-12-15,Delayed,Yes,Gold,$92000\n",
            referenceDate: "2026-12-15",
            userQuestion: "Which accounts need a call today, and how should we prioritize them?"
        )
        let analysis: AnalysisOut = try CloakFFI.invoke("paranoid.analyze_launch_memo", params: req)
        #expect(analysis.totalOrders == 2)
        #expect(analysis.callTodayCount == 2)
        let question = try #require(analysis.proposedAbstractQuestion)
        #expect(!question.contains("Northwind Bio"))
        #expect(!question.contains("ORD-8801"))
        #expect(!question.contains("PROJ-9918"))

        struct PayloadReq: Encodable { let model, reviewedQuestion: String; let maxTokens: Int }
        struct PayloadOut: Decodable { let bodyJson, questionSha256: String }
        let payload: PayloadOut = try CloakFFI.invoke(
            "paranoid.build_consultation_payload",
            params: PayloadReq(model: "qwen3-235b", reviewedQuestion: question, maxTokens: 512)
        )
        #expect(!payload.bodyJson.contains("Northwind Bio"))
        #expect(!payload.bodyJson.contains("tools"))

        struct VerifyReq: Encodable { let bodyJson, expectedQuestionSha256: String; let prohibitedValues: [String] }
        struct VerifyOut: Decodable { let verified: Bool }
        let verified: VerifyOut = try CloakFFI.invoke(
            "paranoid.verify_outbound",
            params: VerifyReq(
                bodyJson: payload.bodyJson,
                expectedQuestionSha256: payload.questionSha256,
                prohibitedValues: analysis.prohibitedLocalValues
            )
        )
        #expect(verified.verified)
        #expect(analysis.localOnlyAnswer.contains("[delayed-shipments.csv#row-2, customers.csv#row-2]"))
    }

    @Test("Pillar 4 CoverTraffic enforces URL allowlist, session cap floor, and clean session stop")
    @MainActor
    func pillar4CoverTrafficBounds() throws {
        let tmp = FileManager.default.temporaryDirectory.appending(path: "cloak-cover-test-\(UUID().uuidString).jsonl")
        defer { try? FileManager.default.removeItem(at: tmp) }
        let cover = CoverTraffic(log: CoverLog(file: tmp))

        #expect(CoverTraffic.defaultPool.count == 58)
        #expect(CoverTraffic.isAllowedCoverURL(URL(string: "https://en.wikipedia.org/wiki/Main_Page")!))
        #expect(!CoverTraffic.isAllowedCoverURL(URL(string: "http://en.wikipedia.org/wiki/Main_Page")!))
        #expect(!CoverTraffic.isAllowedCoverURL(URL(string: "https://localhost/health")!))
        #expect(!CoverTraffic.isAllowedCoverURL(URL(string: "https://router.local/admin")!))
        #expect(!CoverTraffic.isAllowedCoverURL(URL(string: "https://example.onion/path")!))
        #expect(!CoverTraffic.isAllowedCoverURL(URL(string: "https://en.wikipedia.org/wiki/Main_Page?token=secret")!))
        #expect(!CoverTraffic.isAllowedCoverURL(URL(string: "https://zkapi.regents.sh/v1/chat/completions")!))
        #expect(!CoverTraffic.isAllowedCoverURL(URL(string: "https://api.venice.ai/api/v1/chat/completions")!))
        #expect(!CoverTraffic.isAllowedCoverURL(URL(string: "https://inference.pearlresearch.ai/v1/models")!))

        cover.setSessionLimits(maxBytes: 1_024, maxRequests: 0)
        #expect(cover.maxBytesPerSession == 64 * 1024)
        #expect(cover.maxRequestsPerSession == 1)

        // Cap-reached -> raising limit must resume cleanly using preserved pausedSocket
        cover.start(torSocket: "/tmp/cloak-test-tor.sock")
        #expect(cover.sessionState == .active)
        cover.stop(nextState: .pausedCapReached)
        #expect(cover.sessionState == .pausedCapReached)
        cover.setSessionLimits(maxBytes: 16 * 1024 * 1024, maxRequests: 60)
        #expect(cover.sessionState == .active)

        cover.endProtectedSession()
        #expect(cover.sessionState == .stoppedSessionEnded)
        #expect(!cover.isRunning)
    }

    @Test("Phase 2 live local-first consultation computes token reduction and PolicyDimensions omits default flag")
    func phase2LiveConsultationAndPolicyDimensions() throws {
        let quote = CloakFFI.ParanoidQuoteDTO(
            model: "qwen3-235b", provider: "Anon Inference (zkAPI)", destination: "zkAPI over Tor · fresh circuit",
            privacyBoundaryNote: "zkAPI separates payment credentials from inference.",
            maxChargeMicroUsd: 25_000, remainingBudgetMicroUsd: 500_000,
            ceilingEnforceable: true, stoppableNow: true
        )
        let preview = try CloakFFI.paranoidPrepareLiveConsultation(
            draftText: "How should we rank delayed orders for Northwind Bio by SLA tier and deadline?",
            localAttachments: [
                .init(name: "launch-memo-q4.md", charCount: 4_800),
                .init(name: "customers-2026.csv", charCount: 7_200),
            ],
            localHistoryMessages: [
                "Internal plan for Northwind Bio order ORD-8801 due today.",
                "Computed 2 urgent orders locally.",
            ],
            localNotesCharCount: 1_200,
            prohibitedLocalValues: ["launch-memo-q4.md", "customers-2026.csv"],
            privateTerms: ["Northwind Bio"],
            viaTor: true,
            quote: quote
        )
        #expect(preview.fullContextTokens > 3_000)
        #expect(preview.outboundTokens < 50)
        #expect(preview.tokenReductionPct >= 95)
        #expect(preview.questionSha256.hasPrefix("sha256:"))
        #expect(!preview.review.questionSent.contains("Northwind Bio"))
        #expect(preview.whatStaysLocal.contains(where: { $0.contains("launch-memo-q4.md") }))

        let defaultDims = PolicyDimensions()
        let defaultJson = String(decoding: try JSONEncoder().encode(defaultDims), as: UTF8.self)
        #expect(!defaultJson.contains("paranoidModeEnabled"))

        var armedDims = PolicyDimensions(securityProfile: "anonCloud", torRunning: true)
        armedDims.paranoidModeEnabled = true
        let armedJson = String(decoding: try JSONEncoder().encode(armedDims), as: UTF8.self)
        #expect(armedJson.contains("\"paranoidModeEnabled\":true"))
    }

    @Test("macOS CloakDoor enforces GET /v1/cloak/paranoid/status, rewriter readiness, and non-identity rewriter SHA-256 gate", .timeLimit(.minutes(1)))
    @MainActor
    func macOSCloakDoorParanoidEnforcementAndNonIdentityRewriter() async throws {
        let folder = try makeCloakTestTempDir("cloak-paranoid-door")
        defer { try? FileManager.default.removeItem(at: folder) }

        let policyBox = Mutex<Door.ParanoidDoorPolicy>(Door.ParanoidDoorPolicy(
            enabled: true,
            offlineSessionEnforced: false,
            securityProfile: "localOnly",
            localModelReady: true,
            installedModelLabel: "Inkling 2 Mini",
            torReady: true,
            coverRequired: true,
            coverState: "active",
            zkapiReady: true,
            rewriterReady: false,
            hostRamGb: 24
        ))
        let capturedBodies = Mutex<[String]>([])
        let modelsPayload = #"{"object":"list","data":[{"id":"claude-sonnet-4","object":"model"}]}"#
        let completionPayload = #"{"id":"chatcmpl-mac-paranoid","object":"chat.completion","model":"claude-sonnet-4","choices":[{"index":0,"finish_reason":"stop","message":{"role":"assistant","content":"Use an SLA-weighted tie breaker."}}],"usage":{"prompt_tokens":20,"completion_tokens":12}}"#

        let key = SymmetricKey(size: .bits256)
        let standIn = PayTests.StandIn(answers: ["GET /v1/models": modelsPayload])
        let door = Door(
            file: folder.appending(path: "apps"),
            wallet: folder.appending(path: "wallet"),
            parts: Door.Parts(
                reword: { texts throws(RewriteStop) in texts.map { "Abstracted: \($0)" } },
                queue: PayQueue(line: standIn.line),
                exchange: { _, _ in throw POSIXError(.EIO) },
                wallet: { nil },
                key: { Data() },
                sealing: { key },
                macRoute: { .venice },
                veniceModels: { Data(modelsPayload.utf8) },
                veniceComplete: { body, _ in
                    capturedBodies.withLock { $0.append(String(decoding: body, as: UTF8.self)) }
                    return Data(completionPayload.utf8)
                },
                venicePays: { .key },
                privacyPolicy: { PrivacyShieldPolicy(blockSecrets: true, maskEntities: true, neuralPII: false, privateTerms: ["Northwind Bio"]) },
                paranoidPolicy: { policyBox.withLock { $0 } }
            ),
            port: { 0 }
        )
        await door.open()
        try #require(door.state == .open)
        let pass = try #require(await door.add("ParanoidMacAgent"))

        // 1. GET /v1/cloak/paranoid/status preserves localOnly monotonically even with x-cloak-paranoid-remote: 1
        let statusRes = try await cloakTestSendHTTP(
            method: "GET",
            url: "http://127.0.0.1:\(door.port)/v1/cloak/paranoid/status",
            apiKey: pass,
            extraHeaders: ["x-cloak-paranoid-remote": "1"]
        )
        #expect(statusRes.status == 200)
        let statusDTO = try JSONDecoder().decode(CloakFFI.ParanoidStatusDTO.self, from: statusRes.data)
        #expect(statusDTO.localOnlyPreserved)
        #expect(!statusDTO.remoteConsultationReady)
        #expect(!statusDTO.callerCanWidenPermissions)

        // Non-GET to /v1/cloak/paranoid/status -> 405
        let postStatus = try await cloakTestHTTPPost(
            port: door.port,
            path: "/v1/cloak/paranoid/status",
            apiKeyHeader: "Authorization: Bearer \(pass)",
            body: "{}"
        )
        #expect(postStatus.status == 405)

        // 2. Rewriter not ready -> 503 with zero upstream calls
        let question = "What is a clean rubric for ranking delayed orders by deadline and tier?"
        let questionBody = #"{"model":"claude-sonnet-4","messages":[{"role":"user","content":"\#(question)"}]}"#
        policyBox.withLock {
            $0 = Door.ParanoidDoorPolicy(
                enabled: true, offlineSessionEnforced: false, securityProfile: "anonCloud",
                localModelReady: true, installedModelLabel: "Inkling 2 Mini",
                torReady: true, coverRequired: true, coverState: "active",
                zkapiReady: true, rewriterReady: false, hostRamGb: 24
            )
        }
        let noRewriter = try await cloakTestHTTPPost(
            port: door.port, path: "/v1/chat/completions",
            apiKeyHeader: "Authorization: Bearer \(pass)", body: questionBody
        )
        #expect(noRewriter.status == 503)
        #expect(capturedBodies.withLock { $0.count } == 0)

        // 3. Rewriter ready -> missing x-cloak-paranoid-sha256 -> 422 with zero upstream calls
        policyBox.withLock {
            $0 = Door.ParanoidDoorPolicy(
                enabled: true, offlineSessionEnforced: false, securityProfile: "anonCloud",
                localModelReady: true, installedModelLabel: "Inkling 2 Mini",
                torReady: true, coverRequired: true, coverState: "active",
                zkapiReady: true, rewriterReady: true, hostRamGb: 24
            )
        }
        let missingSha = try await cloakTestHTTPPost(
            port: door.port, path: "/v1/chat/completions",
            apiKeyHeader: "Authorization: Bearer \(pass)", body: questionBody
        )
        #expect(missingSha.status == 422)
        #expect(capturedBodies.withLock { $0.count } == 0)

        // 4. Pre-reviewed exact abstract question succeeds with HTTP 200 without being double-rewritten
        let reviewedSha = "sha256:\(cloakTestSHA256Hex(Data(question.utf8)))"
        let okReviewed = try await cloakTestHTTPPost(
            port: door.port, path: "/v1/chat/completions",
            apiKeyHeader: "Authorization: Bearer \(pass)",
            extraHeaders: ["x-cloak-paranoid-sha256": reviewedSha],
            body: questionBody
        )
        #expect(okReviewed.status == 200)
        #expect(capturedBodies.withLock { $0.count } == 1)
        #expect(capturedBodies.withLock { $0.last ?? "" }.contains(question))
        #expect(!capturedBodies.withLock { $0.last ?? "" }.contains("Abstracted: "))

        // 5. Unreviewed draft passes through the real non-identity rewriter and succeeds when digest matches post-rewrite text
        let rawDraft = "How should a team prioritize overdue support tickets?"
        let rewrittenDraft = "Abstracted: \(rawDraft)"
        let draftBody = #"{"model":"claude-sonnet-4","messages":[{"role":"user","content":"\#(rawDraft)"}]}"#
        let okRewritten = try await cloakTestHTTPPost(
            port: door.port, path: "/v1/chat/completions",
            apiKeyHeader: "Authorization: Bearer \(pass)",
            extraHeaders: ["x-cloak-paranoid-sha256": "sha256:\(cloakTestSHA256Hex(Data(rewrittenDraft.utf8)))"],
            body: draftBody
        )
        #expect(okRewritten.status == 200)
        #expect(capturedBodies.withLock { $0.count } == 2)
        #expect(capturedBodies.withLock { $0.last ?? "" }.contains(rewrittenDraft))

        // 6. Privacy Shield masking unredacted email breaks digest match -> 422 with zero upstream calls
        let leaky = "Advise alice@example.com on SLA escalation."
        let leakyBody = #"{"model":"claude-sonnet-4","messages":[{"role":"user","content":"\#(leaky)"}]}"#
        let maskedMismatch = try await cloakTestHTTPPost(
            port: door.port, path: "/v1/chat/completions",
            apiKeyHeader: "Authorization: Bearer \(pass)",
            extraHeaders: ["x-cloak-paranoid-sha256": "sha256:\(cloakTestSHA256Hex(Data(leaky.utf8)))"],
            body: leakyBody
        )
        #expect(maskedMismatch.status == 422)
        #expect(capturedBodies.withLock { $0.count } == 2)

        // 7. Forbidden web_search_options -> 422 with zero upstream calls
        let searchBody = #"{"model":"claude-sonnet-4","messages":[{"role":"user","content":"\#(question)"}],"web_search_options":{"search_context_size":"high"}}"#
        let badSearch = try await cloakTestHTTPPost(
            port: door.port, path: "/v1/chat/completions",
            apiKeyHeader: "Authorization: Bearer \(pass)",
            extraHeaders: ["x-cloak-paranoid-sha256": reviewedSha],
            body: searchBody
        )
        #expect(badSearch.status == 422)
        #expect(capturedBodies.withLock { $0.count } == 2)
        await door.close()
    }

    @Test("macOS Supervisor refuses ending cover session while Paranoid Mode is locked on")
    @MainActor
    func supervisorParanoidCoverLock() throws {
        let dir = try makeCloakTestTempDir("cloak-sup-paranoid")
        defer { try? FileManager.default.removeItem(at: dir) }
        let qwen = Manifest.Model(name: "test-rewriter", label: "Test Rewriter", memory: 4 << 30, files: [])
        let manifest = Manifest(
            release: "0.11.2", build: "test", cloakMemory: 10 << 30,
            model: qwen.name, answerModels: [qwen], pins: []
        )
        let layout = Layout(bundle: dir.appending(path: "bundle"), support: dir.appending(path: "support"))
        let lockState = Mutex(false)
        let sup = try Supervisor(manifest: manifest, layout: layout, cover: { true }, restAfter: { nil })
        sup.isParanoidModeLocked = { lockState.withLock { $0 } }

        // Unlocked: ending protected session succeeds
        #expect(sup.endProtectedCoverSession())
        #expect(sup.coverSessionState == .stoppedSessionEnded)

        // Locked: ending protected session is refused
        lockState.withLock { $0 = true }
        sup.restartProtectedCoverSession()
        #expect(!sup.endProtectedCoverSession())
    }
}
