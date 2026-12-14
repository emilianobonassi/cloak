import Foundation

public enum VoiceText {
    private static let rules: [(String, String)] = [
        (#"(?s)<think>.*?</think>"#, " "), (#"(?s)```[^\n]*\n?.*?```"#, " Code block omitted. "),
        (#"!\[([^\]]*)\]\([^\)]+\)"#, "$1"), (#"\[([^\]]+)\]\([^\)]+\)"#, "$1"),
        (#"https?://\S+"#, "link"), (#"`([^`]+)`"#, "$1"),
        (#"(?m)^\s{0,3}#{1,6}\s+"#, ""), (#"(?m)^\s*>\s?"#, ""), (#"(?m)^\s*[-*+]\s+"#, ""),
        (#"(?m)^\s*([-*_]){3,}\s*$"#, " "),
        (#"\*\*([^\*]+)\*\*"#, "$1"), (#"__([^_]+)__"#, "$1"), (#"~~([^~]+)~~"#, "$1"),
        (#"(?<!\w)\*([^\*\n]+)\*(?!\w)"#, "$1"), (#"(?<!\w)_([^_\n]+)_(?!\w)"#, "$1"),
        (#"\s*\n+\s*"#, ". "), (#"\.\s*\."#, "."), (#"[ \t]{2,}"#, " "),
    ]

    public static func spoken(from markdown: String) -> String {
        var text = markdown.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return "" }
        for (pattern, template) in rules {
            if let regex = try? NSRegularExpression(pattern: pattern) {
                text = regex.stringByReplacingMatches(in: text, range: NSRange(text.startIndex..., in: text), withTemplate: template)
            }
        }
        let cleaned = text.trimmingCharacters(in: .whitespacesAndNewlines)
        return cleaned == "." ? "" : cleaned
    }

    public static func merge(prefix: String, transcript: String) -> String {
        let cleaned = transcript.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleaned.isEmpty else { return prefix }
        guard !prefix.isEmpty else { return cleaned }
        return (prefix.last?.isWhitespace == true || prefix.last?.isNewline == true) ? prefix + cleaned : prefix + " " + cleaned
    }
}

public enum VoiceSessionPolicy {
    public enum MicrophoneAccess: Equatable, Sendable { case authorized, notDetermined, denied, restricted }
    public static let offlineAssetBlockedMessage = "Apple's speech language model isn't downloaded yet. Switch to All modes (and exit Local only, Anon only, or Offline Session) briefly to download it, then switch back."
    public static let audioDeviceChangedMessage = "Microphone changed mid-recording. Recording stopped — start again to continue."
    public static func microphoneDenialMessage(for access: MicrophoneAccess) -> (message: String, openSettings: Bool)? {
        access == .denied ? ("Allow Microphone access for Cloak in System Settings to use Local Voice.", true)
            : access == .restricted ? ("Microphone access is restricted by device policy or Screen Time on this Mac.", false) : nil
    }
    public static func canDownloadSpeechAssets(securityProfileRaw: String, offlineSessionEnforced: Bool) -> Bool { !offlineSessionEnforced && securityProfileRaw == "privateCloud" }
    public static func shouldAutoSaveInterrupted(wasListening: Bool, isListening: Bool, hadRecordingStart: Bool) -> Bool { wasListening && !isListening && hadRecordingStart }
}
