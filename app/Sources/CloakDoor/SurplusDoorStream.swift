import CloakChat
import Foundation

/// Incremental SSE line framing + live text/reasoning PII alias restoration for Surplus CloakDoor streaming.
/// Never mutates `delta.tool_calls` arguments so placeholder tokens stay intact in structured tool payloads.
public struct SurplusDoorSSEFilter: Sendable {
    public enum LimitError: Error, Sendable, Equatable { case lineTooLong }
    public static let maxLineBytes = 1 << 20

    private var line = Data()
    private var eventLines: [String] = []
    private var contentUnscrubber: StreamingUnscrubber?
    private var reasoningUnscrubber: StreamingUnscrubber?

    public private(set) var restoredCount = 0
    public private(set) var sawDone = false
    public private(set) var sawOutput = false
    public private(set) var finishReason: String?
    public private(set) var observedModel: String?
    public private(set) var usageJSON: Data?
    public private(set) var inlineBuyerCostMicro: UInt64?
    public private(set) var inlineListCostMicro: UInt64?

    public init(redactionMap: RedactionMap?) {
        if let map = redactionMap, !map.isEmpty {
            self.contentUnscrubber = StreamingUnscrubber(map: map)
            self.reasoningUnscrubber = StreamingUnscrubber(map: map)
        }
    }

    public mutating func push(_ bytes: Data) throws(LimitError) -> Data {
        var out = Data()
        var cursor = bytes.startIndex
        while cursor < bytes.endIndex {
            let nl = bytes[cursor...].firstIndex(of: 0x0a)
            let end = nl ?? bytes.endIndex
            guard line.count + bytes.distance(from: cursor, to: end) <= Self.maxLineBytes else {
                line.removeAll(); eventLines.removeAll(); throw .lineTooLong
            }
            line.append(bytes[cursor..<end])
            guard let nl else { break }
            if line.last == 0x0d { line.removeLast() }
            let text = String(decoding: line, as: UTF8.self)
            line.removeAll(keepingCapacity: true)
            if text.isEmpty {
                if !eventLines.isEmpty {
                    let payload = eventLines.joined(separator: "\n")
                    eventLines.removeAll(keepingCapacity: true)
                    handleEvent(payload, into: &out)
                }
            } else if text.hasPrefix("data:") {
                let v = text.dropFirst(5)
                eventLines.append(String(v.hasPrefix(" ") ? v.dropFirst() : v))
            }
            cursor = bytes.index(after: nl)
        }
        return out
    }

    public mutating func finishEOF() -> Data {
        var out = Data()
        if !line.isEmpty {
            if line.last == 0x0d { line.removeLast() }
            let text = String(decoding: line, as: UTF8.self)
            line.removeAll(keepingCapacity: true)
            if text.hasPrefix("data:") {
                let v = text.dropFirst(5)
                eventLines.append(String(v.hasPrefix(" ") ? v.dropFirst() : v))
            }
        }
        if !eventLines.isEmpty {
            let payload = eventLines.joined(separator: "\n")
            eventLines.removeAll(keepingCapacity: true)
            handleEvent(payload, into: &out)
        }
        if !sawDone { flushTails(into: &out) }
        return out
    }

