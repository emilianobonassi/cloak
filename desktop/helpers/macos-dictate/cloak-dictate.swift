import AVFoundation
import Darwin
import Foundation
import Speech

private func writeStdout(_ line: String) {
    if let data = line.data(using: .utf8) {
        FileHandle.standardOutput.write(data)
    }
    fflush(stdout)
}

private func writeStderr(_ message: String) {
    let text = message.hasSuffix("\n") ? message : "\(message)\n"
    if let data = text.data(using: .utf8) {
        FileHandle.standardError.write(data)
    }
    fflush(stderr)
}

private func failAndExit(_ message: String, code: Int32 = 1) -> Never {
    writeStderr(message)
    exit(code)
}

private func sanitizeSingleLine(_ text: String) -> String {
    text
        .replacingOccurrences(of: "\r\n", with: " ")
        .replacingOccurrences(of: "\n", with: " ")
        .replacingOccurrences(of: "\r", with: " ")
        .trimmingCharacters(in: .whitespacesAndNewlines)
}

private func stdinIsPipeOrSocket() -> Bool {
    var st = stat()
    guard fstat(STDIN_FILENO, &st) == 0 else {
        return false
    }
    let kind = st.st_mode & S_IFMT
    return kind == S_IFIFO || kind == S_IFSOCK
}

private func requestSpeechAuthorization() -> SFSpeechRecognizerAuthorizationStatus {
    let current = SFSpeechRecognizer.authorizationStatus()
    if current != .notDetermined {
        return current
    }
    let sem = DispatchSemaphore(value: 0)
    final class Box: @unchecked Sendable {
        var status: SFSpeechRecognizerAuthorizationStatus = .denied
    }
    let box = Box()
    SFSpeechRecognizer.requestAuthorization { status in
        box.status = status
        sem.signal()
    }
    _ = sem.wait(timeout: .now() + .seconds(30))
    return box.status
}

private func requestMicrophoneAuthorization() -> AVAuthorizationStatus {
    let current = AVCaptureDevice.authorizationStatus(for: .audio)
    if current != .notDetermined {
        return current
    }
    let sem = DispatchSemaphore(value: 0)
    final class Box: @unchecked Sendable {
        var granted = false
    }
    let box = Box()
    AVCaptureDevice.requestAccess(for: .audio) { granted in
        box.granted = granted
        sem.signal()
    }
    _ = sem.wait(timeout: .now() + .seconds(30))
    return box.granted ? .authorized : .denied
}

private func makeOnDeviceRecognizer() -> SFSpeechRecognizer {
    let preferred = SFSpeechRecognizer(locale: Locale.current)
    let fallback = SFSpeechRecognizer(locale: Locale(identifier: "en-US"))
    guard let recognizer = preferred ?? fallback else {
        failAndExit(
            "Apple Speech recognizer could not be initialized on this Mac.",
            code: 4
        )
    }
    guard recognizer.isAvailable else {
        failAndExit(
            "Apple Speech recognition is currently unavailable on this Mac. "
                + "Check Dictation in System Settings > Keyboard.",
            code: 4
        )
    }
    guard recognizer.supportsOnDeviceRecognition else {
        failAndExit(
            "On-device Apple Speech recognition is not installed for \(recognizer.locale.identifier). "
                + "Enable on-device Dictation in System Settings > Keyboard (Cloak never uploads cloud audio).",
            code: 4
        )
    }
    return recognizer
}

private func ensureSpeechAuthorized() {
    switch requestSpeechAuthorization() {
    case .authorized:
        return
    case .restricted:
        failAndExit(
            "Speech Recognition is restricted by macOS policy on this Mac.",
            code: 2
        )
    case .denied:
        failAndExit(
            "Speech Recognition permission was denied. Enable Speech Recognition for Cloak "
                + "in System Settings > Privacy & Security > Speech Recognition.",
            code: 2
        )
    case .notDetermined:
        failAndExit(
            "Speech Recognition permission request timed out or was not granted.",
            code: 2
        )
    @unknown default:
        failAndExit("Speech Recognition permission is unavailable on this Mac.", code: 2)
    }
}

private func ensureMicrophoneAuthorized() {
    switch requestMicrophoneAuthorization() {
    case .authorized:
        return
    case .restricted:
        failAndExit(
            "Microphone access is restricted by macOS policy on this Mac.",
            code: 3
        )
    case .denied, .notDetermined:
        failAndExit(
            "Microphone permission was denied. Enable Microphone access for Cloak "
                + "in System Settings > Privacy & Security > Microphone.",
            code: 3
        )
    @unknown default:
        failAndExit("Microphone access is unavailable on this Mac.", code: 3)
    }
}

