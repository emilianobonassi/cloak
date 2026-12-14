import Foundation

public enum SecurityProfile: String, CaseIterable, Identifiable, Codable, Sendable {
    case localOnly, anonCloud, privateCloud
    public var id: Self { self }

    public var title: String {
        switch self { case .localOnly: "Local only"; case .anonCloud: "Anon only"; case .privateCloud: "All modes" }
    }

    public var updatesPausedTitle: String {
        switch self {
        case .localOnly: "Updates paused in Local-only Mode"
        case .anonCloud: "Updates paused in Anon-only mode"
        case .privateCloud: "Updates paused"
        }
    }

    public var symbol: String {
        switch self { case .localOnly: "lock.laptopcomputer"; case .anonCloud: "theatermasks"; case .privateCloud: "network" }
    }

    public var summary: String {
        switch self {
        case .localOnly: "Only models on this Mac answer. No AI request leaves it."
        case .anonCloud: "Local, plus Anon Inference over Tor, with cover traffic and rewriting always on."
        case .privateCloud: "Every mode. Each cloud provider keeps its own protections and payment."
        }
    }

    public var allowedItems: [String] {
        switch self {
        case .localOnly: [
            "Chat on this Mac, with built-in models or your own local servers",
            "Connected Apps answered on this Mac, free, with the Firewall",
            "Local Access, Projects, voice, and importing local model files already on this Mac",
        ]
        case .anonCloud: [
            "Everything in Local only",
            "Anon Inference, with fresh one-time keys over Tor; cover traffic and rewriting stay on",
            "Connected Apps answered on this Mac or by Anon Inference",
        ]
        case .privateCloud: [
            "Local, NEAR AI, Private Cloud and Anon Inference, each with its own protections",
            "Connected Apps on every route",
            "Optional Darkbloom Earn and cloud integrations",
        ]
        }
    }

    public var blockedItems: [String] {
        switch self {
        case .localOnly: [
            "All external network connections — including Hugging Face model downloads, runtime packs, and offline data downloads",
            "NEAR, Venice, Boundless, Prime Inference, OpenRouter, Engy, DeepInfra, AkashML, Malibu, Chutes, and Anon Inference requests",
            "Cloud wallet balance reads, cloud billing, serving while idle, and cloud integrations",
        ]
        case .anonCloud: [
            "NEAR, Venice, Boundless, Prime Inference, OpenRouter, Engy, DeepInfra, AkashML, Malibu, and Chutes (account- or wallet-linked)",
            "Cloud traffic outside Tor, and turning off cover traffic or rewriting",
            "App name headers, account-linked serving, and integrations that are not anonymous",
        ]
        case .privateCloud: [
            "Nothing: each cloud provider still applies its own privacy, checks and spending rules",
        ]
        }
    }

    public var allowsNear: Bool { self == .privateCloud }
    public var allowsTokenInference: Bool { self == .privateCloud }
    public var allowsZkAPI: Bool { self == .anonCloud || self == .privateCloud }
    public var allowsAnyCloud: Bool { self != .localOnly }
    public var allowsNetworkServing: Bool { self == .privateCloud }
    public var enforcesTorAndCover: Bool { self == .anonCloud }
    public var enforcesPromptRewriting: Bool { self == .anonCloud }
    public var allowsCloudIntegrations: Bool { self == .privateCloud }
    public var allowsBoundlessAttribution: Bool { self == .privateCloud }
    public var allowsDirectModelDownloads: Bool { self == .privateCloud }

    public func refusalMessage(for feature: String) -> String {
        let lower = feature.lowercased()
        let req: SecurityProfile = (lower.contains("zkapi") || lower.contains("anon inference") || lower == "anon") ? .anonCloud : .privateCloud
        return "\(feature) is off under \(title). Choose \(req.title) in Settings → General → Connections."
    }
}

public enum DownloadModeBlockReason: Equatable, Sendable {
    case offlineSession
    case localOnly
    case anonOnly

    public static func evaluate(
        profile: SecurityProfile,
        offlineSessionEnforced: Bool
    ) -> Self? {
        if offlineSessionEnforced { return .offlineSession }
        switch profile {
        case .privateCloud: return nil
        case .localOnly: return .localOnly
        case .anonCloud: return .anonOnly
        }
    }

    public var title: String {
        switch self {
        case .offlineSession: "Strict Offline Session is on"
        case .localOnly: "Local only blocks all external downloads"
        case .anonOnly: "Anon only pauses direct Hugging Face downloads"
        }
    }