    private mutating func handleEvent(_ payload: String, into out: inout Data) {
        if sawDone { return }
        if payload == "[DONE]" {
            sawDone = true
            flushTails(into: &out)
            out.append(contentsOf: "data: [DONE]\n\n".utf8)
            return
        }
        guard var root = (try? JSONSerialization.jsonObject(with: Data(payload.utf8))) as? [String: Any] else {
            out.append(contentsOf: "data: \(payload)\n\n".utf8)
            return
        }
        if let m = root["model"] as? String, !m.isEmpty { observedModel = m }
        if let usage = root["usage"] as? [String: Any] {
            if let uData = try? JSONSerialization.data(withJSONObject: ["usage": usage], options: [.withoutEscapingSlashes]) {
                usageJSON = uData
            }
            if let b = Self.uint64Value(usage["buyer_cost_micro"]) { inlineBuyerCostMicro = b }
            if let l = Self.uint64Value(usage["list_cost_micro"]) { inlineListCostMicro = l }
        }
        if let b = Self.uint64Value(root["buyer_cost_micro"]) { inlineBuyerCostMicro = b }
        if let l = Self.uint64Value(root["list_cost_micro"]) { inlineListCostMicro = l }

        let unscrubActive = contentUnscrubber != nil || reasoningUnscrubber != nil
        var mutated = false
        if var choices = root["choices"] as? [[String: Any]] {
            for i in choices.indices {
                if let r = choices[i]["finish_reason"] as? String, !r.isEmpty { finishReason = r }
                guard var delta = choices[i]["delta"] as? [String: Any] else { continue }
                if let tc = delta["tool_calls"] as? [[String: Any]], !tc.isEmpty { sawOutput = true }
                if let content = delta["content"] as? String, !content.isEmpty {
                    sawOutput = true
                    if unscrubActive, var u = contentUnscrubber {
                        let (restored, count) = u.pushCounting(content)
                        contentUnscrubber = u; restoredCount += count
                        if restored != content { delta["content"] = restored; mutated = true }
                    }
                }
                if let reasoning = delta["reasoning_content"] as? String, !reasoning.isEmpty {
                    sawOutput = true
                    if unscrubActive, var u = reasoningUnscrubber {
                        let (restored, count) = u.pushCounting(reasoning)
                        reasoningUnscrubber = u; restoredCount += count
                        if restored != reasoning { delta["reasoning_content"] = restored; mutated = true }
                    }
                }
                choices[i]["delta"] = delta
            }
            if mutated { root["choices"] = choices }
        }
        if mutated, let encoded = try? JSONSerialization.data(withJSONObject: root, options: [.withoutEscapingSlashes]),
           let lineStr = String(data: encoded, encoding: .utf8) {
            out.append(contentsOf: "data: \(lineStr)\n\n".utf8)
        } else {
            out.append(contentsOf: "data: \(payload)\n\n".utf8)
        }
    }

    private mutating func flushTails(into out: inout Data) {
        var delta: [String: Any] = [:]
        if var u = contentUnscrubber {
            let (tail, count) = u.finishCounting()
            contentUnscrubber = u; restoredCount += count
            if !tail.isEmpty { delta["content"] = tail }
        }
        if var u = reasoningUnscrubber {
            let (tail, count) = u.finishCounting()
            reasoningUnscrubber = u; restoredCount += count
            if !tail.isEmpty { delta["reasoning_content"] = tail }
        }
        guard !delta.isEmpty else { return }
        let chunk: [String: Any] = [
            "object": "chat.completion.chunk",
            "model": observedModel ?? "",
            "choices": [["index": 0, "delta": delta, "finish_reason": NSNull()]],
        ]
        if let encoded = try? JSONSerialization.data(withJSONObject: chunk, options: [.withoutEscapingSlashes]),
           let str = String(data: encoded, encoding: .utf8) {
            out.append(contentsOf: "data: \(str)\n\n".utf8)
        }
    }

    private static func uint64Value(_ raw: Any?) -> UInt64? {
        if raw is Bool { return nil }
        if let u = raw as? UInt64 { return u }
        if let i = raw as? Int, i >= 0 { return UInt64(i) }
        if let s = raw as? String { return UInt64(s) }
        return nil
    }

    static func sanitizeHeaderValue(_ raw: String) -> String {
        raw.replacingOccurrences(of: "\r", with: "").replacingOccurrences(of: "\n", with: "")
    }

    static func sseResponseHead(headers: [(String, String)]) -> Data {
        var head = "HTTP/1.1 200 OK\r\n"
        let base: [(String, String)] = [
            ("Content-Type", "text/event-stream; charset=utf-8"),
            ("Cache-Control", "no-store"),
            ("X-Content-Type-Options", "nosniff"),
            ("X-Accel-Buffering", "no"),
            ("Transfer-Encoding", "chunked"),
            ("Connection", "close"),
        ]
        for (name, value) in base + headers {
            head += "\(name): \(sanitizeHeaderValue(value))\r\n"
        }
        return Data((head + "\r\n").utf8)
    }

    static func chunkedFrame(_ payload: Data) -> Data {
        guard !payload.isEmpty else { return Data() }
        var frame = Data("\(String(payload.count, radix: 16))\r\n".utf8)
        frame.append(payload)
        frame.append(contentsOf: "\r\n".utf8)
        return frame
    }

    static let chunkedEnd = Data("0\r\n\r\n".utf8)

