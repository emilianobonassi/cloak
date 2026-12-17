@testable import CloakChat
@testable import CloakDoor
import CloakSupervisor
import CryptoKit
import Foundation
import Synchronization
import Testing
@Suite("Venice DIEM Credits & Accounting")
struct VeniceDiemAccountingTests {
    private static let modelList = #"{"data":[{"id":"llama-3.3-70b","type":"text","model_spec":{"name":"Llama 3.3 70B","privacy":"private","offline":false,"availableContextTokens":131072,"capabilities":{"supportsTeeAttestation":false,"supportsE2EE":false},"pricing":{"input":{"usd":0.7,"diem":0.7},"output":{"usd":2.8,"diem":2.8}}}}],"object":"list","type":"text"}"#
    private static func makeTransport(responder: @escaping @Sendable (VeniceRequest) -> (Int, [String: String], String)) -> VeniceTransport {
        { req throws(VeniceUnreachable) in
            let (status, headers, body) = responder(req)
            return VeniceResponse(status: status, headers: headers, body: AsyncThrowingStream { $0.yield(Data(body.utf8)); $0.finish() })
        }
    }
    private static func askStream(_ streamBody: String) async throws -> VeniceAnswer {
        let transport = makeTransport { $0.url.path == "/api/v1/models" ? (200, [:], Self.modelList) : (200, [:], streamBody) }
        let turn = Turn(original: "hello", reworded: "hello")
        return try await Venice(auth: .key("sk-test-diem"), transport: transport).ask(VeniceChat(model: "llama-3.3-70b", tier: .private, pays: .key), turn: turn.id, in: Conversation(turns: [turn]), partial: { _ in })
    }
    private static func httpPost(port: UInt16, path: String, auth: String, body: String) async throws -> (status: Int, body: String) {
        try await cloakTestHTTPPostAuth(port: port, path: path, auth: auth, body: body)
    }
    private static func accountCheck(key: String, body: String, now: Date) async throws -> VeniceAccount {
        try await Venice(auth: .key(key), transport: Self.makeTransport { _ in (200, [:], body) }, now: { now }, random: { Array(repeating: 0, count: $0) }).account()
    }
    @Test("Streamed chat preserves DIEM-only cost when usd is 0")
    func streamedChatPreservesDiemOnlyCost() async throws {
        let sse = [#"{"id":"c1","model":"llama-3.3-70b","choices":[{"index":0,"delta":{"role":"assistant","content":"hi"},"finish_reason":"stop"}]}"#, #"{"id":"c1","model":"llama-3.3-70b","choices":[],"usage":{"prompt_tokens":100,"completion_tokens":50},"cost":{"usd":0,"diem":0.25}}"#, "[DONE]"].map { "data: \($0)\n\n" }.joined()
        let answer = try await Self.askStream(sse)
        #expect(answer.text == "hi"); #expect(answer.promptTokens == 100); #expect(answer.answerTokens == 50)
        let cost = try #require(answer.usageCost)
        #expect(cost.diem == Decimal(string: "0.25")); #expect(cost.usd == 0); #expect(cost.computeValueUSD == Decimal(string: "0.25"))
        #expect(cost.diemMicroUnits == 250_000); #expect(cost.usdMicroUnits == nil); #expect(cost.totalComputeMicroUSD == 250_000); #expect(answer.cost == Decimal(string: "0.25"))
    }
    @Test("Streamed chat preserves split DIEM and USD cost components")
    func streamedChatPreservesSplitDiemAndUSDCost() async throws {
        let sse = [#"{"id":"c2","model":"llama-3.3-70b","choices":[{"index":0,"delta":{"content":"ok"},"finish_reason":"stop"}]}"#, #"{"id":"c2","model":"llama-3.3-70b","choices":[],"usage":{"prompt_tokens":200,"completion_tokens":80},"cost":{"usd":0.10,"diem":0.15}}"#, "[DONE]"].map { "data: \($0)\n\n" }.joined()
        let cost = try #require(try await Self.askStream(sse).usageCost)
        #expect(cost.diem == Decimal(string: "0.15")); #expect(cost.usd == Decimal(string: "0.10"))
        #expect(cost.diemMicroUnits == 150_000); #expect(cost.usdMicroUnits == 100_000); #expect(cost.totalComputeMicroUSD == 250_000)
        #expect(cost.formattedSummary.contains("DIEM") && cost.formattedSummary.contains("$0.10"))
    }
    @Test("Streamed chat with omitted cost keeps usageCost nil instead of fabricating zero")
    func streamedChatOmittedCostRemainsNil() async throws {
        let sse = [#"{"id":"c3","model":"llama-3.3-70b","choices":[{"index":0,"delta":{"content":"earned"},"finish_reason":"stop"}]}"#, #"{"id":"c3","model":"llama-3.3-70b","choices":[],"usage":{"prompt_tokens":42,"completion_tokens":18}}"#, "[DONE]"].map { "data: \($0)\n\n" }.joined()
        let answer = try await Self.askStream(sse)
        #expect(answer.text == "earned"); #expect(answer.promptTokens == 42); #expect(answer.answerTokens == 18); #expect(answer.usageCost == nil); #expect(answer.cost == nil)
    }
    @Test("Native Chat usage receipt separates DIEM credits, estimates, and unresolved states")
    func nativeChatUsageReceiptNormalization() throws {
        let diemReceipt = CloudUsageReceipt.forVeniceCompletion(pays: .key, usageCost: VeniceCost(usd: 0, diem: Decimal(string: "0.25")!), promptTokens: 100, answerTokens: 50, inputPerMillionUSD: Decimal(string: "0.7"), outputPerMillionUSD: Decimal(string: "2.8"))
        #expect(diemReceipt.fundingKind == .accountCredit && diemReceipt.costSource == .reported && diemReceipt.status == .settled)
        #expect(diemReceipt.diemCreditsMicroUSD == 250_000 && diemReceipt.usdCreditsMicroUSD == nil && diemReceipt.computeValueMicroUSD == 250_000)
        #expect(diemReceipt.shortBadgeText == "0.25 DIEM" && diemReceipt.spendingSummaryMethod == "Venice account — DIEM / credits" && !diemReceipt.note.contains("USDC"))
        let estimatedReceipt = CloudUsageReceipt.forVeniceCompletion(pays: .key, usageCost: nil, promptTokens: 1_000, answerTokens: 500, inputPerMillionUSD: Decimal(string: "1.0"), outputPerMillionUSD: Decimal(string: "2.0"))
        #expect(estimatedReceipt.fundingKind == .accountCredit && estimatedReceipt.costSource == .estimated && estimatedReceipt.status == .estimated)
        #expect(estimatedReceipt.diemCreditsMicroUSD == nil && estimatedReceipt.usdCreditsMicroUSD == nil && estimatedReceipt.computeValueMicroUSD == 2_000 && estimatedReceipt.shortBadgeText.contains("est."))
        let unknownReceipt = CloudUsageReceipt.forVeniceCompletion(pays: .key, usageCost: nil, promptTokens: nil, answerTokens: nil)
        #expect(unknownReceipt.costSource == .unknown && unknownReceipt.status == .unresolved && unknownReceipt.computeValueMicroUSD == nil && unknownReceipt.shortBadgeText == "Cost unknown")
        let interrupted = CloudUsageReceipt.unresolvedVenice(pays: .key, reason: "Unreachable")
        #expect(interrupted.fundingKind == .accountCredit && interrupted.costSource == .unknown && interrupted.status == .unresolved && interrupted.computeValueMicroUSD == nil)
        let turn = Turn(original: "hello", reworded: nil, answer: "world", cloudUsage: diemReceipt)
        #expect(try JSONDecoder().decode(Turn.self, from: JSONEncoder().encode(turn)).cloudUsage == diemReceipt)
        #expect(try JSONDecoder().decode(Turn.self, from: Data(#"{"id":"11111111-1111-1111-1111-111111111111","original":"legacy","answer":"ok"}"#.utf8)).cloudUsage == nil)
    }
    @Test("Venice.account() decodes DIEM, USD, bundled credits, next epoch, key expiry, and rate limits")
    func rateLimitsRichAccountDecoding() async throws {
        let fixedNow = Date(timeIntervalSince1970: 1_800_000_000)
        let body = #"{"data":{"accessPermitted":true,"balances":{"DIEM":3.72,"USD":0,"BUNDLED_CREDITS":1.25},"nextEpochBegins":"2027-01-15T13:15:00.000Z","keyExpiration":"2027-02-15T00:00:00Z","rateLimits":[{"apiModelId":"llama-3.3-70b","rateLimits":[{"amount":60,"type":"RPM"},{"amount":100000,"type":"TPM"}]}]}}"#
        let account = try await Self.accountCheck(key: "sk-test-rate-limits", body: body, now: fixedNow)
        #expect(account.diem == Decimal(string: "3.72") && account.usd == 0 && account.bundledCredits == Decimal(string: "1.25"))
        #expect(account.canSpend == true && account.checkedAt == fixedNow && !account.isExpired(at: fixedNow) && account.isUsable(at: fixedNow) && account.hasPositiveCredit && !account.allReportedBalancesZero)
        #expect(account.nextRefreshText(now: fixedNow) == "In 5 hours 15 min")
        #expect(account.rateLimits.count == 1 && account.rateLimits.first?.model == "llama-3.3-70b" && account.rateLimits.first?.requestsPerMinute == 60 && account.rateLimits.first?.tokensPerMinute == 100_000)
    }
    @Test("VeniceAccount handles expired keys, access denied, zero balances, and missing fields honestly")
    func veniceAccountEdgeStates() async throws {
        let fixedNow = Date(timeIntervalSince1970: 1_800_000_000)
        let expiredAcct = try await Self.accountCheck(key: "sk-expired", body: #"{"data":{"accessPermitted":true,"balances":{"DIEM":5.0,"USD":10.0},"keyExpiration":"2026-12-01T00:00:00Z"}}"#, now: fixedNow)
        #expect(expiredAcct.isExpired(at: fixedNow) && !expiredAcct.isUsable(at: fixedNow))
        let deniedAcct = try await Self.accountCheck(key: "sk-denied", body: #"{"data":{"accessPermitted":false,"balances":{"DIEM":2.5,"USD":0}}}"#, now: fixedNow)
        #expect(!deniedAcct.canSpend && !deniedAcct.isUsable(at: fixedNow))
        let zeroAcct = try await Self.accountCheck(key: "sk-zero", body: #"{"data":{"accessPermitted":true,"balances":{"DIEM":0,"USD":0}}}"#, now: fixedNow)
        #expect(zeroAcct.diem == 0 && zeroAcct.usd == 0 && zeroAcct.allReportedBalancesZero && !zeroAcct.hasPositiveCredit)
        let sparseAcct = try await Self.accountCheck(key: "sk-sparse", body: #"{"data":{"accessPermitted":true}}"#, now: fixedNow)
        #expect(sparseAcct.diem == nil && sparseAcct.usd == nil && !sparseAcct.allReportedBalancesZero)
    }
    @Test("Connected Apps Venice API key settles DIEM account credits without Base USDC and honors spend caps")
    @MainActor
    func connectedAppsVeniceKeyUsesAccountCreditsAndEnforcesCaps() async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: "cloak-venice-diem-door-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true); defer { try? FileManager.default.removeItem(at: folder) }
        let key = SymmetricKey(size: .bits256), ledger = SpendLedger(file: folder.appending(path: "spend-receipts.json")), responseIndex = Mutex(0)
        let responses = [
            #"{"id":"chatcmpl-diem-1","object":"chat.completion","created":1800000000,"model":"llama-3.3-70b","choices":[{"index":0,"message":{"role":"assistant","content":"DIEM answer"},"finish_reason":"stop"}],"usage":{"prompt_tokens":500,"completion_tokens":200,"total_tokens":700},"cost":{"usd":0,"diem":0.25}}"#,
            #"{"id":"chatcmpl-est-2","object":"chat.completion","created":1800000010,"model":"llama-3.3-70b","choices":[{"index":0,"message":{"role":"assistant","content":"Estimated answer"},"finish_reason":"stop"}],"usage":{"prompt_tokens":1000,"completion_tokens":500,"total_tokens":1500}}"#,
            #"{"id":"chatcmpl-unk-3","object":"chat.completion","created":1800000020,"model":"llama-3.3-70b","choices":[{"index":0,"message":{"role":"assistant","content":"Unknown cost answer"},"finish_reason":"stop"}]}"#,
        ]
        let policyBox = Mutex(SpendPolicy(enabled: true, dailyLimitMicroUSD: 1_000_000, monthlyLimitMicroUSD: 5_000_000, perCallLimitMicroUSD: 1_000_000, allowedNetworks: [.tempo], allowedProviders: ["venice"]))
        let door = Door(file: folder.appending(path: "apps"), wallet: folder.appending(path: "wallet"), parts: Door.Parts(
            reword: { texts throws(RewriteStop) in texts }, queue: PayQueue { _, _ in throw POSIXError(.EIO) }, exchange: { _, _ in throw POSIXError(.EIO) },
            wallet: { nil }, key: { Data() }, sealing: { key }, macRoute: { .venice }, veniceModels: { Data(Self.modelList.utf8) },
            veniceComplete: { _, _ in let idx = responseIndex.withLock { let c = $0; $0 += 1; return c }; return Data(responses[min(idx, responses.count - 1)].utf8) },
            venicePays: { .key }, spendLedger: ledger, spendPolicy: { policyBox.withLock { $0 } }, privacyPolicy: { PrivacyShieldPolicy(blockSecrets: true, maskEntities: false) }), port: { 0 })
        await door.open(); try #require(door.state == .open); defer { Task { await door.close() } }
        let pass = try #require(await door.add("Test App"))
        let r1 = try await Self.httpPost(port: door.port, path: "/v1/chat/completions", auth: "Bearer \(pass)", body: #"{"model":"llama-3.3-70b","messages":[{"role":"user","content":"Hello"}]}"#)
        #expect(r1.status == 200 && r1.body.contains("DIEM answer"))
        let receipt1 = try #require(await ledger.snapshot().recentReceipts.first)
        #expect(receipt1.effectiveFundingKind == .accountCredit && receipt1.network == nil && receipt1.chainID == nil && receipt1.asset == "Venice credits")
        #expect(receipt1.railLabel == "Venice account · Venice credits" && !receipt1.railLabel.contains("Base") && !receipt1.railLabel.contains("USDC"))
        #expect(receipt1.status == .settled && receipt1.costSource == .reported && receipt1.diemCreditsMicroUSD == 250_000 && receipt1.usdCreditsMicroUSD == nil && receipt1.actualChargeMicroUSD == 250_000)
        #expect(receipt1.usageDetailSummary?.contains("0.25 DIEM") == true)
        #expect(door.requests.first?.sentReceipt?.usage?.diemCreditsMicroUSD == 250_000 && door.requests.first?.sentReceipt?.usage?.fundingKind == .accountCredit)
        let r2 = try await Self.httpPost(port: door.port, path: "/v1/chat/completions", auth: "Bearer \(pass)", body: #"{"model":"llama-3.3-70b","messages":[{"role":"user","content":"Second"}]}"#)
        #expect(r2.status == 200)
        let receipt2 = try #require(await ledger.snapshot().recentReceipts.first)
        #expect(receipt2.effectiveFundingKind == .accountCredit && receipt2.network == nil && receipt2.status == .settled && receipt2.costSource == .estimated && receipt2.diemCreditsMicroUSD == nil)
        #expect(door.requests.first?.sentReceipt?.usage?.status == .estimated)
        let r3 = try await Self.httpPost(port: door.port, path: "/v1/chat/completions", auth: "Bearer \(pass)", body: #"{"model":"llama-3.3-70b","messages":[{"role":"user","content":"Third"}]}"#)
        #expect(r3.status == 200)
        let receipt3 = try #require(await ledger.snapshot().recentReceipts.first)
        #expect(receipt3.effectiveFundingKind == .accountCredit && receipt3.network == nil && receipt3.status == .ambiguous && receipt3.costSource == .unknown)
        #expect(door.requests.first?.sentReceipt?.usage?.status == .unresolved)
        policyBox.withLock { $0.dailyLimitMicroUSD = 200_000 }
        let r4 = try await Self.httpPost(port: door.port, path: "/v1/chat/completions", auth: "Bearer \(pass)", body: #"{"model":"llama-3.3-70b","messages":[{"role":"user","content":"Over cap"}]}"#)
        #expect(r4.status == 402 && r4.body.contains("budget_limit_exceeded"))
    }
    @Test("Connected Apps Venice API key interruption marks ambiguous without Base USDC; wallet route still enforces Base")
    @MainActor
    func connectedAppsVeniceInterruptionAndWalletRouteDistinction() async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: "cloak-venice-edge-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true); defer { try? FileManager.default.removeItem(at: folder) }
        let key = SymmetricKey(size: .bits256), ledger = SpendLedger(file: folder.appending(path: "spend-receipts.json")), paysBox = Mutex(VeniceChat.Pays.key), shouldFail = Mutex(true)
        let policyBox = Mutex(SpendPolicy(enabled: true, dailyLimitMicroUSD: 5_000_000, monthlyLimitMicroUSD: 50_000_000, perCallLimitMicroUSD: 1_000_000, allowedNetworks: [.tempo], allowedProviders: ["venice"]))
        let door = Door(file: folder.appending(path: "apps"), wallet: folder.appending(path: "wallet"), parts: Door.Parts(
            reword: { texts throws(RewriteStop) in texts }, queue: PayQueue { _, _ in throw POSIXError(.EIO) }, exchange: { _, _ in throw POSIXError(.EIO) },
            wallet: { nil }, key: { Data() }, sealing: { key }, macRoute: { .venice }, veniceModels: { Data(Self.modelList.utf8) },
            veniceComplete: { _, _ in
                if shouldFail.withLock({ $0 }) { throw VeniceStop(.unreachable, sent: true, "stream dropped mid-flight") }
                return Data(#"{"id":"chatcmpl-wallet-1","object":"chat.completion","created":1800000030,"model":"llama-3.3-70b","choices":[{"index":0,"message":{"role":"assistant","content":"Wallet answer"},"finish_reason":"stop"}],"usage":{"prompt_tokens":100,"completion_tokens":50},"cost":{"usd":0.02,"diem":0}}"#.utf8)
            },
            venicePays: { paysBox.withLock { $0 } }, spendLedger: ledger, spendPolicy: { policyBox.withLock { $0 } }, privacyPolicy: { PrivacyShieldPolicy(blockSecrets: true, maskEntities: false) }), port: { 0 })
        await door.open(); try #require(door.state == .open); defer { Task { await door.close() } }
        let pass = try #require(await door.add("Edge App"))
        let dropped = try await Self.httpPost(port: door.port, path: "/v1/chat/completions", auth: "Bearer \(pass)", body: #"{"model":"llama-3.3-70b","messages":[{"role":"user","content":"Drop me"}]}"#)
        #expect(dropped.status >= 500)
        let amb = try #require(await ledger.snapshot().recentReceipts.first)
        #expect(amb.effectiveFundingKind == .accountCredit && amb.network == nil && amb.status == .ambiguous && amb.costSource == .unknown)
        #expect(door.requests.first?.sentReceipt?.usage?.status == .unresolved)
        paysBox.withLock { $0 = .wallet }; shouldFail.withLock { $0 = false }
        let blockedBase = try await Self.httpPost(port: door.port, path: "/v1/chat/completions", auth: "Bearer \(pass)", body: #"{"model":"llama-3.3-70b","messages":[{"role":"user","content":"Wallet blocked"}]}"#)
        #expect(blockedBase.status == 402)
        policyBox.withLock { $0.allowedNetworks = [.base] }
        let walletOK = try await Self.httpPost(port: door.port, path: "/v1/chat/completions", auth: "Bearer \(pass)", body: #"{"model":"llama-3.3-70b","messages":[{"role":"user","content":"Wallet ok"}]}"#)
        #expect(walletOK.status == 200)
        let wr = try #require(await ledger.snapshot().recentReceipts.first)
        #expect(wr.effectiveFundingKind == .walletPayment && wr.network == .base && wr.chainID == 8453 && wr.asset == "USDC" && wr.railLabel == "Base · USDC")
        #expect(wr.status == .settled && wr.costSource == .reported && wr.usdCreditsMicroUSD == 20_000 && wr.diemCreditsMicroUSD == nil)
    }
    @Test("Legacy spend-receipts.json migrates losslessly without breaking wallet receipts or caps")
    func legacySpendLedgerMigration() async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: "cloak-legacy-spend-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true); defer { try? FileManager.default.removeItem(at: folder) }
        let file = folder.appending(path: "spend-receipts.json"), now = Date(), df = DateFormatter()
        df.locale = Locale(identifier: "en_US_POSIX"); df.timeZone = TimeZone(secondsFromGMT: 0); df.dateFormat = "yyyy-MM-dd"
        let todayKey = df.string(from: now), monthKey = String(todayKey.prefix(7)), ts = now.timeIntervalSinceReferenceDate
        let legacyJSON = #"{"receipts":[{"id":"22222222-2222-2222-2222-222222222222","idempotencyKey":"legacy-base-1","timestamp":\#(ts),"service":"Venice · llama-3.3-70b","provider":"venice","network":"base","chainID":8453,"asset":"USDC","authorizedMaxMicroUSD":50000,"actualChargeMicroUSD":12000,"status":"settled","leavesThisMac":"1 message"}],"dailyCommittedMicroUSD":{"\#(todayKey)":12000},"dailyCommittedByAppMicroUSD":{},"monthlyCommittedMicroUSD":{"\#(monthKey)":12000},"monthlyCommittedByAppMicroUSD":{}}"#
        try Data(legacyJSON.utf8).write(to: file)
        let snap = await SpendLedger(file: file).snapshot(now: now)
        #expect(snap.corruption == nil && snap.spentTodayMicroUSD == 12_000 && snap.spentThisMonthMicroUSD == 12_000)
        let legacy = try #require(snap.recentReceipts.first)
        #expect(legacy.network == .base && legacy.chainID == 8453 && legacy.effectiveFundingKind == .walletPayment && legacy.railLabel == "Base · USDC" && legacy.diemCreditsMicroUSD == nil)
    }
    @Test("UnifiedBalanceSummary separates DIEM daily credits from Base on-chain wallet and handles edge states")
    func unifiedBalanceSeparatesDiemAndReportsHonestReadiness() {
        let diemOnly = UnifiedBalanceSummary(inputs: .init(profile: .privateCloud, veniceCreditMicroUSD: 0, veniceWalletMicroUSD: 0, veniceKeySaved: true, veniceUsesKey: true, veniceAccountDIEMMicroUSD: 3_720_000, veniceAccountUSDMicroUSD: 0, veniceAccountAccessPermitted: true))
        #expect(diemOnly.totalSpendableMicroUSD == 0); #expect(diemOnly.chains.first { $0.id == .base }?.amountText == "$0.00")
        let veniceRow = diemOnly.providers.first { $0.id == .venice }
        #expect(veniceRow?.statusText == "DIEM · $3.72" && veniceRow?.isReady == true)
        let uncheckedRow = UnifiedBalanceSummary(inputs: .init(profile: .privateCloud, veniceKeySaved: true, veniceUsesKey: true)).providers.first { $0.id == .venice }
        #expect(uncheckedRow?.statusText == "Key saved" && uncheckedRow?.isReady == false)
        let expiredRow = UnifiedBalanceSummary(inputs: .init(profile: .privateCloud, veniceKeySaved: true, veniceUsesKey: true, veniceAccountDIEMMicroUSD: 5_000_000, veniceAccountAccessPermitted: true, veniceAccountExpired: true)).providers.first { $0.id == .venice }
        #expect(expiredRow?.statusText == "Key expired" && expiredRow?.isReady == false)
        let deniedRow = UnifiedBalanceSummary(inputs: .init(profile: .privateCloud, veniceKeySaved: true, veniceUsesKey: true, veniceAccountDIEMMicroUSD: 5_000_000, veniceAccountAccessPermitted: false)).providers.first { $0.id == .venice }
        #expect(deniedRow?.statusText == "Access denied" && deniedRow?.isReady == false)
        let failedRow = UnifiedBalanceSummary(inputs: .init(profile: .privateCloud, veniceKeySaved: true, veniceUsesKey: true, veniceAccountCheckFailed: true)).providers.first { $0.id == .venice }
        #expect(failedRow?.statusText == "Check failed" && failedRow?.isReady == false)
    }

    @Test("Connected Apps Venice live SSE streaming restores split PII, preserves tool_calls, and settles DIEM + USD cost")
    @MainActor
    func connectedAppsVeniceLiveStreamSettlesDiemAndUsdCostAndPreservesToolCalls() async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: "cloak-venice-stream-door-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let key = SymmetricKey(size: .bits256)
        let ledger = SpendLedger(file: folder.appending(path: "spend-receipts.json"))
        let capturedWire = Mutex<String>("")
        let door = Door(file: folder.appending(path: "apps"), wallet: folder.appending(path: "wallet"), parts: Door.Parts(
            reword: { texts throws(RewriteStop) in texts },
            queue: PayQueue { _, _ in throw POSIXError(.EIO) },
            exchange: { _, _ in throw POSIXError(.EIO) },
            wallet: { nil },
            key: { Data() },
            sealing: { key },
            macRoute: { .venice },
            veniceModels: { Data(Self.modelList.utf8) },
            veniceComplete: { _, _ in Issue.record("streaming request must use veniceStream, not veniceComplete"); return Data() },
            veniceStream: { body, _, onHeaders, onChunk in
                capturedWire.withLock { $0 = String(decoding: body, as: UTF8.self) }
                let hdrs = ["content-type": "text/event-stream", "x-balance-remaining": "9.75"]
                await onHeaders(hdrs, false)
                let c1 = #"data: {"id":"vs-1","model":"llama-3.3-70b","choices":[{"index":0,"delta":{"content":"Hi [EM","reasoning_content":"Check [EM"}}]}"# + "\n\n"
                let c2 = #"data: {"id":"vs-1","model":"llama-3.3-70b","choices":[{"index":0,"delta":{"content":"AIL_1]!","reasoning_content":"AIL_1]","tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"lookup","arguments":"{\"email\":\"[EMAIL_1]\"}"}}]},"finish_reason":"tool_calls"}]}"# + "\n\n"
                let c3 = #"data: {"id":"vs-1","model":"llama-3.3-70b","choices":[],"usage":{"prompt_tokens":120,"completion_tokens":40},"cost":{"usd":0.05,"diem":0.20}}"# + "\n\ndata: [DONE]\n\n"
                try await onChunk(Data(c1.utf8))
                try await onChunk(Data(c2.utf8))
                try await onChunk(Data(c3.utf8))
                return hdrs
            },
            venicePays: { .key },
            spendLedger: ledger,
            spendPolicy: { SpendPolicy(enabled: true, dailyLimitMicroUSD: 1_000_000, monthlyLimitMicroUSD: 5_000_000, perCallLimitMicroUSD: 1_000_000, allowedNetworks: [.tempo], allowedProviders: ["venice"]) },
            privacyPolicy: { PrivacyShieldPolicy(blockSecrets: true, maskEntities: true) }
        ), port: { 0 })
        await door.open()
        try #require(door.state == .open)
        defer { Task { await door.close() } }
        let pass = try #require(await door.add("Stream Coder"))
        let reqBody = #"{"model":"llama-3.3-70b","stream":true,"reasoning_effort":"medium","tools":[{"type":"function","function":{"name":"lookup"}}],"messages":[{"role":"user","content":"Contact alice@example.com"}]}"#
        let resp = try await Self.httpPost(port: door.port, path: "/v1/chat/completions", auth: "Bearer \(pass)", body: reqBody)
        #expect(resp.status == 200)
        #expect(!capturedWire.withLock { $0 }.contains("alice@example.com"))
        #expect(capturedWire.withLock { $0 }.contains("[EMAIL_1]"))
        #expect(resp.body.contains("alice@example.com"))
        #expect(resp.body.contains(#"\"email\":\"[EMAIL_1]\""#))
        #expect(resp.body.contains("data: [DONE]"))
        let receipt = try #require(await ledger.snapshot().recentReceipts.first)
        #expect(receipt.status == .settled && receipt.costSource == .reported)
        #expect(receipt.diemCreditsMicroUSD == 200_000 && receipt.usdCreditsMicroUSD == 50_000 && receipt.actualChargeMicroUSD == 250_000)
        #expect(door.requests.first?.restoredPlaceholderCount == 2)
    }

    @Test("Connected Apps Venice stream reconciles pre-charge vs mid-stream failure honestly in SpendLedger")
    @MainActor
    func connectedAppsVeniceStreamFailureReconciliation() async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: "cloak-venice-stream-fail-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let key = SymmetricKey(size: .bits256)
        let ledger = SpendLedger(file: folder.appending(path: "spend-receipts.json"))
        let modeBox = Mutex(0)
        let door = Door(file: folder.appending(path: "apps"), wallet: folder.appending(path: "wallet"), parts: Door.Parts(
            reword: { texts throws(RewriteStop) in texts },
            queue: PayQueue { _, _ in throw POSIXError(.EIO) },
            exchange: { _, _ in throw POSIXError(.EIO) },
            wallet: { nil },
            key: { Data() },
            sealing: { key },
            macRoute: { .venice },
            veniceModels: { Data(Self.modelList.utf8) },
            veniceStream: { _, _, onHeaders, onChunk in
                let mode = modeBox.withLock { $0 }
                if mode == 0 { throw VeniceStop(.unreachable, sent: false, "pre-charge connect failed") }
                await onHeaders(["content-type": "text/event-stream"], false)
                try await onChunk(Data("data: {\"id\":\"vs-2\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial\"}}]}\n\n".utf8))
                throw VeniceStop(.unreachable, sent: true, "mid-stream drop")
            },
            venicePays: { .key },
            spendLedger: ledger,
            spendPolicy: { SpendPolicy(enabled: true, dailyLimitMicroUSD: 1_000_000, monthlyLimitMicroUSD: 5_000_000, perCallLimitMicroUSD: 1_000_000, allowedNetworks: [.tempo], allowedProviders: ["venice"]) },
            privacyPolicy: { PrivacyShieldPolicy(blockSecrets: true, maskEntities: false) }
        ), port: { 0 })
        await door.open()
        try #require(door.state == .open)
        defer { Task { await door.close() } }
        let pass = try #require(await door.add("Fail Coder"))
        let reqBody = #"{"model":"llama-3.3-70b","stream":true,"messages":[{"role":"user","content":"hi"}]}"#
        let pre = try await Self.httpPost(port: door.port, path: "/v1/chat/completions", auth: "Bearer \(pass)", body: reqBody)
        #expect(pre.status == 503)
        let preSnap = await ledger.snapshot()
        let preReceipt = try #require(preSnap.recentReceipts.first)
        #expect(preReceipt.status == .failed && preSnap.spentTodayMicroUSD == 0)

        modeBox.withLock { $0 = 1 }
        let mid = try await Self.httpPost(port: door.port, path: "/v1/chat/completions", auth: "Bearer \(pass)", body: reqBody)
        #expect(mid.status == 200 && mid.body.contains("partial") && mid.body.contains("venice_unreachable"))
        let midSnap = await ledger.snapshot()
        let midReceipt = try #require(midSnap.recentReceipts.first)
        #expect(midReceipt.status == .ambiguous && midSnap.spentTodayMicroUSD > 0)
    }

    @Test("Venice 10x UI & Chat source contracts: zero PagedListFooter, external-browser confirmation, isVisible, SpendLedger")
    func venice10xUIAndChatSourceContracts() throws {
        let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let creditCard = try String(contentsOf: root.appending(path: "Sources/RegentsCloak/VeniceAccountCreditCard.swift"), encoding: .utf8)
        let walletView = try String(contentsOf: root.appending(path: "Sources/RegentsCloak/WalletView.swift"), encoding: .utf8)
        let chatSending = try String(contentsOf: root.appending(path: "Sources/RegentsCloak/Chat/Model/Chat+Sending.swift"), encoding: .utf8)
        let veniceMode = try String(contentsOf: root.appending(path: "Sources/RegentsCloak/VeniceMode.swift"), encoding: .utf8)

        #expect(!creditCard.contains("PagedListFooter"))
        #expect(creditCard.contains("LazyVStack") && creditCard.contains("rateLimitsFilter"))
        #expect(!creditCard.contains("Link(\""))
        #expect(creditCard.contains(".cloakExternalBrowserSheet") && creditCard.contains("var isVisible"))
        #expect(!walletView.contains("Link(\"Manage staking\"") && walletView.contains("VeniceExternalLinksBar"))
        #expect(chatSending.contains("spendLedger.authorize(quote, policy: spendPolicy)"))
        #expect(chatSending.contains("diemCreditsMicroUSD: usage.diemCreditsMicroUSD"))
        #expect(veniceMode.contains("topUpGeneration") && veniceMode.contains("stateRevision"))
        let clearRange = try #require(veniceMode.range(of: "func clearSensitiveState()"))
        let clearEnd = try #require(veniceMode.range(of: "private var exchange:", range: clearRange.upperBound..<veniceMode.endIndex))
        #expect(veniceMode[clearRange.upperBound..<clearEnd.lowerBound].contains("adding = false"))
        #expect(veniceMode.contains("matchesUncertainTopUp(topUpGuard)"))
        let quickBar = try String(contentsOf: root.appending(path: "Sources/RegentsCloak/App/AppDelegate+QuickBar.swift"), encoding: .utf8)
        #expect(quickBar.contains("Door.isDefinitePreChargeFailure") && quickBar.contains("error is Keychain.Failure"))
        #expect(quickBar.contains(".isDefinitePreCharge") && chatSending.contains("stop.isDefinitePreCharge"))
        let reconcileRange = try #require(chatSending.range(of: "let mayHaveCharged = !stop.isDefinitePreCharge"))
        let guardRange = try #require(
            chatSending.range(of: "guard let self else { return }", range: reconcileRange.upperBound..<chatSending.endIndex)
        )
        let releaseRange = try #require(
            chatSending.range(of: "spendLedger.release(reservationID: activeResID", range: reconcileRange.upperBound..<guardRange.lowerBound)
        )
        #expect(releaseRange.upperBound <= guardRange.lowerBound)
        #expect(!creditCard.localizedCaseInsensitiveContains("fail-closed") && !creditCard.localizedCaseInsensitiveContains("fail closed"))
    }

    @Test("VeniceStop.isDefinitePreCharge and Door pre-charge failures match HTTP and mid-stream boundaries")
    func veniceStopDefinitePreChargeClassification() {
        let preCharge: Set<VeniceStop.Kind> = [
            .key, .signIn, .keychain, .signing, .noBalance, .spendLimit, .notUSDC, .belowLeast,
            .paymentRefused, .refused, .torExitBlocked, .gone, .tierChanged, .rateLimit
        ]
        for kind in VeniceStop.Kind.allCases {
            #expect(VeniceStop(kind, sent: false, "pre").isDefinitePreCharge)
            #expect(VeniceStop(kind, sent: true, "post").isDefinitePreCharge == preCharge.contains(kind))
        }
        let keyAuth = VeniceAuth.key("sk-test")
        for status in [401, 402, 403, 404, 429] {
            #expect(VeniceStop.answered(status, Data(), auth: keyAuth).isDefinitePreCharge)
        }
        let overloaded = Data(#"{"code":"MODEL_OVERLOADED"}"#.utf8)
        #expect(!VeniceStop.answered(429, overloaded, auth: keyAuth).isDefinitePreCharge)
        #expect(!VeniceStop.answered(503, Data(), auth: keyAuth).isDefinitePreCharge)
        #expect(!VeniceStop.midway(.overloaded).isDefinitePreCharge)
        #expect(!VeniceStop.midway(.tooManyTokens).isDefinitePreCharge)
        #expect(!VeniceStop.midway(.contextLength).isDefinitePreCharge)
        #expect(!VeniceStop.midway(nil).isDefinitePreCharge)
        for (status, code) in [(403, "wallet_terms_required"), (403, "network_not_allowed"), (402, "venice_topup_pending"), (402, "no_wallet")] {
            #expect(Door.isDefinitePreChargeFailure(CloakDoor.Failure(status, code, "pre")))
        }
    }
}
