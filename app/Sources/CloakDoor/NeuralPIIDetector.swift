import CloakControl
import CloakFFI
import Foundation
import NewmeanPII
import Observation
import os
import Synchronization

public struct NeuralSpan: Sendable, Equatable {
    public let range: Range<String.Index>; public let kind: String
    public init(range: Range<String.Index>, kind: String) { self.range = range; self.kind = kind }
}

public enum NeuralDetectionError: Error, Equatable, Sendable {
    case modelNotLoaded(status: String), inferenceFailed(String)
    public var userMessage: String {
        switch self {
        case .modelNotLoaded(let s): "Smart masking is unavailable (\(s))."
        case .inferenceFailed(let r): "Smart masking failed (\(r))."
        }
    }
}

public typealias NeuralSpanDetector = @Sendable (String) throws -> [NeuralSpan]

/// Manages the optional on-device `NewmeanPII` neural NER model and `cloak-ffi` `neural_pii.scan` bridge.
@MainActor @Observable
public final class NeuralPIIManager {
    public enum Status: Equatable, Sendable { case notDownloaded, installed, downloading, loading, ready, failed(String) }

    public static let shared = NeuralPIIManager(directory: Places.support.appending(path: "models/newmean-pii", directoryHint: .isDirectory), size: .medium)
    public static let trackedLabels: Set<PIILabel> = [.person, .personL2, .org, .phone, .address, .idNumber, .financial, .dateOfBirth, .username, .email]
    public static let developerAllowList: [PIIAllowEntry] = [
        "Swift", "SwiftUI", "Apple", "macOS", "Xcode", "Metal", "MLX", "GGUF", "Rust", "Cargo", "Python", "TypeScript", "JavaScript", "React", "Solidity",
        "Ethereum", "Bitcoin", "Solana", "Base", "Tempo", "Arc", "USDC", "ETH", "ERC-20", "GitHub", "GitLab", "Docker", "Linux", "Postgres", "PostgreSQL", "Redis", "SQLite",
        "OpenAI", "Anthropic", "Claude", "Gemini", "Venice", "Boundless", "NEAR", "Tor", "Cloak", "Regents", "Regents Cloak", "Darkbloom", "Sparkle", "Stripe", "Circle",
        "Cloudflare", "Alloy", "Hugging Face", "Ollama", "LM Studio", "Antigravity", "Grok Build", "Cursor", "ChatGPT", "Codex", "OpenCode", "Goose", "Hermes", "Prime Agent", "Aider", "Cline", "Roo Code", "Continue", "Zed", "Obsidian", "MCP",
    ]

    public let directory: URL; public let size: PIISize; public let variant: PIIVariant
    public private(set) var status: Status = .notDownloaded { didSet { redactorBox.storage.withLock { $0.statusSummary = Self.statusSummary(for: status) } } }

    private struct BoxState: @unchecked Sendable { var redactor: PIIRedactor?; var statusSummary: String; var lastUsed: Date? }
    private final class RedactorBox: Sendable {
        let storage: Mutex<BoxState>
        init(statusSummary: String) { self.storage = Mutex(BoxState(redactor: nil, statusSummary: statusSummary, lastUsed: nil)) }
    }

    @ObservationIgnored private let store: PIIModelStore
    @ObservationIgnored private let redactorBox: RedactorBox
    @ObservationIgnored private var activeTask: Task<Void, Never>?
    @ObservationIgnored private var loadGeneration: UInt64 = 0
    @ObservationIgnored private let logger = Logger(subsystem: "sh.regents.cloak.app", category: "neural-pii")

    public init(directory: URL, size: PIISize = .medium, variant: PIIVariant? = nil) {
        self.directory = directory; self.size = size; self.variant = variant ?? size.defaultVariant; self.store = PIIModelStore(directory: directory)
        let initial: Status = Self.filesPresentOnDisk(store: store, size: size, variant: self.variant) ? .installed : .notDownloaded
        self.redactorBox = RedactorBox(statusSummary: Self.statusSummary(for: initial)); self.status = initial
    }

    private nonisolated static func statusSummary(for status: Status) -> String {
        switch status {
        case .notDownloaded: "model not downloaded"; case .installed: "model installed on disk but not loaded"
        case .downloading: "model is still downloading"; case .loading: "model is still loading"
        case .ready: "ready"; case .failed(let message): message
        }
    }

    public var detector: NeuralSpanDetector { let box = redactorBox; return { try Self.detectSpans(in: $0, box: box) } }
    public var totalBytes: Int { PIIModelFile.tokenizer(size).bytes + PIIModelFile.model(size, variant).bytes }
    public nonisolated static var buildInfo: String { PIIRedactor.buildInfo }
    public var formattedSize: String { String(format: "%.1f MB", Double(totalBytes) / 1_000_000.0) }
    public var modelDirectory: URL { store.modelDirectory(size) }
    public var isInstalledOnDisk: Bool { Self.filesPresentOnDisk(store: store, size: size, variant: variant) }
    public var isLoaded: Bool { redactorBox.storage.withLock { $0.redactor != nil } }

    public func refreshInstallState(loadIfPresent: Bool = true) {
        guard status != .downloading else { return }
        guard isInstalledOnDisk else { clearTaskAndRedactor(); status = .notDownloaded; return }
        if isLoaded { status = .ready; return }
        guard loadIfPresent else { status = .installed; return }
        if status != .loading { runLoadTask(initialStatus: .loading, errorPrefix: "Model verification failed: ", logSuccess: false) { [dir = modelDirectory] in dir } }
    }