    static func errorSSEFrame(code: String, message: String) -> Data {
        let obj: [String: Any] = ["error": ["code": code, "message": message]]
        let json = (try? JSONSerialization.data(withJSONObject: obj, options: [.withoutEscapingSlashes]))
            .flatMap { String(data: $0, encoding: .utf8) } ?? #"{"error":{"code":"surplus_stream_failed","message":"Surplus stream failed."}}"#
        return Data("data: \(json)\n\n".utf8)
    }
}

internal actor SurplusStreamSink {
    struct Summary: Sendable {
        let receipt: SurplusTurnReceipt?
        let usageJSON: Data?
        let restoredCount: Int
        let inlineBuyerCostMicro: UInt64?
        let fallbackResponse: HTTPResponse?
    }

    private var filter: SurplusDoorSSEFilter
    private let extraHeaders: [(String, String)]
    private let connection: any Link
    private let redactionMap: RedactionMap?
    private var headersSent = false
    private var isJSONFallback = false
    private var jsonBuffer = Data()
    private var initialReceipt: SurplusTurnReceipt?

    init(redactionMap: RedactionMap?, extraHeaders: [(String, String)], connection: any Link) {
        self.filter = SurplusDoorSSEFilter(redactionMap: redactionMap)
        self.extraHeaders = extraHeaders
        self.connection = connection
        self.redactionMap = redactionMap
    }

    func acceptHeaders(_ receipt: SurplusTurnReceipt, isJSON: Bool) async {
        initialReceipt = receipt
        isJSONFallback = isJSON
        guard !isJSON else { return }
        var hdrs = extraHeaders
        if let rid = receipt.requestID, !rid.isEmpty { hdrs.append(("X-Request-Id", rid)) }
        if let by = receipt.servedBy, !by.isEmpty { hdrs.append(("X-SI-Served-By", by)) }
        if let priv = receipt.privacyLevel, !priv.isEmpty { hdrs.append(("X-SI-Privacy-Level", priv)) }
        await connection.write(SurplusDoorSSEFilter.sseResponseHead(headers: hdrs), final: false)
        headersSent = true
    }

    func acceptChunk(_ data: Data) async throws {
        if isJSONFallback {
            guard jsonBuffer.count + data.count <= (4 << 20) else {
                throw Failure(502, "invalid_upstream_response", "Surplus response exceeded 4 MiB.")
            }
            jsonBuffer.append(data)
            return
        }
        let transformed: Data
        do {
            transformed = try filter.push(data)
        } catch {
            throw Failure(502, "surplus_stream_failed", "Surplus stream line exceeded safety limit.")
        }
        if !transformed.isEmpty {
            await connection.write(SurplusDoorSSEFilter.chunkedFrame(transformed), final: false)
        }
    }

    func validateEOF() async throws {
        if isJSONFallback { return }
        let tail = filter.finishEOF()
        if !tail.isEmpty {
            await connection.write(SurplusDoorSSEFilter.chunkedFrame(tail), final: false)
        }
        guard filter.sawDone else {
            throw Failure(502, "surplus_stream_failed", "Surplus stream ended before completion.")
        }
    }

    func finishSuccess(finalReceipt: SurplusTurnReceipt) async throws -> Summary {
        if isJSONFallback {
            var body = jsonBuffer
            var restored = 0
            if let map = redactionMap, !map.isEmpty {
                let (r, c) = PrivacyShield.restoreCompletionJSON(body, map: map)
                body = r; restored = c
            }
            var response = try Asked.answer(body, streaming: true)
            response.headers.append(contentsOf: extraHeaders)
            return Summary(receipt: finalReceipt, usageJSON: body, restoredCount: restored, inlineBuyerCostMicro: finalReceipt.buyerCostMicro, fallbackResponse: response)
        }
        await connection.write(SurplusDoorSSEFilter.chunkedEnd, final: true)
        connection.cancel()
        let merged = SurplusTurnReceipt(
            requestID: finalReceipt.requestID ?? initialReceipt?.requestID,
            servedBy: finalReceipt.servedBy ?? initialReceipt?.servedBy,
            providerFamily: finalReceipt.providerFamily ?? initialReceipt?.providerFamily,
            privacyLevel: finalReceipt.privacyLevel ?? initialReceipt?.privacyLevel,
            attempts: finalReceipt.attempts ?? initialReceipt?.attempts,
            routingDecisionMs: finalReceipt.routingDecisionMs ?? initialReceipt?.routingDecisionMs,
            buyerCostMicro: filter.inlineBuyerCostMicro ?? finalReceipt.buyerCostMicro ?? initialReceipt?.buyerCostMicro,
            listCostMicro: filter.inlineListCostMicro ?? finalReceipt.listCostMicro ?? initialReceipt?.listCostMicro,
            adaptedParams: finalReceipt.adaptedParams ?? initialReceipt?.adaptedParams,
            paymentTxHash: finalReceipt.paymentTxHash ?? initialReceipt?.paymentTxHash,
            modelRequested: finalReceipt.modelRequested,
            timestamp: finalReceipt.timestamp
        )
        return Summary(receipt: merged, usageJSON: filter.usageJSON, restoredCount: filter.restoredCount, inlineBuyerCostMicro: merged.buyerCostMicro, fallbackResponse: nil)
    }

    func finishFailure(_ error: Failure) async -> Bool {
        if headersSent {
            let tail = filter.finishEOF()
            if !tail.isEmpty {
                await connection.write(SurplusDoorSSEFilter.chunkedFrame(tail), final: false)
            }
            await connection.write(SurplusDoorSSEFilter.chunkedFrame(SurplusDoorSSEFilter.errorSSEFrame(code: error.code, message: error.message)), final: false)
            await connection.write(SurplusDoorSSEFilter.chunkedEnd, final: true)
            connection.cancel()
        }
        return headersSent
    }
}