    public var detail: String {
        switch self {
        case .offlineSession:
            "Turn off Strict Offline Session and use All modes to download models from Hugging Face."
        case .localOnly:
            "Local only enforces zero external network access. Switch to All modes to download models from Hugging Face, or import a local file instead."
        case .anonOnly:
            "Hugging Face downloads use direct HTTPS and cannot run in Tor-only Anon only mode. Switch to All modes to download, or import a local file instead."
        }
    }

    public var primaryActionTitle: String {
        switch self {
        case .offlineSession: "Go Online & Download"
        case .localOnly, .anonOnly: "Switch to All modes & Download"
        }
    }
}

public enum ChatGuaranteePosture {
    public struct Local: Equatable, Sendable { public let summaryText: String, rowTitle: String, rowState: String, rowDetail: String, isExternal: Bool }
    public struct TokenAccount: Equatable, Sendable { public let state: String, detail: String, usesProviderAccount: Bool }
    public static func local(externalServerName: String?, externalHost: String? = nil) -> Local {
        guard let name = externalServerName?.trimmingCharacters(in: .whitespacesAndNewlines), !name.isEmpty else {
            return Local(summaryText: "Fully local", rowTitle: "Network", rowState: "None", rowDetail: "Runs on this Mac with zero network calls, zero account, and zero cost.", isExternal: false)
        }
        return Local(summaryText: "External local server", rowTitle: "Server", rowState: "External local", rowDetail: "Prompts go to \(name) on this Mac (\(externalHost ?? "127.0.0.1")). Cloak cannot verify whether \(name) or its tools forward requests off this Mac.", isExternal: true)
    }
    public static func tokenAccount(isVenice: Bool, venicePays: VeniceChat.Pays, isSurplus: Bool, surplusPays: SurplusChat.Pays) -> TokenAccount {
        if isVenice, venicePays == .key { return TokenAccount(state: "Venice key", detail: "Prompts are billed to your Venice API key account (DIEM / credits) and can be linked to that account.", usesProviderAccount: true) }
        if isSurplus, surplusPays == .key { return TokenAccount(state: "Surplus key", detail: "Prompts are billed to your Surplus API key account and can be linked to that account.", usesProviderAccount: true) }
        return TokenAccount(state: "None", detail: "Paid per prompt from a dedicated wallet on this Mac, with no provider account or credit card.", usesProviderAccount: false)
    }
}

/// Enforces security-profile and offline-environment boundaries before spawning `mlx_lm.lora`.
public enum LocalLoraLaunchPolicy {
    public struct LaunchPlan: Equatable, Sendable {
        public let modelArgument: String
        public let isLocalPath: Bool
        public let environment: [String: String]
    }

    public enum Refusal: Error, LocalizedError, Equatable, Sendable {
        case hubDownloadBlocked(SecurityProfile)
        public var errorDescription: String? {
            switch self {
            case .hubDownloadBlocked(let profile):
                "Downloading a Hugging Face base model for MLX LoRA uses direct HTTPS and is blocked under \(profile.title). Select a local model folder on this Mac, or switch Connections to All modes (with Strict Offline Session off)."
            }
        }
    }

    public static func isLocalModelDirectory(_ modelRef: String, fileManager: FileManager = .default) -> Bool {
        let trimmed = modelRef.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.hasPrefix("/") || trimmed.hasPrefix("~/") else { return false }
        var expanded = (trimmed as NSString).expandingTildeInPath
        while expanded.count > 1 && expanded.hasSuffix("/") { expanded.removeLast() }
        if ((try? fileManager.attributesOfItem(atPath: expanded))?[.type] as? FileAttributeType) == .typeSymbolicLink {
            return false
        }
        var isDir: ObjCBool = false
        return fileManager.fileExists(atPath: expanded, isDirectory: &isDir) && isDir.boolValue
    }

    public static func prepare(
        modelRef: String,
        effectiveProfile: SecurityProfile,
        baseEnvironment: [String: String] = ProcessInfo.processInfo.environment,
        fileManager: FileManager = .default
    ) -> Result<LaunchPlan, Refusal> {
        let trimmed = modelRef.trimmingCharacters(in: .whitespacesAndNewlines)
        let local = isLocalModelDirectory(trimmed, fileManager: fileManager)
        if !local && effectiveProfile != .privateCloud {
            return .failure(.hubDownloadBlocked(effectiveProfile))
        }
        var env = baseEnvironment
        if effectiveProfile != .privateCloud || local {
            env["HF_HUB_OFFLINE"] = "1"
            env["TRANSFORMERS_OFFLINE"] = "1"
        }
        let resolvedModel = local ? (trimmed as NSString).expandingTildeInPath : trimmed
        return .success(LaunchPlan(modelArgument: resolvedModel, isLocalPath: local, environment: env))
    }
}