    public func unloadModel() { guard status != .downloading else { return }; clearTaskAndRedactor(); status = isInstalledOnDisk ? .installed : .notDownloaded }

    public func cancelDownload() {
        guard status == .downloading else { return }
        loadGeneration &+= 1
        activeTask?.cancel()
        activeTask = nil
        status = isInstalledOnDisk ? .installed : .notDownloaded
    }

    public func downloadAndLoad(allowsClearnetDownload: Bool = false, onReady: (@MainActor () -> Void)? = nil) {
        guard status != .downloading else { return }
        guard allowsClearnetDownload else {
            status = .failed("Model downloads use direct HTTPS and are paused outside All modes.")
            return
        }
        let store = self.store, size = self.size, variant = self.variant
        runLoadTask(initialStatus: .downloading, errorPrefix: "", logSuccess: true, onReady: onReady) {
            let cfg = URLSessionConfiguration.ephemeral
            cfg.httpCookieStorage = nil
            cfg.httpShouldSetCookies = false
            cfg.urlCache = nil
            cfg.requestCachePolicy = .reloadIgnoringLocalAndRemoteCacheData
            cfg.connectionProxyDictionary = [:]
            cfg.waitsForConnectivity = false
            cfg.timeoutIntervalForRequest = 30
            cfg.timeoutIntervalForResource = 120
            let session = URLSession(configuration: cfg, delegate: CloakHTTPSOnlyRedirectDelegate.shared, delegateQueue: nil)
            defer { session.invalidateAndCancel() }
            return try await store.download(size, variant: variant, session: session)
        }
    }

    public func removeModel() {
        clearTaskAndRedactor()
        let fm = FileManager.default
        if fm.fileExists(atPath: modelDirectory.path) {
            do {
                try fm.removeItem(at: modelDirectory)
            } catch {
                status = .failed("Could not remove Smart masking model: \(error.localizedDescription)")
                return
            }
        }
        status = isInstalledOnDisk ? .installed : .notDownloaded
    }

    public nonisolated func detectSpans(in text: String) throws(NeuralDetectionError) -> [NeuralSpan] { try Self.detectSpans(in: text, box: redactorBox) }

    private nonisolated static func detectSpans(in text: String, box: RedactorBox) throws(NeuralDetectionError) -> [NeuralSpan] {
        let (redactor, summary) = box.storage.withLock { s -> (PIIRedactor?, String) in if s.redactor != nil { s.lastUsed = Date() }; return (s.redactor, s.statusSummary) }
        guard let redactor else { throw .modelNotLoaded(status: summary) }
        guard !text.utf8.dropFirst().isEmpty else { return [] }
        do {
            return try redactor.detect(text).compactMap { span in
                guard let kind = Self.aliasKind(for: span.label), text[span.range].count >= 2 else { return nil }
                return NeuralSpan(range: span.range, kind: kind)
            }
        } catch { throw .inferenceFailed(error.localizedDescription) }
    }

    public nonisolated static func aliasKind(for label: PIILabel) -> String? {
        switch label.family {
        case .person, .personL2: "PERSON"; case .org: "ORG"; case .phone: "PHONE"; case .address: "ADDRESS"; case .idNumber: "ID"
        case .financial: "FIN"; case .dateOfBirth: "DOB"; case .username: "USER"; case .email: "EMAIL"; case .secret, .url, .urlL2: nil
        }
    }

    private func clearTaskAndRedactor() { loadGeneration &+= 1; activeTask?.cancel(); activeTask = nil; redactorBox.storage.withLock { $0.redactor = nil; $0.lastUsed = nil } }

    private func runLoadTask(
        initialStatus: Status,
        errorPrefix: String,
        logSuccess: Bool,
        onReady: (@MainActor () -> Void)? = nil,
        resolveDir: @escaping @Sendable () async throws -> URL
    ) {
        activeTask?.cancel(); loadGeneration &+= 1; let gen = loadGeneration
        status = initialStatus; let size = self.size, variant = self.variant
        activeTask = Task { [weak self] in
            do {
                try Task.checkCancellation()
                let dir = try await resolveDir(); try Task.checkCancellation()
                let loaded = try await PIIRedactor(size: size, variant: variant, sensitivity: 0, labels: Self.trackedLabels, regex: false, keepEmoji: false, wholeWords: true, strictShortNames: false, allow: Self.developerAllowList, listsId: "cloak-dev-v1", modelDirectory: dir)
                try Task.checkCancellation(); guard let self, self.loadGeneration == gen else { return }
                self.redactorBox.storage.withLock { $0.redactor = loaded }; self.status = .ready
                onReady?()
                if logSuccess { self.logger.notice("loaded NewmeanPII \(size.rawValue, privacy: .public) (\(variant.rawValue, privacy: .public), \(PIIRedactor.buildInfo, privacy: .public))") }
            } catch is CancellationError { return } catch {
                guard let self, self.loadGeneration == gen else { return }
                self.redactorBox.storage.withLock { $0.redactor = nil }; self.status = .failed("\(errorPrefix)\(error.localizedDescription)")
                self.logger.error("NewmeanPII load failed: \(error.localizedDescription, privacy: .public)")
            }
        }
    }

    private nonisolated static func filesPresentOnDisk(store: PIIModelStore, size: PIISize, variant: PIIVariant) -> Bool {
        let dir = store.modelDirectory(size), fm = FileManager.default
        return [PIIModelFile.tokenizer(size), PIIModelFile.model(size, variant)].allSatisfy {
            (try? fm.attributesOfItem(atPath: dir.appendingPathComponent($0.path).path)[.size] as? Int) == $0.bytes
        }
    }
}