/// Incremental SSE sink for NEAR AI E2EE v4 authenticated streaming over CloakDoor.
/// Lazily writes HTTP 200 SSE headers on the first authenticated chunk so pre-send errors
/// still return exact HTTP JSON status codes, and emits `[DONE]` only after `encrypted_end`
/// and `/v1/signature/{id}` pass.
internal actor NearStreamSink {
    struct Summary: Sendable {
        let usageJSON: Data?
        let restoredCount: Int
    }

    private var filter: SurplusDoorSSEFilter
    private let extraHeaders: [(String, String)]
    private let connection: any Link
    private var headersSent = false

    init(redactionMap: RedactionMap?, extraHeaders: [(String, String)], connection: any Link) {
        self.filter = SurplusDoorSSEFilter(redactionMap: redactionMap)
        self.extraHeaders = extraHeaders
        self.connection = connection
    }

    func acceptChunkJSON(_ chunkJSON: Data) async throws {
        if !headersSent {
            await connection.write(SurplusDoorSSEFilter.sseResponseHead(headers: extraHeaders), final: false)
            headersSent = true
        }
        var line = Data("data: ".utf8)
        line.append(chunkJSON)
        line.append(contentsOf: "\n\n".utf8)
        let transformed: Data
        do {
            transformed = try filter.push(line)
        } catch {
            throw Failure(502, "near_stream_failed", "NEAR stream chunk exceeded safety limit.")
        }
        if !transformed.isEmpty {
            await connection.write(SurplusDoorSSEFilter.chunkedFrame(transformed), final: false)
        }
    }

    var didSendHeaders: Bool { headersSent }

    func finishSuccess() async throws -> Summary {
        guard headersSent else {
            throw Failure(502, "near_empty_reply", "NEAR returned an empty stream.")
        }
        let doneFrame = (try? filter.push(Data("data: [DONE]\n\n".utf8))) ?? Data("data: [DONE]\n\n".utf8)
        if !doneFrame.isEmpty {
            await connection.write(SurplusDoorSSEFilter.chunkedFrame(doneFrame), final: false)
        }
        await connection.write(SurplusDoorSSEFilter.chunkedEnd, final: true)
        connection.cancel()
        return Summary(usageJSON: filter.usageJSON, restoredCount: filter.restoredCount)
    }

    func finishFailure(_ error: Failure) async -> Bool {
        if headersSent {
            let tail = filter.finishEOF()
            if !tail.isEmpty {
                await connection.write(SurplusDoorSSEFilter.chunkedFrame(tail), final: false)
            }
            await connection.write(SurplusDoorSSEFilter.chunkedFrame(SurplusDoorSSEFilter.errorSSEFrame(code: error.code, message: error.message)), final: false)
            await connection.write(SurplusDoorSSEFilter.chunkedEnd, final: true)
            connection.cancel()
        }
        return headersSent
    }
}