private final class LiveStreamSession: @unchecked Sendable {
    private let stateQueue = DispatchQueue(label: "sh.regents.cloak.dictate.state")
    private let engine = AVAudioEngine()
    private let request = SFSpeechAudioBufferRecognitionRequest()
    private let recognizer: SFSpeechRecognizer
    private var task: SFSpeechRecognitionTask?
    private var configObserver: NSObjectProtocol?
    private var termSource: DispatchSourceSignal?
    private var intSource: DispatchSourceSignal?
    private var stopRequested = false
    private var finished = false
    private var emittedFinal = false
    private var lastTranscript = ""

    init(recognizer: SFSpeechRecognizer) {
        self.recognizer = recognizer
    }

    func start() {
        request.requiresOnDeviceRecognition = true
        request.shouldReportPartialResults = true
        if #available(macOS 13.0, *) {
            request.addsPunctuation = true
        }

        let inputNode = engine.inputNode
        let inputFormat = inputNode.outputFormat(forBus: 0)
        guard inputFormat.sampleRate > 0, inputFormat.channelCount > 0 else {
            failAndExit(
                "No active microphone input was found on this Mac. Check System Settings > Sound.",
                code: 4
            )
        }

        inputNode.removeTap(onBus: 0)
        let req = request
        inputNode.installTap(onBus: 0, bufferSize: 2048, format: inputFormat) { buffer, _ in
            req.append(buffer)
        }

        configObserver = NotificationCenter.default.addObserver(
            forName: .AVAudioEngineConfigurationChange,
            object: engine,
            queue: nil
        ) { [weak self] _ in
            self?.abortWithError(
                "Audio input device changed while dictating. Restart dictation to continue."
            )
        }

        installSignalAndEofHandlers()

        task = recognizer.recognitionTask(with: request) { [weak self] result, error in
            self?.handleRecognitionEvent(result: result, error: error)
        }

        engine.prepare()
        do {
            try engine.start()
        } catch {
            cleanupAudioLocked()
            failAndExit(
                "Could not start the microphone on this Mac: \(error.localizedDescription)",
                code: 4
            )
        }
    }

    private func installSignalAndEofHandlers() {
        signal(SIGTERM, SIG_IGN)
        signal(SIGINT, SIG_IGN)

        let term = DispatchSource.makeSignalSource(signal: SIGTERM, queue: stateQueue)
        term.setEventHandler { [weak self] in
            self?.requestCleanStopLocked()
        }
        term.resume()
        termSource = term

        let intr = DispatchSource.makeSignalSource(signal: SIGINT, queue: stateQueue)
        intr.setEventHandler { [weak self] in
            self?.requestCleanStopLocked()
        }
        intr.resume()
        intSource = intr

        if stdinIsPipeOrSocket() {
            DispatchQueue.global(qos: .utility).async { [weak self] in
                var buf = [UInt8](repeating: 0, count: 64)
                while true {
                    let n = Darwin.read(STDIN_FILENO, &buf, buf.count)
                    if n <= 0 {
                        if n < 0 && errno == EINTR {
                            continue
                        }
                        break
                    }
                }
                self?.stateQueue.async {
                    self?.requestCleanStopLocked()
                }
            }
        }
    }

    private func handleRecognitionEvent(result: SFSpeechRecognitionResult?, error: Error?) {
        stateQueue.async { [weak self] in
            guard let self, !self.finished else {
                return
            }
            if let result {
                let text = sanitizeSingleLine(result.bestTranscription.formattedString)
                if result.isFinal {
                    if !text.isEmpty {
                        writeStdout("FINAL: \(text)\n")
                        self.lastTranscript = text
                        self.emittedFinal = true
                    } else if !self.lastTranscript.isEmpty && !self.emittedFinal {
                        writeStdout("FINAL: \(self.lastTranscript)\n")
                        self.emittedFinal = true
                    }
                    self.finishAndExitLocked(code: 0)
                }
                if !text.isEmpty && text != self.lastTranscript {
                    writeStdout("PARTIAL: \(text)\n")
                    self.lastTranscript = text
                }
            }
            if let error {
                if self.stopRequested {
                    if !self.lastTranscript.isEmpty && !self.emittedFinal {
                        writeStdout("FINAL: \(self.lastTranscript)\n")
                        self.emittedFinal = true
                    }
                    self.finishAndExitLocked(code: 0)
                } else {
                    let desc = error.localizedDescription
                    writeStderr("On-device dictation stopped unexpectedly: \(desc)")
                    self.finishAndExitLocked(code: 1)
                }
            }
        }
    }

    private func requestCleanStopLocked() {
        guard !stopRequested, !finished else {
            return
        }
        stopRequested = true
        cleanupAudioLocked()
        request.endAudio()
        stateQueue.asyncAfter(deadline: .now() + .milliseconds(1500)) { [weak self] in
            guard let self, !self.finished else {
                return
            }
            if !self.lastTranscript.isEmpty && !self.emittedFinal {
                writeStdout("FINAL: \(self.lastTranscript)\n")
                self.emittedFinal = true
            }
            self.finishAndExitLocked(code: 0)
        }
    }

    private func abortWithError(_ message: String) {
        stateQueue.async { [weak self] in
            guard let self, !self.finished else {
                return
            }
            writeStderr(message)
            self.finishAndExitLocked(code: 1)
        }
    }

    private func cleanupAudioLocked() {
        if let obs = configObserver {
            NotificationCenter.default.removeObserver(obs)
            configObserver = nil
        }
        engine.inputNode.removeTap(onBus: 0)
        if engine.isRunning {
            engine.stop()
        }
    }

    private func finishAndExitLocked(code: Int32) -> Never {
        finished = true
        cleanupAudioLocked()
        task?.cancel()
        task = nil
        termSource?.cancel()
        intSource?.cancel()
        exit(code)
    }
}

