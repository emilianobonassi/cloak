import Compression
@testable import CloakChat
import Foundation
import Testing

@Suite("Parser & Import Resource Limits (Audit §3)")
struct ParserImportResourceLimitTests {
    private static func makeDeflateStream(_ raw: Data) throws -> Data {
        let cap = max(64, raw.count + 64)
        let dst = UnsafeMutablePointer<UInt8>.allocate(capacity: cap)
        defer { dst.deallocate() }
        let written = raw.withUnsafeBytes { buf -> Int in
            guard let src = buf.bindMemory(to: UInt8.self).baseAddress else { return 0 }
            return compression_encode_buffer(dst, cap, src, buf.count, nil, COMPRESSION_ZLIB)
        }
        #expect(written > 0)
        // Wrap raw RFC 1951 DEFLATE in a minimal RFC 1950 zlib header (0x78 0x9C) to mirror PDF /FlateDecode streams.
        var out = Data([0x78, 0x9C])
        out.append(dst, count: written)
        return out
    }

    @Test("PDFSafetyGuard accepts clean multi-stream Flate PDFs and rejects bombs, deep nesting, stream floods, and long-dict chained Flate")
    func pdfSafetyGuardValidAndHostileCases() throws {
        let cleanBody = try Self.makeDeflateStream(Data("BT /F1 12 Tf (Hello Cloak) Tj ET".utf8))
        var clean = Data("%PDF-1.4\n1 0 obj\n<< /Filter /FlateDecode /Length \(cleanBody.count) >>\nstream\n".utf8)
        clean.append(cleanBody)
        clean.append(Data("\nendstream\nendobj\n2 0 obj\n<< /Filter /FlateDecode /Length \(cleanBody.count) >>\nstream\n".utf8))
        clean.append(cleanBody)
        clean.append(Data("\nendstream\nendobj\n%%EOF\n".utf8))
        try PDFSafetyGuard.validate(data: clean)

        // Non-PDF rejected
        #expect(throws: PDFSafetyGuard.Rejection.invalidHeader) {
            try PDFSafetyGuard.validate(data: Data("not a pdf document".utf8))
        }

