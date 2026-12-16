import Foundation

public struct WorkspaceStop: LocalizedError, Sendable {
    public let detail: String
    public init(_ detail: String) { self.detail = detail }
    public var errorDescription: String? { detail }
}

private final class AgentPipeIO: @unchecked Sendable {
    private static let maxFrameBytes = 8 * 1024 * 1024
    private let readQueue = DispatchQueue(label: "sh.regents.cloak.agent-pipe.read")
    private let writeQueue = DispatchQueue(label: "sh.regents.cloak.agent-pipe.write")
    private let stdinHandle: FileHandle
    private let stdoutHandle: FileHandle

    init(stdinHandle: FileHandle, stdoutHandle: FileHandle) {
        self.stdinHandle = stdinHandle
        self.stdoutHandle = stdoutHandle
    }

    func closeInput() {
        writeQueue.async {
            try? self.stdinHandle.close()
        }
    }

    func writeFrame(_ payload: Data) async throws {
        guard !payload.isEmpty, payload.count <= Self.maxFrameBytes else {
            throw WorkspaceStop("Local helper frame exceeded size limits.")
        }
        var header = UInt32(payload.count).bigEndian
        var framed = Data(bytes: &header, count: 4)
        framed.append(payload)
        let frameBytes = framed
        try await withCheckedThrowingContinuation { (cont: CheckedContinuation<Void, Error>) in
            writeQueue.async {
                do {
                    try self.stdinHandle.write(contentsOf: frameBytes)
                    cont.resume()
                } catch {
                    cont.resume(throwing: WorkspaceStop("The local helper disconnected."))
                }
            }
        }
    }

    func readFrame() async throws -> Data? {
        try await withCheckedThrowingContinuation { (cont: CheckedContinuation<Data?, Error>) in
            readQueue.async {
                do {
                    guard let header = try Self.readExact(4, from: self.stdoutHandle) else {
                        cont.resume(returning: nil)
                        return
                    }
                    let len = Int(
                        (UInt32(header[0]) << 24)
                            | (UInt32(header[1]) << 16)
                            | (UInt32(header[2]) << 8)
                            | UInt32(header[3])
                    )
                    guard len > 0, len <= Self.maxFrameBytes else {
                        cont.resume(throwing: WorkspaceStop("The local helper sent an invalid frame size."))
                        return
                    }
                    guard let body = try Self.readExact(len, from: self.stdoutHandle) else {
                        cont.resume(throwing: WorkspaceStop("The local helper disconnected mid-frame."))
                        return
                    }
                    cont.resume(returning: body)
                } catch {
                    cont.resume(throwing: WorkspaceStop("The local helper stopped unexpectedly."))
                }
            }
        }
    }

    private static func readExact(_ count: Int, from handle: FileHandle) throws -> Data? {
        var out = Data()
        out.reserveCapacity(count)
        while out.count < count {
            guard let chunk = try handle.read(upToCount: count - out.count), !chunk.isEmpty else {
                return out.isEmpty ? nil : nil
            }
            out.append(chunk)
        }
        return out
    }
}

/// Runs one isolated `cloak-agent --profile select_passages` helper under zero-network,
/// zero-write macOS Seatbelt confinement over inherited stdio pipes.
@MainActor
public final class LocalWorkspaceAgent {
    private let process = Process()
    private var pipeIO: AgentPipeIO?
    private var revoked = false

    public init() {}

