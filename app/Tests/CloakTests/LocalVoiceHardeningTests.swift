@testable import CloakChat
import CloakFFI
@testable import CloakSupervisor
import CryptoKit
import Foundation
import Testing

@Suite("Local Voice, Dictation & Voice Notes Stable Confidence Hardening")
struct LocalVoiceHardeningTests {
    private static func makeTempDir(prefix: String) throws -> URL {
        let dir = FileManager.default.temporaryDirectory
            .appending(path: "cloak-\(prefix)-\(UUID().uuidString)", directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    private static func sha256Hex(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    private static func makeVoiceDownloadFixture(
        prefix: String,
        filePath: String = "supertonic-3/voice.onnx",
        payload: Data = Data("mock-supertonic-weights-v1".utf8)
    ) throws -> (root: URL, model: Manifest.Model, manifest: Manifest, layout: Layout, file: Manifest.Model.File) {
        let root = try makeTempDir(prefix: prefix)
        let bundle = root.appending(path: "bundle", directoryHint: .isDirectory)
        let support = root.appending(path: "support", directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: bundle, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: support, withIntermediateDirectories: true)
        let sha = sha256Hex(payload)
        let file = Manifest.Model.File(
            path: filePath,
            size: payload.count,
            sha256: sha,
            url: URL(string: "https://huggingface.co/regents-test/supertonic-3/resolve/main/\(filePath)")!
        )
        let voiceModel = Manifest.Model(name: "supertonic-3-test", label: "Supertonic 3", engine: .llama, memory: 0, files: [file])
        let rewriter = Manifest.Model(name: "rewriter-stub", label: "Rewriter", engine: .llama, memory: 2 << 30, files: [])
        let manifest = Manifest(
            release: "0.11.0-test",
            build: "test",
            cloakMemory: 4 << 30,
            model: rewriter.name,
            answerModels: [rewriter],
            pins: [],
            runtimePacks: [],
            localVoice: voiceModel
        )
        return (root, voiceModel, manifest, Layout(bundle: bundle, support: support), file)
    }

    // MARK: - 1. Microphone Permission & Settings Routing Policy

    @Test("VoiceSessionPolicy distinguishes denied (1-click Settings CTA) from restricted (MDM/Screen Time) and authorized")
    func microphonePermissionPolicyMatrix() {
        #expect(VoiceSessionPolicy.microphoneDenialMessage(for: .authorized) == nil)
        #expect(VoiceSessionPolicy.microphoneDenialMessage(for: .notDetermined) == nil)

        let denied = VoiceSessionPolicy.microphoneDenialMessage(for: .denied)
        #expect(denied != nil)
        #expect(denied?.openSettings == true)
        #expect(denied?.message.contains("System Settings") == true)

        let restricted = VoiceSessionPolicy.microphoneDenialMessage(for: .restricted)
        #expect(restricted != nil)
        #expect(restricted?.openSettings == false)
        #expect(restricted?.message.localizedCaseInsensitiveContains("restricted") == true)
    }

    // MARK: - 2. Offline / LocalOnly Speech & Supertonic Asset Download Gating

    @Test("VoiceSessionPolicy blocks Apple speech asset downloads under LocalOnly, AnonCloud (Tor-only), and Offline Session")
    func speechAssetOfflinePolicyGating() {
        #expect(!VoiceSessionPolicy.canDownloadSpeechAssets(securityProfileRaw: "localOnly", offlineSessionEnforced: false))
        #expect(!VoiceSessionPolicy.canDownloadSpeechAssets(securityProfileRaw: "localOnly", offlineSessionEnforced: true))
        #expect(!VoiceSessionPolicy.canDownloadSpeechAssets(securityProfileRaw: "anonCloud", offlineSessionEnforced: false))
        #expect(!VoiceSessionPolicy.canDownloadSpeechAssets(securityProfileRaw: "anonCloud", offlineSessionEnforced: true))
        #expect(!VoiceSessionPolicy.canDownloadSpeechAssets(securityProfileRaw: "privateCloud", offlineSessionEnforced: true))
        #expect(VoiceSessionPolicy.canDownloadSpeechAssets(securityProfileRaw: "privateCloud", offlineSessionEnforced: false))
        #expect(VoiceSessionPolicy.offlineAssetBlockedMessage.contains("Local only"))
        #expect(VoiceSessionPolicy.offlineAssetBlockedMessage.contains("Anon only"))
        #expect(VoiceSessionPolicy.offlineAssetBlockedMessage.contains("Offline Session"))
    }

    @Test("LocalAttachment.fromAsync rejects missing, empty, binary, and directory files cleanly offline")
    func localAttachmentRejectsInvalidFilesCleanly() async throws {
        let dir = try Self.makeTempDir(prefix: "voice-attach")
        defer { try? FileManager.default.removeItem(at: dir) }

        let missing = dir.appending(path: "missing.txt")
        await #expect(throws: LocalAttachment.ReadError.self) {
            _ = try await LocalAttachment.fromAsync(url: missing, allowSpeechAssetDownload: false)
        }

        let empty = dir.appending(path: "empty.txt")
        try Data().write(to: empty)
        await #expect(throws: LocalAttachment.ReadError.self) {
            _ = try await LocalAttachment.fromAsync(url: empty, allowSpeechAssetDownload: false)
        }

        let binary = dir.appending(path: "corrupt.bin")
        try Data([0x00, 0x01, 0x02, 0xFF, 0x00]).write(to: binary)
        await #expect(throws: LocalAttachment.ReadError.self) {
            _ = try await LocalAttachment.fromAsync(url: binary, allowSpeechAssetDownload: false)
        }

        await #expect(throws: LocalAttachment.ReadError.self) {
            _ = try await LocalAttachment.fromAsync(url: dir, allowSpeechAssetDownload: false)
        }
    }

    // MARK: - 3. Audio-Device Switch & Interrupted Live Recording Auto-Save Policy

    @Test("VoiceSessionPolicy auto-saves partial transcripts only when an active recording ends unexpectedly")
    func interruptedRecordingAutoSaveTruthTable() {
        // Active recording interrupted (e.g. AVAudioEngineConfigurationChange or stream error): auto-save!
        #expect(VoiceSessionPolicy.shouldAutoSaveInterrupted(wasListening: true, isListening: false, hadRecordingStart: true))
        // Explicit Stop & Save cleared recordingStartedAt before stopping: never double-save!
        #expect(!VoiceSessionPolicy.shouldAutoSaveInterrupted(wasListening: true, isListening: false, hadRecordingStart: false))
        // Still listening, starting, or never started: never auto-save.
        #expect(!VoiceSessionPolicy.shouldAutoSaveInterrupted(wasListening: true, isListening: true, hadRecordingStart: true))
        #expect(!VoiceSessionPolicy.shouldAutoSaveInterrupted(wasListening: false, isListening: true, hadRecordingStart: true))
        #expect(!VoiceSessionPolicy.shouldAutoSaveInterrupted(wasListening: false, isListening: false, hadRecordingStart: true))
        #expect(!VoiceSessionPolicy.shouldAutoSaveInterrupted(wasListening: false, isListening: false, hadRecordingStart: false))
        #expect(VoiceSessionPolicy.audioDeviceChangedMessage.localizedCaseInsensitiveContains("Microphone"))
    }

    // MARK: - 4. Supertonic 3 ModelDownload Pin Verification, Offline Refusal, and Partial Cleanup

    @Test("Supertonic 3 ModelDownload verifies SHA-256 pins, flags tampered weights, blocks offline downloads, and cleans partials on cancel")
    @MainActor
    func supertonicDownloadPinVerificationOfflineBlockAndCancelCleanup() async throws {
        let payload = Data("supertonic-3-verified-onnx-payload".utf8)
        let fx = try Self.makeVoiceDownloadFixture(prefix: "supertonic-hardening", payload: payload)
        defer { try? FileManager.default.removeItem(at: fx.root) }

        let modelDir = fx.layout.model(fx.model)
        let weightURL = modelDir.appending(path: fx.file.path)
        try FileManager.default.createDirectory(at: weightURL.deletingLastPathComponent(), withIntermediateDirectories: true)

        // 4a. Uninstalled voice download MUST fail closed via Rust policy_blocked (zero network) under both Strict Offline Session and AnonCloud (Tor-only).
        for (label, policy) in [("Strict Offline Session", ("localOnly", true)), ("AnonCloud Tor-only", ("anonCloud", false))] {
            let blockedDL = ModelDownload(model: fx.model, manifest: fx.manifest, layout: fx.layout)
            blockedDL.policyProvider = { policy }
            blockedDL.start()
            await blockedDL.waitForWork()
            if case .stopped(.failed(.other(let detail))) = blockedDL.state {
                #expect(!detail.isEmpty, "Expected non-empty policy_blocked reason for \(label)")
            } else {
                Issue.record("Expected \(label) voice download to fail closed via policy_blocked, got \(blockedDL.state)")
            }
        }

        // 4b. Partial download artifacts are detected via hasPartials and removed by cancel().
        let partURL = modelDir.appending(path: fx.file.path + ".part")
        try Data("partial-chunk".utf8).write(to: partURL)
        let partialDL = ModelDownload(model: fx.model, manifest: fx.manifest, layout: fx.layout)
        #expect(partialDL.hasPartials)
        partialDL.cancel()
        for _ in 0..<40 where FileManager.default.fileExists(atPath: partURL.path) {
            try await Task.sleep(for: .milliseconds(25))
        }
        #expect(!FileManager.default.fileExists(atPath: partURL.path))

        // 4c. Installed voice passes installedFilesMatchPins() offline even when policy is localOnly.
        try payload.write(to: weightURL)
        let installedDL = ModelDownload(model: fx.model, manifest: fx.manifest, layout: fx.layout)
        installedDL.policyProvider = { ("localOnly", true) }
        #expect(installedDL.state == .installed)
        let validPins = try await installedDL.installedFilesMatchPins()
        #expect(validPins)
        #expect(installedDL.verification == .verified)

        // 4d. Tampering a single byte of the installed voice file is caught and flagged .mismatch.
        var tampered = payload
        tampered[0] ^= 0xFF
        try tampered.write(to: weightURL)
        let tamperedPins = try await installedDL.installedFilesMatchPins()
        #expect(!tamperedPins)
        #expect(installedDL.verification == .mismatch(fx.file))
    }

    // MARK: - 5. Corrupt VoiceNotesStore Quarantine, Fail-Closed Recovery & Review Integrity

    @Test("VoiceNotesStore quarantines corrupt notes.json, fails closed on all mutations, and enforces review invariants")
    func voiceNotesStoreCorruptionFailClosedAndReviewInvariants() throws {
        let dir = try Self.makeTempDir(prefix: "voice-corrupt")
        defer { try? FileManager.default.removeItem(at: dir) }

        let corruptBytes = Data("{not-valid-voice-notes-json".utf8)
        let notesFile = dir.appending(path: "notes.json")
        try corruptBytes.write(to: notesFile)

        let store = VoiceNotesStore(folder: dir)
        let checked = store.loadChecked()
        #expect(checked.notes.isEmpty)
        let corruption = try #require(checked.corruption)
        #expect(corruption.quarantinedFile != nil)
        #expect(!corruption.reason.isEmpty)

        // Every mutating operation must fail closed without overwriting the corrupt ledger.
        let sample = VoiceNote(title: "New Note", durationSeconds: 12, source: .liveMic, transcript: "hello")
        #expect(throws: PrivateStoreError.self) { _ = try store.save(sample) }
        #expect(throws: PrivateStoreError.self) { _ = try store.delete(id: sample.id) }
        #expect(throws: PrivateStoreError.self) { _ = try store.updateSummary(id: sample.id, summary: "s", actionItems: [], modelUsed: "m") }
        #expect(throws: PrivateStoreError.self) { _ = try store.review(noteID: sample.id, suggestionID: "a", text: "ok", state: .saved) }
        #expect(try Data(contentsOf: notesFile) == corruptBytes)

        // Fresh store verifies suggestion dedup, empty-edit rejection, dismiss exclusion from search, and verbatim quote binding.
        let cleanDir = try Self.makeTempDir(prefix: "voice-review")
        defer { try? FileManager.default.removeItem(at: cleanDir) }
        let cleanStore = VoiceNotesStore(folder: cleanDir)
        let note = VoiceNote(
            title: "Design Review",
            durationSeconds: 95,
            source: .liveMic,
            transcript: "We should ship the microphone settings button and verify Supertonic SHA-256 pins."
        )
        _ = try cleanStore.save(note)
        let withSummary = try cleanStore.updateSummary(
            id: note.id,
            summary: "Hardening local voice UX.",
            actionItems: [
                "Ship Microphone Settings CTA",
                "  ship   microphone   settings   cta  ",
                "Rotate audit badge",
            ],
            modelUsed: "Inkling 2 Mini",
            sources: [
                "Ship Microphone Settings CTA": "ship the microphone settings button",
                "Rotate audit badge": "hallucinated non-verbatim quote",
            ]
        )
        let savedNote = try #require(withSummary.first)
        // Case/whitespace duplicates collapse deterministically.
        #expect(savedNote.suggestions.count == 2)
        // Only verbatim quotes from the transcript are retained in actionSources.
        #expect(savedNote.actionSources?[savedNote.suggestions[0].id] == "ship the microphone settings button")
        #expect(savedNote.actionSources?[savedNote.suggestions[1].id] == nil)
        #expect(savedNote.matches(query: "audit badge"))

        // Saving a blank edited suggestion must throw validation error.
        #expect(throws: CocoaError.self) {
            _ = try cleanStore.review(noteID: note.id, suggestionID: savedNote.suggestions[0].id, text: "   \n  ", state: .saved)
        }

        // Dismissed suggestion is excluded from VoiceNote.matches(query:) and VoiceNotesStore.search(_:).
        let afterDismiss = try cleanStore.review(noteID: note.id, suggestionID: savedNote.suggestions[1].id, text: "", state: .dismissed)
        let updated = try #require(afterDismiss.first)
        #expect(updated.matches(query: "microphone settings"))
        #expect(!updated.matches(query: "audit badge"))
        #expect(cleanStore.search("audit badge").isEmpty)
    }

    // MARK: - 6. Worst-Case /break-ui Inputs (NaN/Infinity, Long Strings, Unicode, RTL, Markdown)

    @Test("Duration/timestamp formatting, VoiceNote search, VoiceText, and VoiceNoteSummarizer survive worst-case inputs without crashing")
    func breakUIWorstCaseVoiceInputs() {
        // Non-finite, negative-overflow, and negative durations must never trap on Double -> Int conversion.
        for badDuration in [Double.nan, .infinity, -.infinity, -Double.greatestFiniteMagnitude, -1e20, -42.5, 0.0] {
            let note = VoiceNote(title: "Edge", durationSeconds: badDuration, source: .importedAudio, transcript: "ok")
            #expect(note.formattedDuration == "0:00")
            #expect(LocalAttachment.formatDuration(badDuration) == "0s")
            #expect(LocalAttachment.formatTimestamp(badDuration, includeHours: false) == "00:00")
            #expect(LocalAttachment.formatTimestamp(badDuration, includeHours: true) == "00:00:00")
        }
        // Huge finite positive durations must clamp safely before Int conversion without trapping.
        for hugeDuration in [Double.greatestFiniteMagnitude, 1e20] {
            let note = VoiceNote(title: "Huge", durationSeconds: hugeDuration, source: .importedAudio, transcript: "ok")
            #expect(note.formattedDuration == "99999:59:59")
            #expect(LocalAttachment.formatDuration(hugeDuration) == "99999h 59m")
            #expect(LocalAttachment.formatTimestamp(hugeDuration, includeHours: false) == "99999:59:59")
            #expect(LocalAttachment.formatTimestamp(hugeDuration, includeHours: true) == "99999:59:59")
        }
        #expect(VoiceNote(title: "Long", durationSeconds: 3665, source: .importedAudio, transcript: "ok").formattedDuration == "1:01:05")
        #expect(LocalAttachment.formatDuration(3665) == "1h 1m")
        #expect(LocalAttachment.formatTimestamp(3665, includeHours: false) == "01:01:05")

        // 240-char unbroken title + CJK + RTL + emoji matching.
        let longTitle = String(repeating: "UltraLongMeetingRecordingTitle_", count: 8)
        let unicodeNote = VoiceNote(
            title: longTitle,
            durationSeconds: 61,
            source: .liveMic,
            transcript: "日本語のメモ مرحبا بالعالم 🎙️ zero-leak audio check",
            summary: "Checked offline transcription"
        )
        #expect(unicodeNote.matches(query: ""))
        #expect(unicodeNote.matches(query: "   "))
        #expect(unicodeNote.matches(query: "日本語 🎙️ offline"))
        #expect(unicodeNote.matches(query: "مرحبا"))
        #expect(!unicodeNote.matches(query: "日本語 missing-token"))

        // VoiceText.spoken strips think blocks, fenced code blocks, URLs, and formatting cleanly.
        let noisyMarkdown = """
        <think>internal chain of thought\nmulti-line</think>
        ### Heading
        > Quoted **bold** and ~~struck~~ `code()` plus https://example.invalid/a/b?x=1
        ```python
        print("do not read aloud")
        ```
        - Item one
        - Item two
        """
        let spoken = VoiceText.spoken(from: noisyMarkdown)
        #expect(!spoken.contains("internal chain of thought"))
        #expect(!spoken.contains("do not read aloud"))
        #expect(!spoken.contains("https://example.invalid"))
        #expect(spoken.contains("Code block omitted."))
        #expect(spoken.contains("Heading"))
        #expect(spoken.contains("bold"))
        #expect(VoiceText.spoken(from: "   \n  ").isEmpty)
        #expect(VoiceText.spoken(from: "<think>only thought</think>\n\n").isEmpty)

        // VoiceText.merge handles rapid incremental dictation merges cleanly.
        #expect(VoiceText.merge(prefix: "", transcript: "  hello  ") == "hello")
        #expect(VoiceText.merge(prefix: "Hello", transcript: "world") == "Hello world")
        #expect(VoiceText.merge(prefix: "Hello ", transcript: "world") == "Hello world")
        #expect(VoiceText.merge(prefix: "Hello\n", transcript: "world") == "Hello\nworld")
        #expect(VoiceText.merge(prefix: "Hello", transcript: "   ") == "Hello")

        // VoiceNoteSummarizer handles empty, markdown headers, "- None", and quoted source citations.
        let emptyParsed = VoiceNoteSummarizer.parse(response: "   \n ")
        #expect(emptyParsed.summary.isEmpty && emptyParsed.actionItems.isEmpty && emptyParsed.sources.isEmpty)

        let mdResponse = """
        ## Summary
        Reviewed Q4 audio pipeline.

        **Action Items:**
        - [ ] Ship offline gate | Source: “block downloads in local only”
        - None
        """
        let parsed = VoiceNoteSummarizer.parse(response: mdResponse)
        #expect(parsed.summary == "Reviewed Q4 audio pipeline.")
        #expect(parsed.actionItems == ["Ship offline gate"])
        #expect(parsed.sources["Ship offline gate"] == "block downloads in local only")
    }

    // MARK: - 7. MemoryGovernor Coexistence Between Heavy Local LLM & Supertonic 3 Voice

    @Test("MemoryGovernor tracks supertonicVoice auxiliary lease alongside heavy localChat and evicts it cleanly under critical memory pressure")
    func memoryGovernorSupertonicCoexistenceAndPressureEviction() throws {
        struct GovCfg: Encodable { let heavyIdleTimeoutSecs: UInt64 }
        struct HeavyReq: Encodable { let kind, modelId: String; let estimatedBytes: UInt64 }
        struct HeavyPlan: Decodable { let blockedByInFlight: String? }
        struct AuxAcqReq: Encodable { let kind: String; let estimatedBytes: UInt64 }
        struct AuxAcqRes: Decodable { let acquired: Bool }
        struct AuxRelReq: Encodable { let kind: String }
        struct AuxRelRes: Decodable { let evictImmediately: Bool }
        struct PressureReq: Encodable { let level: String }
        struct PressureRes: Decodable { let evictHeavy: String?; let evictAuxiliaries: [String] }
        struct Snapshot: Decodable {
            let activeHeavy: String?
            let activeAuxiliaries: [String]
            let activeAuxiliaryBytes: UInt64
        }

        let gov = try CloakFFIHandle(kind: "memory_governor", config: GovCfg(heavyIdleTimeoutSecs: 120))
        let llmBytes: UInt64 = 14 << 30
        let voiceBytes: UInt64 = 260 << 20

        let plan: HeavyPlan = try gov.call("acquire_heavy", params: HeavyReq(kind: "localChat", modelId: "qwen4-35b", estimatedBytes: llmBytes))
        #expect(plan.blockedByInFlight == nil)

        let auxAcq: AuxAcqRes = try gov.call("acquire_auxiliary", params: AuxAcqReq(kind: "supertonicVoice", estimatedBytes: voiceBytes))
        #expect(auxAcq.acquired)
        let duringPlayback: Snapshot = try gov.call("snapshot")
        #expect(duringPlayback.activeHeavy == "localChat")
        #expect(duringPlayback.activeAuxiliaries.contains("supertonicVoice"))
        #expect(duringPlayback.activeAuxiliaryBytes == voiceBytes)

        // Release returns false because SupertonicVoice has a 60s idle grace timeout.
        let rel: AuxRelRes = try gov.call("release_auxiliary", params: AuxRelReq(kind: "supertonicVoice"))
        #expect(!rel.evictImmediately)

        // Critical OS memory pressure evicts idle SupertonicVoice cleanly.
        let pressure: PressureRes = try gov.call("handle_memory_pressure", params: PressureReq(level: "critical"))
        #expect(pressure.evictAuxiliaries.contains("supertonicVoice"))

        let afterEvict: Snapshot = try gov.call("snapshot")
        #expect(!afterEvict.activeAuxiliaries.contains("supertonicVoice"))
        #expect(afterEvict.activeAuxiliaryBytes == 0)
    }

    // MARK: - 8. Concurrent VoiceNotesStore Stress Safety

    @Test("Concurrent VoiceNotesStore save and search tasks complete cleanly without data loss or corruption")
    func concurrentVoiceNotesStoreAccess() async throws {
        let dir = try Self.makeTempDir(prefix: "voice-concurrent")
        defer { try? FileManager.default.removeItem(at: dir) }
        let store = VoiceNotesStore(folder: dir)

        try await withThrowingTaskGroup(of: Void.self) { group in
            for i in 0..<12 {
                group.addTask {
                    let note = VoiceNote(
                        title: "Concurrent Note \(i)",
                        durationSeconds: Double(i * 10),
                        source: i.isMultiple(of: 2) ? .liveMic : .importedAudio,
                        transcript: "Deterministic concurrent audio transcript entry \(i)"
                    )
                    _ = try store.save(note)
                    _ = store.search("entry \(i)")
                }
            }
            try await group.waitForAll()
        }

        let checked = store.loadChecked()
        #expect(checked.corruption == nil)
        #expect(checked.notes.count == 12)
    }
}
