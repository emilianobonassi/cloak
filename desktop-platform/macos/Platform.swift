import Foundation
import IOKit.ps
import AVFoundation
import Speech

struct Notice: Error {
    let message: String
    init(_ message: String) { self.message = message }
}

struct Event: Encodable {
    var state: String
    var text = ""
    var seconds = 0.0
    var end: Double?
    var tags: [String] = []
    var data: Data?
    var os_major: Int?
    var thermal: String?
    var low_power: Bool?
    var battery: Bool?

    func send() throws {
        var bytes = try JSONEncoder().encode(self)
        bytes.append(10)
        try FileHandle.standardOutput.write(contentsOf: bytes)
    }
}

@main
enum Platform {
    static func main() async {
        do {
            let args = CommandLine.arguments
            switch args.dropFirst().first {
            case "owner": try await authorize()
            case "foundation-status", "foundation-ask": try await foundationModel(ask: args[1] == "foundation-ask")
            case "provider-signature" where args.count == 4: try providerSignature(args[2], args[3])
            case "conditions":
                let device = ProcessInfo.processInfo
                let thermal: String = switch device.thermalState {
                case .nominal: "nominal"
                case .fair: "fair"
                case .serious: "serious"
                case .critical: "critical"
                @unknown default: "unknown"
                }
                let power = device.isLowPowerModeEnabled ? "on" : "off"
                var battery: Bool?
                if let snapshot = IOPSCopyPowerSourcesInfo()?.takeRetainedValue(),
                   let source = IOPSGetProvidingPowerSourceType(snapshot)?.takeUnretainedValue() as String? {
                    if source == kIOPSACPowerValue { battery = false }
                    if source == kIOPSBatteryPowerValue { battery = true }
                }
                try Event(state: "ready", text: "Thermal state \(thermal) · Low Power Mode \(power)",
                          os_major: device.operatingSystemVersion.majorVersion, thermal: thermal,
                          low_power: device.isLowPowerModeEnabled, battery: battery).send()
            case "controls": controls()
            case "image": try await Task.detached { try image() }.value
            case "play": try await play()
            case "player" where args.count == 4: try await player(args[2], args[3])
            case "translation" where args.count == 4: try await translation(args[2], args[3])
            case "record": try await record()
            case "decode" where args.count == 3: try await decode(URL(fileURLWithPath: args[2]))
            case "speech-status":
                _ = try await speech(args.count >= 3 ? args[2] : "en-US")
                try Event(state: "ready").send()
            case "transcribe" where args.count == 4:
                try await transcribe(URL(fileURLWithPath: args[3]), language: args[2])
            default:
                throw Notice("Choose a supported operation.")
            }
        } catch {
            let message = (error as? Notice)?.message ?? "Couldn’t read this media on this Mac."
            try? Event(state: "error", text: message).send()
            exit(1)
        }
    }

    static func speech(_ language: String, live: Bool = false) async throws -> SpeechTranscriber {
        guard SpeechTranscriber.isAvailable,
              let locale = await SpeechTranscriber.supportedLocale(equivalentTo: Locale(identifier: language))
        else { throw Notice("On-device speech is unavailable for this language.") }
        let module = SpeechTranscriber(locale: locale, preset: live ? .progressiveTranscription : .timeIndexedTranscriptionWithAlternatives)
        guard await AssetInventory.status(forModules: [module]) == .installed else {
            throw Notice("Speech for that language is missing. Set up dictation in System Settings first.")
        }
        return module
    }

    static func transcribe(_ file: URL, language: String) async throws {
        let module = try await speech(language)
        let audio = try AVAudioFile(forReading: file)
        let length = Double(audio.length) / audio.processingFormat.sampleRate
        guard length.isFinite, length > 0, length <= 14_400 else {
            throw Notice("Use a recording with up to four hours of audio.")
        }
        let analyzer = SpeechAnalyzer(modules: [module])
        let collector = Task {
            for try await segment in module.results where segment.isFinal {
                let time = segment.range.start.seconds
                let end = segment.range.end.seconds
                try Event(state: "segment", text: String(segment.text.characters),
                          seconds: time.isFinite ? max(time, 0) : 0, end: end.isFinite ? end : nil).send()
            }
        }
        do {
            if let end = try await analyzer.analyzeSequence(from: audio) {
                try await analyzer.finalizeAndFinish(through: end)
            } else {
                await analyzer.cancelAndFinishNow()
            }
            try await collector.value
            try Event(state: "finished", seconds: length).send()
        } catch {
            await analyzer.cancelAndFinishNow()
            throw error
        }
    }
}
