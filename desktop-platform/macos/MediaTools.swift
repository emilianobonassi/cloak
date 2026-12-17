@preconcurrency import AVFoundation
import Darwin
import Foundation
import Translation

extension Platform {
    /// An empty request checks the language pair without requesting a download.
    static func translation(_ from: String, _ to: String) async throws {
        let input = FileHandle.standardInput.readDataToEndOfFile()
        let source = Locale.Language(identifier: from)
        let target = Locale.Language(identifier: to)
        switch await LanguageAvailability().status(from: source, to: target) {
        case .installed: break
        case .supported:
            throw Notice("Install both languages in System Settings under Language & Region, or choose a local model.")
        case .unsupported:
            throw Notice("Apple Translation doesn’t support this pair. Try a local model instead.")
        @unknown default: throw Notice("Couldn’t check languages on this Mac.")
        }
        if input.isEmpty {
            try Event(state: "ready").send()
            return
        }
        let session = TranslationSession(installedSource: source, target: target)
        let result = try await session.translate(String(decoding: input, as: UTF8.self)).targetText
        guard !result.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw Notice("Apple Translation returned no text.")
        }
        try Event(state: "translation", text: result).send()
    }

    /// Audio and commands share a pipe. No file needs to be opened or retained.
    static func player(_ size: String, _ start: String) async throws {
        guard let count = Int(size), count > 0, count <= 256 << 20,
              let offset = Double(start), offset.isFinite else { throw Notice("Invalid recording.") }
        let audio = try AVAudioPlayer(data: FileHandle.standardInput.readData(ofLength: count))
        let length = audio.duration
        guard length.isFinite, length > 0 else { throw Notice("Empty recording.") }
        func seek(_ seconds: Double) {
            audio.currentTime = min(max(0, seconds), max(0, length - 0.05))
        }
        seek(offset)
        audio.volume = 0
        guard audio.play() else { throw Notice("Couldn’t start playback.") }
        defer { audio.stop() }
        try Event(state: "duration", seconds: length).send()
        var stream = pollfd(fd: STDIN_FILENO, events: Int16(POLLIN), revents: 0)
        var buffer = [UInt8](repeating: 0, count: 4096)
        var pending = ""
        var paused = false
        var previous = -1
        while paused || audio.isPlaying {
            if poll(&stream, 1, 0) > 0 {
                let n = read(STDIN_FILENO, &buffer, buffer.count)
                if n <= 0 { return }
                pending += String(decoding: buffer[..<n], as: UTF8.self)
                while let newline = pending.firstIndex(of: "\n") {
                    let command = pending[..<newline]
                    if command == "pause" {
                        audio.pause()
                        paused = true
                    } else if command == "play" {
                        guard audio.play() else { throw Notice("Couldn’t resume playback.") }
                        paused = false
                    } else if let value = Double(command), value.isFinite {
                        seek(value)
                    }
                    pending.removeSubrange(...newline)
                }
                previous = -1
            }
            if Int(audio.currentTime) != previous {
                previous = Int(audio.currentTime)
                try Event(state: paused ? "paused" : "playing", seconds: audio.currentTime).send()
            }
            try await Task.sleep(for: .milliseconds(100))
        }
        try Event(state: "finished", seconds: length).send()
    }
}
