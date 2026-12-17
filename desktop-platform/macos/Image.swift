import Foundation
import ImageIO
import UniformTypeIdentifiers
import Vision

extension Platform {
    private struct Photo: Encodable {
        var state = "image"
        var text = ""
        var tags = [String]()
        var regions = [[Double]]()
        var recognized = false
        var width: Int
        var height: Int
        var data: Data?

        func send() throws {
            var bytes = try JSONEncoder().encode(self)
            bytes.append(10)
            try FileHandle.standardOutput.write(contentsOf: bytes)
        }
    }

    static func image() throws {
        let data = FileHandle.standardInput.readDataToEndOfFile()
        guard let source = CGImageSourceCreateWithData(data as CFData, nil) else {
            throw Notice("This image couldn’t be opened.")
        }
        func thumbnail(_ size: Int) -> CGImage? {
            CGImageSourceCreateThumbnailAtIndex(source, 0, [
                kCGImageSourceThumbnailMaxPixelSize: size,
                kCGImageSourceCreateThumbnailFromImageAlways: true,
                kCGImageSourceCreateThumbnailWithTransform: true
            ] as CFDictionary)
        }
        let mode = CommandLine.arguments.dropFirst(2).first
        let enlarge = mode == "large"
        guard let photo = thumbnail(2560) else { throw Notice("No readable image found.") }
        let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any]
        var result = Photo(width: photo.width, height: photo.height)
        if let width = properties?[kCGImagePropertyPixelWidth] as? Int,
           let height = properties?[kCGImagePropertyPixelHeight] as? Int {
            let rotated = (5...8).contains(properties?[kCGImagePropertyOrientation] as? Int ?? 1)
            result.width = rotated ? height : width
            result.height = rotated ? width : height
        }

        let preview = NSMutableData()
        if mode != "text", let output = enlarge ? photo : thumbnail(320),
           let writer = CGImageDestinationCreateWithData(preview, UTType.jpeg.identifier as CFString, 1, nil) {
            CGImageDestinationAddImage(writer, output, [kCGImageDestinationLossyCompressionQuality: enlarge ? 0.90 : 0.80] as CFDictionary)
            if CGImageDestinationFinalize(writer) { result.data = preview as Data }
        }
        if mode == "scan" {
            result.state = "preview"
            try result.send()
            result.state = "image"
            result.data = nil
        }
        if !enlarge {
            let text = VNRecognizeTextRequest()
            text.recognitionLevel = .accurate
            text.automaticallyDetectsLanguage = true
            text.usesLanguageCorrection = true
            let scene = VNClassifyImageRequest()
            let handler = VNImageRequestHandler(cgImage: photo)
            do {
                try handler.perform([text])
                result.recognized = true
            } catch {
                // Image preview and classification can still succeed without text recognition.
            }
            if mode != "text" { try? handler.perform([scene]) }
            for observation in text.results ?? [] {
                guard let line = observation.topCandidates(1).first?.string,
                      !line.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { continue }
                if !result.text.isEmpty { result.text += "\n" }
                result.text += line.replacingOccurrences(of: "\n", with: " ")
                // Vision measures from the lower left. GPUI positions over the upright image.
                let box = observation.boundingBox
                result.regions.append([box.minX, 1 - box.maxY, box.width, box.height])
            }
            result.tags = (scene.results ?? []).filter { $0.confidence >= 0.25 }.prefix(12)
                .map { $0.identifier.replacingOccurrences(of: "_", with: " ") }
        }
        try result.send()
    }
}
