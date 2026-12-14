import CloakFFI
import Foundation
import Synchronization

public extension URLSession {
    /// Streams an OpenAI-compatible loopback SSE response through Rust `local_text_stream`
    /// or falls back cleanly to a bounded buffered HTTP body (<= 16 MiB), with redirects disabled.
    func cloakStreamOrBufferLoopback(
        for request: URLRequest,
        model: String,
        allowTools: Bool,
        onPartial: (@Sendable (String) -> Void)? = nil,
        nonHTTPError: @escaping @Sendable () -> any Error = { URLError(.badServerResponse) }
    ) async throws -> CloakLoopbackStreamDelegate.Outcome {
        try await cloakRunDataTask(
            for: request,
            makeDelegate: {
                CloakLoopbackStreamDelegate(
                    model: model,
                    allowTools: allowTools,
                    onPartial: onPartial,
                    nonHTTPError: nonHTTPError,
                    continuation: $0
                )
            },
            onCancelled: { $0.finish(.failure(CancellationError())) }
        )
    }
}

/// Shared WHATWG-compliant loopback SSE / bounded JSON stream delegate backed by Rust
/// `local_text_stream` FFI, used by both external `LocalServerDiscovery` and managed `mlx-serve`.
public final class CloakLoopbackStreamDelegate: NSObject, URLSessionDataDelegate, Sendable {
    public enum Outcome: Sendable {
        case sseComplete(Data)
        case buffered(Data, HTTPURLResponse)
    }

    private struct ToolCallWire: Decodable {
        struct Fn: Decodable { let name, arguments: String }
        let id, type: String
        let function: Fn
    }

    private struct Delta: Decodable {
        let model, text, thinking, finish: String?
        let toolCalls: [ToolCallWire]?
    }

    private enum Mode {
        case undecided
        case buffered(HTTPURLResponse, Data)
        case sse(
            parser: CloakFFIHandle,
            event: Data,
            observedModel: String?,
            text: String,
            thinking: String,
            emptyLine: Bool,
            prevWasCR: Bool
        )
    }

    private struct State {
        var mode: Mode = .undecided
        var continuation: CheckedContinuation<Outcome, any Error>?
    }

    public static let maxBufferedBytes = 16 * 1024 * 1024
    public static let maxSSEEventBytes = 4 * 1024 * 1024

    private let model: String
    private let allowTools: Bool
    private let onPartial: (@Sendable (String) -> Void)?
    private let nonHTTPError: @Sendable () -> any Error
    private let state: Mutex<State>

    public init(
        model: String,
        allowTools: Bool,
        onPartial: (@Sendable (String) -> Void)?,
        nonHTTPError: @escaping @Sendable () -> any Error = { URLError(.badServerResponse) },
        continuation: CheckedContinuation<Outcome, any Error>
    ) {
        self.model = model
        self.allowTools = allowTools
        self.onPartial = onPartial
        self.nonHTTPError = nonHTTPError
        self.state = Mutex(State(continuation: continuation))
    }

    public func finish(_ result: Result<Outcome, any Error>) {
        let (cont, parserToClose): (CheckedContinuation<Outcome, any Error>?, CloakFFIHandle?) = state.withLock { s in
            let parser: CloakFFIHandle? = if case .sse(let p, _, _, _, _, _, _) = s.mode { p } else { nil }
            let c = s.continuation
            s.continuation = nil
            s.mode = .undecided
            return (c, parser)
        }
        parserToClose?.close()
        cont?.resume(with: result)
    }

