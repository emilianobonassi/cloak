import CloakControl
import Foundation

public enum CloakMenuStatus {
    public enum Tone: String, Sendable, Equatable { case ready, active, warning, error }

    public struct Snapshot: Sendable, Equatable {
        public var localRequests, cloudRequests: Int
        public var transcribingLocally, torStarting: Bool
        public var torStartingStep: String?
        public var torNeedsAttention, connectedAppsPaused, localModelMissing, modelDownloading, servingActive: Bool

        public init(
            localRequests: Int = 0, cloudRequests: Int = 0, transcribingLocally: Bool = false,
            torStarting: Bool = false, torStartingStep: String? = nil, torNeedsAttention: Bool = false,
            connectedAppsPaused: Bool = false, localModelMissing: Bool = false,
            modelDownloading: Bool = false, servingActive: Bool = false
        ) {
            self.localRequests = max(0, localRequests); self.cloudRequests = max(0, cloudRequests)
            self.transcribingLocally = transcribingLocally; self.torStarting = torStarting
            self.torStartingStep = torStartingStep; self.torNeedsAttention = torNeedsAttention
            self.connectedAppsPaused = connectedAppsPaused; self.localModelMissing = localModelMissing
            self.modelDownloading = modelDownloading; self.servingActive = servingActive
        }
    }

    public struct Presentation: Sendable, Equatable {
        public let title: String
        public let tone: Tone
        public init(title: String, tone: Tone) { self.title = title; self.tone = tone }
    }

    public static func resolve(_ snapshot: Snapshot) -> Presentation {
        let total = snapshot.localRequests + snapshot.cloudRequests
        if total >= 2 {
            return Presentation(title: snapshot.cloudRequests > 0 ? "\(total) requests · \(snapshot.cloudRequests) cloud" : "\(total) local requests", tone: .active)
        }
        if snapshot.transcribingLocally { return Presentation(title: "Transcribing", tone: .active) }
        if snapshot.torStarting {
            let detail = snapshot.torStartingStep?.trimmingCharacters(in: .whitespacesAndNewlines)
            return Presentation(title: detail.flatMap { $0.isEmpty ? nil : $0 } ?? "Connecting Tor…", tone: .active)
        }
        if snapshot.cloudRequests == 1 { return Presentation(title: "1 cloud request", tone: .active) }
        if snapshot.localRequests == 1 { return Presentation(title: "Answering", tone: .active) }
        if snapshot.connectedAppsPaused { return Presentation(title: "Apps paused", tone: .warning) }
        if snapshot.torNeedsAttention { return Presentation(title: "Tor stopped", tone: .error) }
        if snapshot.modelDownloading { return Presentation(title: "Downloading", tone: .active) }
        if snapshot.localModelMissing { return Presentation(title: "Model missing", tone: .warning) }
        if snapshot.servingActive { return Presentation(title: "Earning", tone: .ready) }
        return Presentation(title: "Ready", tone: .ready)
    }
}

/// Shared presentation state for the macOS menu bar popover and classic status menu.
public enum CloakMenuPanelPresentation {
    public enum Tone: String, Sendable, Equatable { case ready, attention, working, off }
    public enum DoorStatus: Sendable, Equatable { case open, closed, refused(String) }

    public struct IncognitoHero: Sendable, Equatable {
        public let isOn: Bool
        public let statusLabel: String
        public let tone: Tone
        public let hostDisplay: String
        public init(isOn: Bool, statusLabel: String, tone: Tone, hostDisplay: String) {
            self.isOn = isOn; self.statusLabel = statusLabel; self.tone = tone; self.hostDisplay = hostDisplay
        }
    }

    public enum LocalModelSlot: Sendable, Equatable {
        case loading(name: String)
        case loaded(name: String, detail: String)
        case emptyNeedsFirstModel
        case idleHidden
    }

    public static func incognitoHero(
        doorPaused: Bool,
        doorState: DoorStatus,
        port: UInt16,
        torRunning: Bool,
        torStarting: Bool = false,
        needsAttention: Bool = false
    ) -> IncognitoHero {
        let host = "localhost:\(port)"
        if doorPaused { return IncognitoHero(isOn: false, statusLabel: "Paused", tone: .attention, hostDisplay: host) }
        if case .refused(let detail) = doorState { return IncognitoHero(isOn: true, statusLabel: detail, tone: .attention, hostDisplay: host) }
        if needsAttention { return IncognitoHero(isOn: true, statusLabel: "Needs attention", tone: .attention, hostDisplay: host) }
        if torStarting { return IncognitoHero(isOn: true, statusLabel: "Starting Tor…", tone: .working, hostDisplay: host) }
        if case .open = doorState { return IncognitoHero(isOn: true, statusLabel: torRunning ? "On · Tor" : "On", tone: .ready, hostDisplay: host) }
        return IncognitoHero(isOn: true, statusLabel: "Standby", tone: .off, hostDisplay: host)
    }

    public static func localModelSlot(
        loadingModelName: String?,
        loadedModelName: String?,
        loadedMemoryDetail: String?,
        knownLocalModelCount: Int,
        installedLocalModelCount: Int,
        hasActiveTransfer: Bool,
        hasExternalLocalServer: Bool
    ) -> LocalModelSlot {
        if let loading = loadingModelName?.trimmingCharacters(in: .whitespacesAndNewlines), !loading.isEmpty {
            return .loading(name: loading)
        }
        if let loaded = loadedModelName?.trimmingCharacters(in: .whitespacesAndNewlines), !loaded.isEmpty {
            return .loaded(name: loaded, detail: loadedMemoryDetail ?? "Loaded in memory")
        }
        if knownLocalModelCount > 0 && installedLocalModelCount == 0 && !hasActiveTransfer && !hasExternalLocalServer {
            return .emptyNeedsFirstModel
        }
        return .idleHidden
    }

    /// Never emits a duplicate "Paused" pill on External Apps; only surfaces active grants when running.
    public static func externalAppsPill(doorPaused: Bool, liveGrantCount: Int) -> (String, Tone)? {
        guard !doorPaused, liveGrantCount > 0 else { return nil }
        return ("\(liveGrantCount) \(liveGrantCount == 1 ? "grant" : "grants")", .ready)
    }
}
