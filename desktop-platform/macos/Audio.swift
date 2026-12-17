@preconcurrency import AVFoundation
import Foundation

extension Platform {
    /// Produce mono 16 kHz PCM without leaving an unencrypted recording on disk.
    static func decode(_ url: URL) async throws {
        let asset = AVURLAsset(url: url, options: [AVURLAssetReferenceRestrictionsKey: AVAssetReferenceRestrictions.forbidAll.rawValue])
        let length = try await asset.load(.duration).seconds
        guard length.isFinite, length > 0, length <= 14_400 else {
            throw Notice("Choose a recording up to four hours long.")
        }
        guard let track = try await asset.loadTracks(withMediaType: .audio).first else {
            throw Notice("This file has no audio track.")
        }
        let reader = try AVAssetReader(asset: asset)
        let output = AVAssetReaderTrackOutput(track: track, outputSettings: [
            AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 16_000, AVNumberOfChannelsKey: 1,
            AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false,
            AVLinearPCMIsBigEndianKey: false, AVLinearPCMIsNonInterleaved: false
        ])
        guard reader.canAdd(output) else { throw Notice("Unsupported audio format.") }
        reader.add(output)
        guard reader.startReading() else { throw Notice("Couldn’t open this audio track.") }
        var chunk = Data()
        while let sample = output.copyNextSampleBuffer() {
            guard let source = CMSampleBufferGetDataBuffer(sample) else { continue }
            let size = CMBlockBufferGetDataLength(source)
            var bytes = Data(count: size)
            let status = bytes.withUnsafeMutableBytes { pointer in
                CMBlockBufferCopyDataBytes(source, atOffset: 0, dataLength: size, destination: pointer.baseAddress!)
            }
            guard status == noErr else { throw Notice("Unusable audio data.") }
            chunk.append(bytes)
            if chunk.count >= 64_000 {
                try Event(state: "pcm", data: chunk).send()
                chunk.removeAll(keepingCapacity: true)
            }
        }
        guard reader.status == .completed else { throw Notice("The recording couldn’t be decoded.") }
        if !chunk.isEmpty { try Event(state: "pcm", data: chunk).send() }
        try Event(state: "finished", seconds: length).send()
    }

    static func play() async throws {
        let audio = try AVAudioPlayer(data: FileHandle.standardInput.readDataToEndOfFile())
        guard audio.play() else { throw Notice("Couldn’t play this recording.") }
        while audio.isPlaying { try await Task.sleep(for: .milliseconds(100)) }
    }

    static func record() async throws {
        guard await AVCaptureDevice.requestAccess(for: .audio) else {
            throw Notice("Allow microphone access in System Settings to record a note.")
        }
        let engine = AVAudioEngine()
        let input = engine.inputNode
        let source = input.outputFormat(forBus: 0)
        guard source.sampleRate > 0, source.channelCount > 0,
              let target = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: 16_000, channels: 1, interleaved: true),
              let converter = AVAudioConverter(from: source, to: target) else {
            throw Notice("Select a working microphone and try again.")
        }
        let sink = MicrophoneStream(converter: converter)
        input.installTap(onBus: 0, bufferSize: 4096, format: source) { buffer, _ in sink.consume(buffer) }
        defer {
            engine.stop()
            input.removeTap(onBus: 0)
            sink.frames.finish()
        }
        let writer = Task.detached {
            for await frame in sink.stream {
                try Event(state: "pcm", data: frame).send()
            }
        }
        engine.prepare()
        try Event(state: "recording").send()
        try engine.start()
        // A stop message, a cancelled helper or the parent closing the pipe ends capture.
        await withCheckedContinuation { done in
            DispatchQueue.global(qos: .utility).async {
                _ = readLine()
                done.resume()
            }
        }
        engine.stop()
        sink.frames.finish()
        try await writer.value
        try Event(state: "finished").send()
    }
}

// AVAudioEngine serializes callbacks on this tap. The converter never leaves that callback.
private final class MicrophoneStream: @unchecked Sendable {
    let converter: AVAudioConverter
    let stream: AsyncStream<Data>
    let frames: AsyncStream<Data>.Continuation
    init(converter: AVAudioConverter) {
        self.converter = converter
        (stream, frames) = AsyncStream<Data>.makeStream()
    }
    func consume(_ buffer: AVAudioPCMBuffer) {
        let capacity = AVAudioFrameCount(ceil(Double(buffer.frameLength) * 16_000 / buffer.format.sampleRate)) + 64
        guard let out = AVAudioPCMBuffer(pcmFormat: converter.outputFormat, frameCapacity: capacity) else { return }
        var sent = false
        var error: NSError?
        converter.convert(to: out, error: &error) { _, state in
            if sent {
                state.pointee = .noDataNow
                return nil
            }
            sent = true
            state.pointee = .haveData
            return buffer
        }
        if error == nil, out.frameLength > 0, let pcm = out.int16ChannelData?[0] {
            frames.yield(Data(bytes: pcm, count: Int(out.frameLength) * 2))
        }
    }
}