private func transcribeWavFile(path: String) -> Never {
    let url = URL(fileURLWithPath: path)
    var isDir: ObjCBool = false
    guard FileManager.default.fileExists(atPath: url.path, isDirectory: &isDir),
        !isDir.boolValue
    else {
        failAndExit("WAV file was not found: \(path)", code: 5)
    }
    ensureSpeechAuthorized()
    let recognizer = makeOnDeviceRecognizer()
    let request = SFSpeechURLRecognitionRequest(url: url)
    request.requiresOnDeviceRecognition = true
    request.shouldReportPartialResults = false
    if #available(macOS 13.0, *) {
        request.addsPunctuation = true
    }

    let stateQueue = DispatchQueue(label: "sh.regents.cloak.dictate.wav")
    final class WavState: @unchecked Sendable {
        var done = false
        var best = ""
    }
    let state = WavState()
    let task = recognizer.recognitionTask(with: request) { result, error in
        stateQueue.async {
            guard !state.done else {
                return
            }
            if let result {
                let text = result.bestTranscription.formattedString
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                if !text.isEmpty {
                    state.best = text
                }
                if result.isFinal {
                    state.done = true
                    if !state.best.isEmpty {
                        writeStdout("\(state.best)\n")
                        exit(0)
                    }
                    failAndExit("No speech was detected in this WAV recording.", code: 1)
                }
            }
            if let error {
                state.done = true
                if !state.best.isEmpty {
                    writeStdout("\(state.best)\n")
                    exit(0)
                }
                failAndExit(
                    "On-device WAV transcription failed: \(error.localizedDescription)",
                    code: 1
                )
            }
        }
    }
    _ = task
    RunLoop.main.run()
    exit(0)
}

private func printUsage() {
    let text = """
        cloak-dictate — Regents Cloak on-device macOS speech helper (zero cloud audio)
        Usage:
          cloak-dictate --stream       Stream live mic on-device (PARTIAL:/FINAL: lines)
          cloak-dictate --wav <path>   Transcribe local PCM WAV file on-device
          cloak-dictate --version      Print helper version
        """
    writeStdout("\(text)\n")
}

let args = Array(CommandLine.arguments.dropFirst())
if args.isEmpty || args.contains("--help") || args.contains("-h") {
    printUsage()
    exit(0)
}
if args.contains("--version") {
    writeStdout("cloak-dictate 0.1.0 (macOS on-device Apple Speech)\n")
    exit(0)
}
if args[0] == "--stream" {
    ensureSpeechAuthorized()
    ensureMicrophoneAuthorized()
    let recognizer = makeOnDeviceRecognizer()
    let session = LiveStreamSession(recognizer: recognizer)
    session.start()
    RunLoop.main.run()
    exit(0)
}
if args[0] == "--wav" {
    guard args.count >= 2, !args[1].isEmpty else {
        failAndExit("Missing WAV file path after --wav.", code: 64)
    }
    transcribeWavFile(path: args[1])
}
failAndExit("Unknown argument '\(args[0])'. Use --stream, --wav <path>, or --help.", code: 64)