        // Deep array nesting rejected
        let deepArrays = Data("%PDF-1.4\n1 0 obj\n".utf8)
            + Data(repeating: 0x5B, count: 70)
            + Data(repeating: 0x5D, count: 70)
            + Data("\nendobj\n".utf8)
        #expect(throws: PDFSafetyGuard.Rejection.nestingTooDeep) {
            try PDFSafetyGuard.validate(data: deepArrays)
        }

        // Deep string paren nesting rejected
        let deepParens = Data("%PDF-1.4\n1 0 obj\n".utf8)
            + Data(repeating: 0x28, count: 70)
            + Data(repeating: 0x29, count: 70)
            + Data("\nendobj\n".utf8)
        #expect(throws: PDFSafetyGuard.Rejection.nestingTooDeep) {
            try PDFSafetyGuard.validate(data: deepParens)
        }

        // Chained FlateDecode padded past legacy 512-byte lookback rejected
        let paddedChained = Data(
            "%PDF-1.4\n1 0 obj\n<< /Filter [/FlateDecode /FlateDecode] /Pad (\(String(repeating: "a", count: 800))) >>\nstream\nabc\nendstream\nendobj\n".utf8
        )
        #expect(throws: PDFSafetyGuard.Rejection.chainedFlateDecode) {
            try PDFSafetyGuard.validate(data: paddedChained)
        }

        // Stream count flood (> 4096 streams) rejected
        var streamFlood = Data("%PDF-1.4\n".utf8)
        let tinyStream = Data("<< >>\nstream\nx\nendstream\n".utf8)
        for _ in 0..<(PDFSafetyGuard.maxStreams + 2) {
            streamFlood.append(tinyStream)
        }
        #expect(throws: PDFSafetyGuard.Rejection.tooManyStreams) {
            try PDFSafetyGuard.validate(data: streamFlood)
        }

        // Real Flate decompression bomb (> 8 MiB single stream) rejected without OOM
        let bombRaw = Data(repeating: 0x41, count: PDFSafetyGuard.maxSingleStreamBytes + 64 * 1024)
        let bombCompressed = try Self.makeDeflateStream(bombRaw)
        #expect(bombCompressed.count < 128 * 1024)
        var bombPDF = Data("%PDF-1.4\n1 0 obj\n<< /Filter /FlateDecode /Length \(bombCompressed.count) >>\nstream\n".utf8)
        bombPDF.append(bombCompressed)
        bombPDF.append(Data("\nendstream\nendobj\n%%EOF\n".utf8))
        #expect(throws: PDFSafetyGuard.Rejection.streamDecompressionLimit) {
            try PDFSafetyGuard.validate(data: bombPDF)
        }
    }

    @Test("LocalAttachment rejects 400 MP PNG pixel-bomb header, spoofed HTML-as-RTF, and symlinked RTFD bundles")
    func localAttachmentImageRichDocAndRtfdBounds() throws {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appending(path: "cloak-audit-att-\(UUID().uuidString)", directoryHint: .isDirectory)
        try fm.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: root) }

        // Minimal valid-CRC PNG header declaring 20,000 x 20,000 (400 MP > 100 MP cap)
        var png = Data([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])
        png.append(contentsOf: [0x00, 0x00, 0x00, 0x0D]) // IHDR length 13
        png.append(contentsOf: Array("IHDR".utf8))
        png.append(contentsOf: [0x00, 0x00, 0x4E, 0x20]) // width = 20,000
        png.append(contentsOf: [0x00, 0x00, 0x4E, 0x20]) // height = 20,000
        png.append(contentsOf: [0x08, 0x02, 0x00, 0x00, 0x00]) // 8-bit RGB
        png.append(contentsOf: [0x6C, 0x12, 0xD1, 0x6E]) // valid IHDR CRC-32
        png.append(contentsOf: [0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82]) // IEND
        let pngBombURL = root.appending(path: "pixel-bomb.png")
        try png.write(to: pngBombURL)
        do {
            _ = try LocalAttachment.from(url: pngBombURL)
            Issue.record("Expected 400 MP PNG pixel bomb to be rejected before decoding")
        } catch let error as LocalAttachment.ReadError {
            #expect(error.localizedDescription.contains("100 MP"))
        }

        // HTML renamed to .rtf must fail under explicit .documentType = .rtf (no WebKit HTML sniffing)
        let fakeRTF = root.appending(path: "spoofed.rtf")
        try "<!DOCTYPE html><html><body><p>Spoofed HTML payload</p></body></html>".write(to: fakeRTF, atomically: true, encoding: .utf8)
        #expect(throws: LocalAttachment.ReadError.self) {
            _ = try LocalAttachment.from(url: fakeRTF)
        }

        // .rtfd package containing an external symlink must be refused during directoryByteSize validation
        let rtfd = root.appending(path: "escape.rtfd", directoryHint: .isDirectory)
        try fm.createDirectory(at: rtfd, withIntermediateDirectories: true)
        let outside = root.appending(path: "outside.txt")
        try "secret outside file".write(to: outside, atomically: true, encoding: .utf8)
        try fm.createSymbolicLink(at: rtfd.appending(path: "TXT.rtf"), withDestinationURL: outside)
        #expect(throws: LocalAttachment.ReadError.self) {
            _ = try LocalAttachment.from(url: rtfd)
        }
    }

    @Test("LocalMemoryStore refuses oversized memory files without truncating existing Hermes memory")
    func localMemoryStoreBoundsOversizedFiles() throws {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appending(path: "cloak-audit-mem-\(UUID().uuidString)", directoryHint: .isDirectory)
        let memDir = root.appending(path: "mem", directoryHint: .isDirectory)
        let hermesDir = root.appending(path: "hermes", directoryHint: .isDirectory)
        try fm.createDirectory(at: memDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: hermesDir, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: root) }

        let oversized = String(repeating: "x", count: 80 * 1024)
        let hermesUser = hermesDir.appending(path: "USER.md")
        try oversized.write(to: memDir.appending(path: "USER.md"), atomically: true, encoding: .utf8)
        try oversized.write(to: hermesUser, atomically: true, encoding: .utf8)

        let store = LocalMemoryStore(folder: memDir, hermesFolder: hermesDir)
        let loaded = store.load(syncHermes: true)
        #expect(loaded.user.isEmpty)

        // Saving with syncHermes must not overwrite/truncate an oversized Hermes file
        try store.save(.init(user: "short note", memory: ""), syncHermes: true)
        let preserved = try Data(contentsOf: hermesUser)
        #expect(preserved.count == oversized.utf8.count)
    }

    @Test("LocalFolderRAGIndex skips hostile PDF bombs safely and honors cancellation check")
    func localFolderRAGIndexRejectsPDFBombAndCancels() throws {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appending(path: "cloak-audit-rag-\(UUID().uuidString)", directoryHint: .isDirectory)
        let folder = root.appending(path: "docs", directoryHint: .isDirectory)
        let dbURL = root.appending(path: "rag.sqlite")
        try fm.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: root) }

        let deepBomb = Data("%PDF-1.4\n1 0 obj\n".utf8)
            + Data(repeating: 0x5B, count: 80)
            + Data(repeating: 0x5D, count: 80)
            + Data("\nendobj\n".utf8)
        try deepBomb.write(to: folder.appending(path: "bomb.pdf"))
        try "Safe searchable note for audit verification.".write(to: folder.appending(path: "ok.md"), atomically: true, encoding: .utf8)

        let rag = LocalFolderRAGIndex(databaseURL: dbURL)
        let report = rag.indexReport(folders: [folder.path])
        #expect(report.stats.chunkCount == 1)

        struct CancelledSentinel: Error {}
        #expect(throws: CancelledSentinel.self) {
            _ = try rag.documents(folders: [folder.path], check: { throw CancelledSentinel() })
        }
    }

    @Test("ConversationExportImporter caps per-conversation messages and rejects exports above maxConversations")
    func conversationExportImporterBoundsCounts() throws {
        // Oversized conversation count rejected immediately
        let item = #"{"uuid":"c","name":"t","chat_messages":[{"sender":"human","text":"hi"}]}"#
        let tooMany = "[" + Array(repeating: item, count: ConversationExportImporter.maxConversations + 1).joined(separator: ",") + "]"
        #expect(throws: ConversationExportImporter.ImportError.self) {
            _ = try ConversationExportImporter.parse(jsonData: Data(tooMany.utf8))
        }

        // Single conversation with excess messages is bounded to maxMessagesPerConversation
        let msg = #"{"sender":"human","text":"m"}"#
        let manyMsgs = #"[{"uuid":"c1","name":"Big","chat_messages":["#
            + Array(repeating: msg, count: ConversationExportImporter.maxMessagesPerConversation + 25).joined(separator: ",")
            + #"]}]"#
        let parsed = try ConversationExportImporter.parse(jsonData: Data(manyMsgs.utf8))
        #expect(parsed.conversations.count == 1)
        #expect(parsed.conversations[0].messages.count == ConversationExportImporter.maxMessagesPerConversation)
    }
}