    public func cancel() {
        revoked = true
        if process.isRunning {
            let pid = process.processIdentifier
            process.terminate()
            if pid > 0 {
                DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + 2) {
                    if kill(pid, 0) == 0 { _ = kill(pid, SIGKILL) }
                }
            }
        }
        pipeIO?.closeInput()
    }

    /// Strict zero-network, zero-writable-path macOS Seatbelt profile for `cloak-agent`.
    nonisolated public static func confinement() -> String {
        """
        (version 1)
        (deny default)
        (import "dyld-support.sb")
        (allow syscall*)
        (allow process-exec (literal (param "HELPER")))
        (allow signal (target self))
        (allow sysctl-read)
        (allow file-read-metadata file-test-existence
            (path-ancestors (param "HELPER"))
            (path-ancestors "/usr/share") (path-ancestors "/System/Library")
            (literal "/var") (literal "/tmp") (literal "/dev") (literal "/etc"))
        (allow file-read* file-map-executable
            (subpath "/System/Library") (subpath "/usr/lib") (subpath "/usr/share")
            (subpath "/Library/Apple/System") (subpath "/private/var/db/dyld")
            (literal "/dev/random") (literal "/dev/urandom") (literal "/dev/null")
            (literal (param "PARENT")) (literal (param "HELPER")))
        (allow file-write* (literal "/dev/null"))
        """
    }

    private static func physicalPath(_ url: URL) throws -> String {
        guard let pointer = realpath(url.path, nil) else { throw CocoaError(.fileNoSuchFile) }
        defer { free(pointer) }
        return String(cString: pointer)
    }

    private struct ObservedCall {
        let callId: String
        let name: String
        let arguments: Any
    }

    private static func extractObservedToolCalls(from completionData: Data) throws -> [ObservedCall] {
        guard let obj = try? JSONSerialization.jsonObject(with: completionData) as? [String: Any],
              let choices = obj["choices"] as? [[String: Any]],
              let message = choices.first?["message"] as? [String: Any],
              let calls = message["tool_calls"] as? [[String: Any]],
              !calls.isEmpty else {
            return []
        }
        var out: [ObservedCall] = []
        var seenIds = Set<String>()
        for call in calls {
            guard let callId = call["id"] as? String, !callId.isEmpty,
                  let fn = call["function"] as? [String: Any],
                  let name = fn["name"] as? String else {
                throw WorkspaceStop("The model emitted a malformed tool call.")
            }
            guard seenIds.insert(callId).inserted else {
                throw WorkspaceStop("The model emitted duplicate tool call identifiers.")
            }
            let rawArgs = (fn["arguments"] as? String) ?? "{}"
            let parsedArgs = (try? JSONSerialization.jsonObject(with: Data(rawArgs.utf8))) ?? [String: Any]()
            out.append(ObservedCall(callId: callId, name: name, arguments: parsedArgs))
        }
        return out
    }

    private static func jsonValuesEqual(_ lhs: Any, _ rhs: Any) -> Bool {
        guard JSONSerialization.isValidJSONObject(lhs), JSONSerialization.isValidJSONObject(rhs),
              let a = try? JSONSerialization.data(withJSONObject: lhs, options: [.sortedKeys]),
              let b = try? JSONSerialization.data(withJSONObject: rhs, options: [.sortedKeys]) else {
            return false
        }
        return a == b
    }

    public func select(
        question: String,
        model: String,
        count: Int,
        helper: URL,
        valid: @escaping @MainActor () throws -> Void,
        passages: @escaping @MainActor () async throws -> Data,
        complete: @escaping @MainActor (Data) async throws -> Data
    ) async throws -> [Int] {
        try valid()
        let trimmedQuestion = question.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !revoked, !trimmedQuestion.isEmpty, trimmedQuestion.utf8.count <= 32_768,
              (1...24).contains(count),
              (try? helper.resourceValues(forKeys: [.isSymbolicLinkKey]).isSymbolicLink) == false,
              FileManager.default.isExecutableFile(atPath: helper.path) else {
            throw WorkspaceStop("The internal workspace helper or its sources are unavailable.")
        }

        let binPath = try Self.physicalPath(helper)
        let binURL = URL(filePath: binPath)
        let parentPath = binURL.deletingLastPathComponent().path
        let inPipe = Pipe()
        let outPipe = Pipe()
        let io = AgentPipeIO(stdinHandle: inPipe.fileHandleForWriting, stdoutHandle: outPipe.fileHandleForReading)
        pipeIO = io

        process.executableURL = URL(fileURLWithPath: "/usr/bin/sandbox-exec")
        process.currentDirectoryURL = binURL.deletingLastPathComponent()
        process.arguments = [
            "-D", "HELPER=\(binPath)",
            "-D", "PARENT=\(parentPath)",
            "-p", Self.confinement(),
            binPath,
            "--profile", "select_passages",
        ]
        process.environment = [
            "LANG": "en_US.UTF-8",
            "__CF_USER_TEXT_ENCODING": String(format: "0x%x:0x08000100:0x0", geteuid()),
        ]
        process.standardInput = inPipe
        process.standardOutput = outPipe
        process.standardError = FileHandle.nullDevice

        defer { cancel() }
        return try await withTaskCancellationHandler {
            try valid()
            try process.run()
            try? inPipe.fileHandleForReading.close()
            try? outPipe.fileHandleForWriting.close()

            let clock = Task { [weak self] in
                try await Task.sleep(for: .seconds(120))
                self?.cancel()
            }
            defer { clock.cancel() }

            let sessionId = "psess_\(UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased())"
            let runId = "prun_\(UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased())"
            var hostSeq: UInt64 = 0
            var lastWorkerSeq: UInt64 = 0

            func sendEnvelope(_ fields: [String: Any], runId optRunId: String? = nil) async throws {
                hostSeq += 1
                var payload = fields
                payload["version"] = 1
                payload["session_id"] = sessionId
                payload["seq"] = hostSeq
                if let optRunId { payload["run_id"] = optRunId }
                let data = try JSONSerialization.data(withJSONObject: payload)
                try await io.writeFrame(data)
            }

            func nextWorkerFrame(expectRunId: String?) async throws -> [String: Any] {
                guard let data = try await io.readFrame() else {
                    throw WorkspaceStop("The local helper exited before finishing passage selection.")
                }
                guard let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                      (obj["version"] as? Int) == 1,
                      (obj["session_id"] as? String) == sessionId,
                      let seq = (obj["seq"] as? NSNumber)?.uint64Value, seq > lastWorkerSeq else {
                    throw WorkspaceStop("The local helper sent an invalid protocol frame.")
                }
                let frameKind = obj["kind"] as? String ?? ""
                let runScopedKinds: Set<String> = [
                    "model_request", "tool_request", "progress", "answer", "turn_ended", "cancel_ack",
                ]
                if let expectRunId {
                    let gotRunId = obj["run_id"] as? String
                    if runScopedKinds.contains(frameKind) {
                        guard gotRunId == expectRunId else {
                            throw WorkspaceStop("The local helper sent a missing or out-of-run frame.")
                        }
                    } else if let gotRunId, gotRunId != expectRunId {
                        throw WorkspaceStop("The local helper sent an out-of-run frame.")
                    }
                }
                lastWorkerSeq = seq
                return obj
            }

            let helloId = "phello_\(UUID().uuidString.lowercased())"
            try await sendEnvelope([
                "kind": "hello",
                "request_id": helloId,
                "profile": "select_passages",
                "model_label": model,
                "max_tool_calls": 2,
            ])

            let ready = try await nextWorkerFrame(expectRunId: nil)
            guard (ready["kind"] as? String) == "ready",
                  (ready["request_id"] as? String) == helloId,
                  (ready["profile"] as? String) == "select_passages",
                  let caps = ready["capabilities"] as? [String: Any],
                  (caps["tools"] as? [String]) == ["read_passages"] else {
                throw WorkspaceStop("The local helper handshake failed.")
            }

            try valid()
            try await sendEnvelope([
                "kind": "turn",
                "request_id": "pturn_\(UUID().uuidString.lowercased())",
                "prompt": trimmedQuestion,
                "passage_count": count,
            ], runId: runId)

            var observedCalls: [ObservedCall] = []
            var usedCallIds = Set<String>()
            var modelCalls = 0
            var readSources = false

            while true {
                try Task.checkCancellation()
                try valid()
                let frame = try await nextWorkerFrame(expectRunId: runId)
                try Task.checkCancellation()
                try valid()
                let kind = frame["kind"] as? String ?? ""

                switch kind {
                case "model_request":
                    guard modelCalls < 8,
                          let requestId = frame["request_id"] as? String,
                          (frame["endpoint_path"] as? String) == "/v1/responses",
                          let rawBody = frame["body"],
                          JSONSerialization.isValidJSONObject(rawBody),
                          let bodyData = try? JSONSerialization.data(withJSONObject: rawBody) else {
                        throw WorkspaceStop("The local helper sent an unsupported model request.")
                    }
                    modelCalls += 1
                    let translated = try Responses.translateRequest([UInt8](bodyData))
                    var openAIBytes = Data(translated.openAIBytes)
                    if var reqObj = try? JSONSerialization.jsonObject(with: openAIBytes) as? [String: Any] {
                        reqObj["parallel_tool_calls"] = false
                        if let patched = try? JSONSerialization.data(withJSONObject: reqObj) {
                            openAIBytes = patched
                        }
                    }
                    let completion = try await complete(openAIBytes)
                    try Task.checkCancellation()
                    try valid()
                    observedCalls = try Self.extractObservedToolCalls(from: completion)
                    let http = try Responses.answer(
                        completion,
                        requestedModel: translated.requestedModel,
                        streaming: translated.streaming
                    )
                    try await sendEnvelope([
                        "kind": "model_result",
                        "request_id": requestId,
                        "status": http.status,
                        "content_type": http.type,
                        "body": String(decoding: http.body, as: UTF8.self),
                    ], runId: runId)

                case "tool_request":
                    guard !readSources,
                          let requestId = frame["request_id"] as? String,
                          let callId = frame["call_id"] as? String,
                          let toolName = frame["tool_name"] as? String,
                          toolName == "read_passages",
                          let arguments = frame["arguments"] else {
                        throw WorkspaceStop("The local helper attempted an unauthorized tool call.")
                    }
                    let rawCallId = callId.split(separator: "|", maxSplits: 1).first.map(String.init) ?? callId
                    guard usedCallIds.insert(rawCallId).inserted,
                          let matched = observedCalls.first(where: { $0.callId == rawCallId }),
                          matched.name == toolName,
                          Self.jsonValuesEqual(matched.arguments, arguments) else {
                        throw WorkspaceStop("The tool request did not match an observed model tool call.")
                    }
                    try valid()
                    let passageBytes = try await passages()
                    try Task.checkCancellation()
                    try valid()
                    readSources = true
                    try await sendEnvelope([
                        "kind": "tool_result",
                        "request_id": requestId,
                        "call_id": callId,
                        "tool_name": toolName,
                        "ok": true,
                        "output": String(decoding: passageBytes, as: UTF8.self),
                        "staged_proposal": false,
                    ], runId: runId)

                case "progress", "answer":
                    continue

                case "turn_ended":
                    let status = frame["status"] as? String ?? ""
                    let idle = (frame["idle"] as? Bool) ?? false
                    guard status == "completed", idle else {
                        let msg = (frame["error"] as? [String: Any])?["message"] as? String
                            ?? "The selected model could not complete the source lookup."
                        throw WorkspaceStop(msg)
                    }
                    try valid()
                    guard !revoked, !Task.isCancelled else {
                        throw WorkspaceStop("The local run stopped. Check your selected mode, model and sources, then try again.")
                    }
                    guard readSources,
                          let rawIds = frame["selected_passages"] as? [Int],
                          rawIds.count <= count,
                          Set(rawIds).count == rawIds.count,
                          rawIds.allSatisfy({ (1...count).contains($0) }) else {
                        throw WorkspaceStop("The model did not select verified source passages.")
                    }
                    try? await sendEnvelope([
                        "kind": "close",
                        "request_id": "pclose_\(UUID().uuidString.lowercased())",
                    ])
                    return rawIds

                case "failed":
                    let msg = (frame["error"] as? [String: Any])?["message"] as? String
                        ?? "The local helper failed during source selection."
                    throw WorkspaceStop(msg)

                default:
                    throw WorkspaceStop("The local helper sent an unknown message kind.")
                }
            }
        } onCancel: {
            Task { @MainActor in self.cancel() }
        }
    }
}