    public func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest,
        completionHandler: @escaping @Sendable (URLRequest?) -> Void
    ) {
        completionHandler(nil)
    }

    public func urlSession(
        _ session: URLSession,
        dataTask: URLSessionDataTask,
        didReceive response: URLResponse,
        completionHandler: @escaping @Sendable (URLSession.ResponseDisposition) -> Void
    ) {
        guard let http = response as? HTTPURLResponse else {
            finish(.failure(nonHTTPError()))
            completionHandler(.cancel)
            return
        }
        if (200...299).contains(http.statusCode), http.mimeType?.lowercased() == "text/event-stream" {
            // Check active before allocating FFI handle; close deterministically if cancelled concurrently (SM-8).
            guard state.withLock({ $0.continuation != nil }) else {
                completionHandler(.cancel)
                return
            }
            struct OpenConfig: Encodable { let model: String; let allowTools: Bool }
            do {
                let parser = try CloakFFIHandle(kind: "local_text_stream", config: OpenConfig(model: model, allowTools: allowTools))
                let active = state.withLock { s -> Bool in
                    guard s.continuation != nil else { return false }
                    s.mode = .sse(parser: parser, event: Data(), observedModel: nil, text: "", thinking: "", emptyLine: true, prevWasCR: false)
                    return true
                }
                if !active { parser.close() }
                completionHandler(active ? .allow : .cancel)
            } catch {
                finish(.failure(error))
                completionHandler(.cancel)
            }
            return
        }
        if response.expectedContentLength > Int64(Self.maxBufferedBytes) {
            finish(.failure(URLError(.dataLengthExceedsMaximum)))
            completionHandler(.cancel)
            return
        }
        let active = state.withLock { s -> Bool in
            guard s.continuation != nil else { return false }
            s.mode = .buffered(http, Data())
            return true
        }
        completionHandler(active ? .allow : .cancel)
    }

    public func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive chunk: Data) {
        let action: (partial: String?, outcome: Result<Outcome, any Error>?, closeParser: CloakFFIHandle?) = state.withLock { s in
            guard s.continuation != nil else { return (nil, nil, nil) }
            let current = s.mode
            s.mode = .undecided
            switch current {
            case .undecided:
                return (nil, nil, nil)
            case .buffered(let http, var data):
                if data.count + chunk.count > Self.maxBufferedBytes {
                    return (nil, .failure(URLError(.dataLengthExceedsMaximum)), nil)
                }
                data.append(chunk)
                s.mode = .buffered(http, data)
                return (nil, nil, nil)
            case .sse(let parser, var event, var observedModel, var text, var thinking, var emptyLine, var prevWasCR):
                var latestPartial: String?
                for byte in chunk {
                    // Normalize \r\n, \n, and bare \r per WHATWG SSE spec (SM-8).
                    if byte == 10 && prevWasCR {
                        prevWasCR = false
                        continue
                    }
                    let isEOL = (byte == 10 || byte == 13)
                    prevWasCR = (byte == 13)
                    event.append(isEOL ? 10 : byte)
                    if event.count > Self.maxSSEEventBytes {
                        return (latestPartial, .failure(URLError(.dataLengthExceedsMaximum)), parser)
                    }
                    if !isEOL { emptyLine = false; continue }
                    if !emptyLine { emptyLine = true; continue }
                    do {
                        let (partial, payload) = try Self.pushSSEEvent(
                            parser: parser, event: &event, observedModel: &observedModel, text: &text, thinking: &thinking
                        )
                        if let partial { latestPartial = partial }
                        if let payload { return (latestPartial, .success(.sseComplete(payload)), parser) }
                    } catch {
                        return (latestPartial, .failure(error), parser)
                    }
                }
                s.mode = .sse(parser: parser, event: event, observedModel: observedModel, text: text, thinking: thinking, emptyLine: emptyLine, prevWasCR: prevWasCR)
                return (latestPartial, nil, nil)
            }
        }
        action.closeParser?.close()
        if let partial = action.partial { onPartial?(partial) }
        if let outcome = action.outcome {
            finish(outcome)
            dataTask.cancel()
        }
    }

    public func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: (any Error)?) {
        if let error {
            finish(.failure((error as? URLError)?.code == .cancelled ? CancellationError() : error))
            return
        }
        let result: (partial: String?, outcome: Result<Outcome, any Error>, closeParser: CloakFFIHandle?) = state.withLock { s in
            let current = s.mode
            s.mode = .undecided
            switch current {
            case .buffered(let http, let data):
                return (nil, .success(.buffered(data, http)), nil)
            case .sse(let parser, var event, var observedModel, var text, var thinking, _, _):
                if !event.isEmpty {
                    let suffix: [UInt8] = event.last == 10 ? [10] : [10, 10]
                    if event.count + suffix.count > Self.maxSSEEventBytes {
                        return (nil, .failure(URLError(.dataLengthExceedsMaximum)), parser)
                    }
                    event.append(contentsOf: suffix)
                    do {
                        let (partial, payload) = try Self.pushSSEEvent(
                            parser: parser, event: &event, observedModel: &observedModel, text: &text, thinking: &thinking
                        )
                        if let payload { return (partial, .success(.sseComplete(payload)), parser) }
                        return (partial, .failure(URLError(.networkConnectionLost)), parser)
                    } catch {
                        return (nil, .failure(error), parser)
                    }
                }
                return (nil, .failure(URLError(.networkConnectionLost)), parser)
            case .undecided:
                return (nil, .failure(URLError(.networkConnectionLost)), nil)
            }
        }
        result.closeParser?.close()
        if let partial = result.partial { onPartial?(partial) }
        finish(result.outcome)
    }

    private static func pushSSEEvent(
        parser: CloakFFIHandle, event: inout Data, observedModel: inout String?, text: inout String, thinking: inout String
    ) throws -> (partial: String?, completed: Data?) {
        let delta: Delta = try parser.call("push", params: ["chunkBase64": event.base64EncodedString()])
        event.removeAll(keepingCapacity: true)
        if let m = delta.model, !m.isEmpty { observedModel = observedModel ?? m }
        if let reason = delta.thinking { thinking += reason }
        var partial: String?
        if let piece = delta.text { text += piece; partial = text }
        if let finish = delta.finish {
            return (partial, try makeCompletion(model: observedModel, text: text, thinking: thinking, toolCalls: delta.toolCalls ?? [], finish: finish))
        }
        return (partial, nil)
    }

    private static func makeCompletion(model: String?, text: String, thinking: String, toolCalls: [ToolCallWire], finish: String) throws -> Data {
        var message: [String: Any] = ["role": "assistant", "content": text]
        if !thinking.isEmpty { message["reasoning_content"] = thinking }
        if !toolCalls.isEmpty {
            message["tool_calls"] = toolCalls.map { tc -> [String: Any] in
                ["id": tc.id, "type": tc.type, "function": ["name": tc.function.name, "arguments": tc.function.arguments]]
            }
        }
        let choice: [String: Any] = ["index": 0, "message": message, "finish_reason": finish]
        var root: [String: Any] = ["choices": [choice]]
        if let model, !model.isEmpty { root["model"] = model }
        return try JSONSerialization.data(withJSONObject: root)
    }
}
