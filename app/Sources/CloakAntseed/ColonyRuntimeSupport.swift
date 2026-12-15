import CloakControl
import CloakFFI
import CryptoKit
import Foundation
#if canImport(AppKit)
import AppKit
#endif
#if canImport(CFNetwork)
import CFNetwork
#endif
#if canImport(Darwin)
import Darwin
#endif
#if canImport(IOKit)
import IOKit.ps
#endif

// MARK: - Wave 1: Exact-Effect ApprovalBindingV3 Preflight & Execution-Time Revalidation

/// Shared exact-effect approval helper for Antseed value-moving actions and Colony payout links.
public enum AntseedApprovalPreflight {
    public static func canonicalArgsDigest(_ arguments: [String: String]) -> String {
        let sorted = arguments.keys.sorted().map { k in
            let ek = escapeJSONString(k)
            let ev = escapeJSONString(arguments[k] ?? "")
            return "\"\(ek)\":\"\(ev)\""
        }.joined(separator: ",")
        let payload = "{\(sorted)}"
        let digest = SHA256.hash(data: Data(payload.utf8)).map { String(format: "%02x", $0) }.joined()
        return "sha256:\(digest)"
    }

    private static func escapeJSONString(_ raw: String) -> String {
        var out = ""
        out.reserveCapacity(raw.count)
        for ch in raw {
            switch ch {
            case "\"": out += "\\\""
            case "\\": out += "\\\\"
            case "\n": out += "\\n"
            case "\r": out += "\\r"
            case "\t": out += "\\t"
            default: out.append(ch)
            }
        }
        return out
    }

    public static func stage(for action: AntseedAction) -> ApprovalStage {
        switch action {
        case .sellerRegister: .finalPublish
        case .authorizeSelf, .buyerWithdraw, .stake, .extend, .maxLock, .claimRewards, .withdraw: .claimOrFund
        case .withdrawPreview: .execute
        }
    }

    public static func makeBinding(
        opId: String,
        stage: ApprovalStage,
        destination: String,
        arguments: [String: String],
        maxCostMicroUSD: UInt64 = 0,
        currency: String = "USDC",
        policyEpoch: UInt64,
        postureHash: String,
        ttlSeconds: TimeInterval = 300,
        now: Date = .now
    ) -> ApprovalBindingV3 {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime]
        let expiry = formatter.string(from: now.addingTimeInterval(max(30, ttlSeconds)))
        let nonceBytes = (0..<16).map { _ in UInt8.random(in: 0...255) }
        let nonce = nonceBytes.map { String(format: "%02x", $0) }.joined()
        return ApprovalBindingV3(
            schemaVersion: 3,
            approvalId: UUID(),
            operationKind: opId,
            stage: stage,
            destination: destination.trimmingCharacters(in: .whitespacesAndNewlines),
            artifactOrArgsSha256: canonicalArgsDigest(arguments),
            maxCostMicroUsd: maxCostMicroUSD,
            currency: currency,
            expiresAtRfc3339: expiry,
            policyEpoch: policyEpoch,
            postureHash: postureHash,
            challengeNonce: nonce,
            approvingPrincipalId: UUID(),
            approvingDeviceId: "local-macos-owner"
        )
    }

    /// Revalidates an approved binding immediately before execution (signing / CLI dispatch).
    /// Returns `nil` when valid, or an actionable error message explaining what drifted.
    public static func revalidateBeforeExecution(
        _ binding: ApprovalBindingV3,
        expectedStage: ApprovalStage,
        liveDestination: String,
        liveArguments: [String: String],
        livePolicyEpoch: UInt64,
        livePostureHash: String,
        now: Date = .now
    ) -> String? {
        guard binding.schemaVersion == 3 else {
            return "Unsupported approval binding schema v\(binding.schemaVersion)."
        }
        guard binding.stage == expectedStage else {
            return "Approval stage mismatch (\(binding.stage.rawValue) cannot authorize \(expectedStage.rawValue))."
        }
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime]
        guard let expiry = formatter.date(from: binding.expiresAtRfc3339), now < expiry else {
            return "Approval expired before execution. Review and authorize again."
        }
        guard binding.destination == liveDestination.trimmingCharacters(in: .whitespacesAndNewlines) else {
            return "Target destination changed after owner approval. Re-approve before continuing."
        }
        guard binding.artifactOrArgsSha256 == canonicalArgsDigest(liveArguments) else {
            return "Action parameters changed after owner approval. Re-approve before continuing."
        }
        guard livePolicyEpoch > 0, livePostureHash.hasPrefix("sha256:"), livePostureHash.count == 71 else {
            return "Authoritative Rust policy posture hash unavailable. Refresh Cloak policy state and approve again."
        }
        guard binding.policyEpoch == livePolicyEpoch, binding.postureHash == livePostureHash else {
            return "Security posture changed after owner approval. Check Settings and approve again."
        }
        return nil
    }
}

// MARK: - Wave 2: Dynamic Model-Sized MemoryGovernor Leases

public enum ColonyMemorySizing {
    public static let minLeaseBytes: UInt64 = 2 * 1_073_741_824
    public static let defaultLeaseBytes: UInt64 = 4 * 1_073_741_824

    /// Computes unified-memory reservation size (in bytes) for MemoryGovernor work leases.
    /// Prefers measured weight bytes (+25% KV headroom) when known; otherwise maps Colony model tiers.
    public static func estimatedLeaseBytes(
        service: String,
        pin: String,
        modelName: String,
        knownWeightBytes: UInt64? = nil
    ) -> UInt64 {
        if let weights = knownWeightBytes, weights > 0 {
            let headroom = weights / 4
            let (total, overflow) = weights.addingReportingOverflow(headroom)
            return max(minLeaseBytes, overflow ? UInt64.max : total)
        }
        let haystack = "\(service) \(pin) \(modelName)".lowercased()
        let gib: UInt64
        if haystack.contains("glm-5.3") || haystack.contains("glm-4") || haystack.contains("110g") || haystack.contains("120b") {
            gib = 120
        } else if haystack.contains("70b") || haystack.contains("72b") || haystack.contains("65b") {
            gib = 48
        } else if haystack.contains("27b") || haystack.contains("30b") || haystack.contains("32b") || haystack.contains("35b") {
            gib = 24
        } else if haystack.contains("14b") || haystack.contains("12b") {
            gib = 14
        } else if haystack.contains("8b") || haystack.contains("9b") || haystack.contains("7b") {
            gib = 10
        } else if haystack.contains("2b") || haystack.contains("3b") || haystack.contains("4b") {
            gib = 4
        } else {
            return defaultLeaseBytes
        }
        return max(minLeaseBytes, gib * 1_073_741_824)
    }

    public static func formattedGiB(_ bytes: UInt64) -> String {
        let gib = Double(bytes) / 1_073_741_824.0
        if gib.rounded() == gib { return "\(Int(gib)) GiB" }
        return String(format: "%.1f GiB", gib)
    }
}

// MARK: - Wave 2: External AntseedColony.app Collision & VPN/Proxy Diagnostics

public struct ColonyExternalAppStatus: Equatable, Sendable {
    public var isRunning: Bool
    public var matchedProcesses: [String]

    public init(isRunning: Bool = false, matchedProcesses: [String] = []) {
        self.isRunning = isRunning
        self.matchedProcesses = matchedProcesses
    }

    public var collisionNotice: String? {
        guard isRunning else { return nil }
        let names = matchedProcesses.isEmpty ? "AntseedColony.app" : matchedProcesses.joined(separator: ", ")
        return "External Colony worker detected (\(names)). Quit it from the menu bar before starting Cloak’s built-in "
            + "worker so both do not drop in and out of the pool or collide on unified memory."
    }
}

public struct ColonyNetworkConflictStatus: Equatable, Sendable {
    public var vpnOrTunnelActive: Bool
    public var systemProxyEnabled: Bool
    public var tunnelInterfaces: [String]

    public init(vpnOrTunnelActive: Bool = false, systemProxyEnabled: Bool = false, tunnelInterfaces: [String] = []) {
        self.vpnOrTunnelActive = vpnOrTunnelActive
        self.systemProxyEnabled = systemProxyEnabled
        self.tunnelInterfaces = tunnelInterfaces
    }

    public var hasPotentialConflict: Bool { vpnOrTunnelActive || systemProxyEnabled }

    public var diagnosticHint: String? {
        guard hasPotentialConflict else { return nil }
        var parts: [String] = []
        if vpnOrTunnelActive {
            let ifaces = tunnelInterfaces.isEmpty ? "VPN tunnel" : "VPN/tunnel (\(tunnelInterfaces.prefix(3).joined(separator: ", ")))"
            parts.append(ifaces)
        }
        if systemProxyEnabled { parts.append("system HTTP/SOCKS proxy") }
        return "Active \(parts.joined(separator: " and ")) detected. If connecting to the pool stalls, "
            + "pause VPN, proxy, or firewall apps and retry."
    }
}

public enum ColonyEnvironmentDiagnostics {
    private static let externalColonyTokens = [
        "antseedcolony",
        "antseed colony",
        "antseedmacworker",
        "antseed-pool-worker",
        "com.antseed.colony",
    ]

    /// Detects running external `AntseedColony.app` / `AntseedMacWorker` processes using Darwin APIs (zero shell exec).
    @MainActor
    public static func detectExternalColony() -> ColonyExternalAppStatus {
        var found: [String] = []
        #if canImport(AppKit)
        for app in NSWorkspace.shared.runningApplications {
            let bundle = (app.bundleIdentifier ?? "").lowercased()
            let name = (app.localizedName ?? "").lowercased()
            let exec = (app.executableURL?.lastPathComponent ?? "").lowercased()
            if externalColonyTokens.contains(where: { bundle.contains($0) || name.contains($0) || exec.contains($0) }) {
                let label = app.localizedName ?? app.executableURL?.lastPathComponent ?? app.bundleIdentifier ?? "AntseedColony"
                if !found.contains(label) { found.append(label) }
            }
        }
        #endif
        #if canImport(Darwin)
        for procName in runningBSDProcessNames() {
            let lower = procName.lowercased()
            if externalColonyTokens.contains(where: { lower.contains($0) }) && !found.contains(procName) {
                found.append(procName)
            }
        }
        #endif
        return ColonyExternalAppStatus(isRunning: !found.isEmpty, matchedProcesses: found)
    }

    #if canImport(Darwin)
    private static func runningBSDProcessNames() -> [String] {
        var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_ALL, 0]
        var size = 0
        guard sysctl(&mib, 3, nil, &size, nil, 0) == 0, size > 0 else { return [] }
        let count = size / MemoryLayout<kinfo_proc>.stride + 16
        var procs = Array(repeating: kinfo_proc(), count: count)
        var actualSize = count * MemoryLayout<kinfo_proc>.stride
        guard sysctl(&mib, 3, &procs, &actualSize, nil, 0) == 0 else { return [] }
        let actualCount = min(count, actualSize / MemoryLayout<kinfo_proc>.stride)
        var names: [String] = []
        for i in 0..<actualCount {
            let comm = procs[i].kp_proc.p_comm
            let name = withUnsafeBytes(of: comm) { raw -> String in
                let bytes = raw.prefix { $0 != 0 }
                return String(decoding: bytes, as: UTF8.self)
            }
            if !name.isEmpty { names.append(name) }
        }
        return names
    }
    #endif

    /// Detects active VPN/tunnel interfaces (with non-link-local addresses) and system proxies.
    public static func detectNetworkConflicts() -> ColonyNetworkConflictStatus {
        var tunnels: [String] = []
        #if canImport(Darwin)
        var ifaddrPtr: UnsafeMutablePointer<ifaddrs>?
        if getifaddrs(&ifaddrPtr) == 0, let first = ifaddrPtr {
            defer { freeifaddrs(first) }
            var cur: UnsafeMutablePointer<ifaddrs>? = first
            while let ptr = cur {
                defer { cur = ptr.pointee.ifa_next }
                let flags = Int32(ptr.pointee.ifa_flags)
                guard (flags & IFF_UP) != 0, (flags & IFF_RUNNING) != 0, (flags & IFF_LOOPBACK) == 0,
                      let addr = ptr.pointee.ifa_addr else { continue }
                let iface = String(cString: ptr.pointee.ifa_name)
                guard iface.hasPrefix("utun") || iface.hasPrefix("ipsec") || iface.hasPrefix("ppp") else { continue }
                let family = Int32(addr.pointee.sa_family)
                if family == AF_INET {
                    var ip = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
                    let sin = addr.withMemoryRebound(to: sockaddr_in.self, capacity: 1) { $0.pointee.sin_addr }
                    var mutable = sin
                    if inet_ntop(AF_INET, &mutable, &ip, socklen_t(INET_ADDRSTRLEN)) != nil {
                        let s = String(decoding: ip.prefix { $0 != 0 }.map(UInt8.init(bitPattern:)), as: UTF8.self)
                        if !s.hasPrefix("169.254.") && !tunnels.contains(iface) { tunnels.append(iface) }
                    }
                } else if family == AF_INET6 {
                    var ip = [CChar](repeating: 0, count: Int(INET6_ADDRSTRLEN))
                    let sin6 = addr.withMemoryRebound(to: sockaddr_in6.self, capacity: 1) { $0.pointee.sin6_addr }
                    var mutable = sin6
                    if inet_ntop(AF_INET6, &mutable, &ip, socklen_t(INET6_ADDRSTRLEN)) != nil {
                        let s = String(decoding: ip.prefix { $0 != 0 }.map(UInt8.init(bitPattern:)), as: UTF8.self).lowercased()
                        if !s.hasPrefix("fe80:") && !tunnels.contains(iface) { tunnels.append(iface) }
                    }
                }
            }
        }
        #endif
        var proxyEnabled = false
        #if canImport(CFNetwork)
        if let settings = CFNetworkCopySystemProxySettings()?.takeRetainedValue() as? [String: Any] {
            let http = (settings["HTTPEnable"] as? Int) == 1
            let https = (settings["HTTPSEnable"] as? Int) == 1
            let socks = (settings["SOCKSEnable"] as? Int) == 1
            proxyEnabled = http || https || socks
        }
        #endif
        return ColonyNetworkConflictStatus(
            vpnOrTunnelActive: !tunnels.isEmpty,
            systemProxyEnabled: proxyEnabled,
            tunnelInterfaces: tunnels.sorted()
        )
    }

    /// Reads an optional external `activity.log` safely (rejecting symlinks and bounding to 64 KiB).
    public static func readBoundedExternalLog(at url: URL, maxBytes: Int = 65_536) -> String? {
        var st = stat()
        guard lstat(url.path, &st) == 0,
              (st.st_mode & S_IFMT) == S_IFREG,
              st.st_uid == getuid(),
              let handle = try? FileHandle(forReadingFrom: url) else { return nil }
        defer { try? handle.close() }
        let fileSize = UInt64(max(0, st.st_size))
        if fileSize > UInt64(maxBytes) {
            try? handle.seek(toOffset: fileSize - UInt64(maxBytes))
        }
        guard let data = try? handle.readToEnd(), !data.isEmpty else { return nil }
        return String(decoding: data, as: UTF8.self)
    }

    public static var defaultExternalColonyLogURL: URL {
        FileManager.default.homeDirectoryForCurrentUser
            .appending(path: "Library/Application Support/AntseedColonyFree/activity.log")
    }

    /// Scrubs private pool URLs, wallet addresses, private keys, payout codes, and Cloak FFI secrets.
    public static func scrubText(_ raw: String) -> String {
        var text = raw
        text = text.replacing(#/wss?:\/\/[^\s"'<>]+/#, with: "[REDACTED_POOL_URL]")
        text = text.replacing(#/https?:\/\/[^\s"'<>]*sslip\.io[^\s"'<>]*/#, with: "[REDACTED_PRIVATE_URL]")
        text = text.replacing(#/antseed-link:[A-Za-z0-9_\-+=]+/#, with: "antseed-link:[REDACTED]")
        text = text.replacing(#/0x[A-Fa-f0-9]{64}/#, with: "0x[REDACTED_HEX64]")
        text = text.replacing(#/0x[A-Fa-f0-9]{40}/#, with: "0x[REDACTED_ADDR]")
        text = text.replacing(#/MAL1-[A-Za-z0-9_\-]+/#, with: "[REDACTED_INVITE]")
        text = text.replacing(#/(?i)(bearer\s+)[A-Za-z0-9._\-]{12,}/#, with: "$1[REDACTED_TOKEN]")

        if let payload = try? JSONSerialization.data(withJSONObject: ["raw": text]),
           let jsonStr = String(data: payload, encoding: .utf8),
           let out = try? CloakFFI.invokeRawJSONData("diagnostics.redact_text", rawParamsJSON: jsonStr),
           let obj = try? JSONSerialization.jsonObject(with: out) as? [String: Any],
           let redacted = obj["redacted"] as? String {
            return redacted
        }
        return text
    }

    @MainActor
    public static func buildScrubbedDiagnosticReport(
        worker: ColonyWorker,
        externalLogURL: URL? = defaultExternalColonyLogURL
    ) -> String {
        var lines: [String] = []
        lines.append("=== Regents Cloak · Antseed Colony Diagnostics (Scrubbed) ===")
        lines.append("Timestamp: \(ISO8601DateFormatter().string(from: .now))")
        lines.append("Phase: \(worker.phase)")
        lines.append("Chain: \(worker.plan.chain.rawValue)")
        lines.append("Service: \(worker.plan.trimmedService.isEmpty ? "(unset)" : worker.plan.trimmedService)")
        lines.append("Free requests/hr: \(worker.plan.freePerHour)")
        if let leaseBytes = worker.activeLeaseBytes {
            lines.append("Active MemoryGovernor lease: \(ColonyMemorySizing.formattedGiB(leaseBytes))")
        }
        let extSummary = worker.externalColony.isRunning
            ? "YES (\(worker.externalColony.matchedProcesses.joined(separator: ", ")))"
            : "no"
        lines.append("External Colony app running: \(extSummary)")
        lines.append("VPN/Proxy conflict hint: \(worker.networkConflicts.diagnosticHint ?? "none detected")")
        let hc = worker.hostConditions
        lines.append(
            "Host conditions: battery=\(hc.onBattery), lowPower=\(hc.lowPowerMode), "
                + "thermalHigh=\(hc.thermalSeriousOrCritical), ramOK=\(hc.ramHeadroomSufficient)"
        )
        if let prot = worker.protection {
            lines.append("Protection: \(prot.summary)")
        }
        if let verdict = worker.poolCodeVerdict {
            lines.append("Pool contract verdict: \(verdict)")
        }
        if let msg = worker.message {
            lines.append("Last worker message: \(msg)")
        }
        if let events = worker.session?.events, !events.isEmpty {
            lines.append("")
            lines.append("--- Cloak Colony Session Events (latest \(events.count)) ---")
            for ev in events {
                lines.append("[\(ISO8601DateFormatter().string(from: ev.date))] \(ev.text)")
            }
        }
        if let logURL = externalLogURL, let external = readBoundedExternalLog(at: logURL) {
            lines.append("")
            lines.append("--- External AntseedColonyFree/activity.log (tail, scrubbed) ---")
            lines.append(external)
        }
        return scrubText(lines.joined(separator: "\n"))
    }
}

// MARK: - Wave 2: Live macOS Host Conditions Sensor

public enum AntseedLiveHostMonitor {
    public static func sample(
        requiredMemoryBytes: UInt64 = ColonyMemorySizing.defaultLeaseBytes,
        pauseOnBattery: Bool = true,
        pauseOnHighThermal: Bool = true,
        darkbloomServingActive: Bool = false,
        localInferenceOrTrainingActive: Bool = false
    ) -> AntseedHostConditions {
        var onBattery = false
        #if canImport(IOKit)
        if let info = IOPSCopyPowerSourcesInfo()?.takeRetainedValue(),
           let sources = IOPSCopyPowerSourcesList(info)?.takeRetainedValue() as? [CFTypeRef] {
            onBattery = sources.contains { src in
                let desc = IOPSGetPowerSourceDescription(info, src)?.takeUnretainedValue() as? [String: Any]
                let powerState = desc?[kIOPSPowerSourceStateKey as String] as? String
                return powerState == (kIOPSBatteryPowerValue as String)
            }
        }
        #endif
        let thermal = ProcessInfo.processInfo.thermalState
        let highThermal = thermal == .serious || thermal == .critical
        let physical = ProcessInfo.processInfo.physicalMemory
        let ramOK = physical >= requiredMemoryBytes
        return AntseedHostConditions(
            onBattery: onBattery,
            pauseOnBattery: pauseOnBattery,
            lowPowerMode: ProcessInfo.processInfo.isLowPowerModeEnabled,
            thermalSeriousOrCritical: highThermal,
            pauseOnHighThermal: pauseOnHighThermal,
            inQuietHours: false,
            ramHeadroomSufficient: ramOK,
            darkbloomServingActive: darkbloomServingActive,
            localInferenceOrTrainingActive: localInferenceOrTrainingActive
        )
    }
}

// MARK: - Unified Action-Graph Readiness Model (Humans & Agents)

public enum AntseedActionStatus: String, Codable, Equatable, Sendable {
    case done
    case actionNeeded
    case blocked
}

public enum AntseedActionIntent: String, Codable, Equatable, Sendable {
    case importColonyJoin
    case inspectColonyPool
    case setColonyFreeLimit
    case openLocalModels
    case refreshLocalModels
    case useChatModel
    case recheckExternalColony
    case startColony
    case switchToColony
    case checkCliSetup
    case startBuyer
    case refreshBuyerModels
    case browseFreeOffers
    case browseNetwork
    case refreshBalance
    case switchToUse
    case stopRestoredSeller
    case switchToAnts
    case copyWalletAddress
}

public struct AntseedReadinessStep: Identifiable, Equatable, Sendable {
    public let id: String
    public let status: AntseedActionStatus
    public let title: String
    public let detail: String
    public let buttonLabel: String?
    public let intent: AntseedActionIntent?

    public init(
        id: String,
        status: AntseedActionStatus,
        title: String,
        detail: String,
        buttonLabel: String? = nil,
        intent: AntseedActionIntent? = nil
    ) {
        self.id = id
        self.status = status
        self.title = title
        self.detail = detail
        self.buttonLabel = buttonLabel
        self.intent = intent
    }
}

/// Pure deterministic action-graph evaluator for every Antseed + Colony screen so users and agents
/// never hit a dead end when a wallet, deposit, ETH gas, local model, CLI, or Join file is missing.
public enum AntseedActionGraph {
    @MainActor
    public static func colonySteps(
        worker: ColonyWorker,
        localModels: [AntseedLocalModel],
        chosenModel: AntseedLocalModel?,
        chatModel: AntseedLocalModel?
    ) -> [AntseedReadinessStep] {
        guard !worker.active else { return [] }
        var steps: [AntseedReadinessStep] = []

        if let collision = worker.externalColony.collisionNotice {
            steps.append(AntseedReadinessStep(
                id: "colony.external",
                status: .blocked,
                title: "Quit external Antseed Colony app",
                detail: collision,
                buttonLabel: "Re-check",
                intent: .recheckExternalColony
            ))
        }

        let poolReady = worker.plan.poolProblem == nil && worker.plan.serviceProblem == nil && worker.plan.pinProblem == nil
        if !poolReady {
            let needsPool = worker.plan.poolProblem != nil
            steps.append(AntseedReadinessStep(
                id: "colony.pool",
                status: .actionNeeded,
                title: needsPool ? "Add a Colony pool" : "Pick a pool service",
                detail: needsPool
                    ? "Import the pool operator’s .command Join file (read as plain text) or paste a wss:// pool address."
                    : "Inspect the pool to pick a supported model, or enter the service name from the pool operator.",
                buttonLabel: needsPool ? "Import Join File…" : "Inspect Pool Models",
                intent: needsPool ? .importColonyJoin : .inspectColonyPool
            ))
        } else {
            steps.append(AntseedReadinessStep(
                id: "colony.pool",
                status: .done,
                title: "Pool configured (\(worker.plan.trimmedService))",
                detail: "Ready to connect directly over wss:// with end-to-end encryption."
            ))
        }

        if worker.poolIsFreePool && worker.plan.freePerHour == 0 {
            steps.append(AntseedReadinessStep(
                id: "colony.freeLimit",
                status: .actionNeeded,
                title: "Enable free requests for this Free pool",
                detail: "Free pools price requests at $0 and send zero buyer traffic while Free requests/hr is 0.",
                buttonLabel: "Set to 120/hr",
                intent: .setColonyFreeLimit
            ))
        }

        if localModels.isEmpty {
            steps.append(AntseedReadinessStep(
                id: "colony.model",
                status: .actionNeeded,
                title: "Start a local chat model",
                detail: "No local model server is running yet. Start a model in Cloak Models "
                    + "(mlx-serve / llama-server), Ollama, or LM Studio.",
                buttonLabel: "Open Models",
                intent: .openLocalModels
            ))
        } else if chosenModel == nil {
            steps.append(AntseedReadinessStep(
                id: "colony.model",
                status: .actionNeeded,
                title: "Select a local model to share",
                detail: chatModel != nil
                    ? "Pick your running chat model or choose another local model below."
                    : "Choose one of your running local models in the Local model section below.",
                buttonLabel: chatModel != nil ? "Use Chat Model" : "Refresh Models",
                intent: chatModel != nil ? .useChatModel : .refreshLocalModels
            ))
        } else {
            steps.append(AntseedReadinessStep(
                id: "colony.model",
                status: .done,
                title: "Local model ready (\(chosenModel?.model ?? ""))",
                detail: "Decrypted buyer prompts forward only to this local loopback server."
            ))
        }

        if worker.readiness(model: chosenModel) == nil && !(worker.poolIsFreePool && worker.plan.freePerHour == 0) {
            steps.append(AntseedReadinessStep(
                id: "colony.start",
                status: .actionNeeded,
                title: "Start sharing on Colony",
                detail: "Cloak reserves unified memory via Memory Governor and pauses automatically if local Chat needs RAM.",
                buttonLabel: worker.phase == .failed ? "Retry Sharing" : "Start Sharing",
                intent: .startColony
            ))
        }

        return steps
    }

    @MainActor
    public static func useSteps(mode: AntseedMode) -> [AntseedReadinessStep] {
        guard case .ready = mode.setup else { return [] }
        var steps: [AntseedReadinessStep] = []
        let buyerRunning = mode.buyer == .on || mode.buyer == .outside

        switch mode.wallet {
        case .missing:
            steps.append(AntseedReadinessStep(
                id: "use.wallet",
                status: .actionNeeded,
                title: "Create your Antseed wallet",
                detail: "Antseed generates a local Base wallet automatically the first time you start the buyer.",
                buttonLabel: buyerRunning ? nil : "Start Buyer",
                intent: buyerRunning ? nil : .startBuyer
            ))
        case .locked:
            steps.append(AntseedReadinessStep(
                id: "use.wallet",
                status: .blocked,
                title: "Wallet is locked (passphrase / Antseed Desktop)",
                detail: "Cloak cannot sign with a passphrase-locked wallet. "
                    + "You can still browse Network offers or use Cloak’s built-in Colony tab.",
                buttonLabel: "Open Built-in Colony",
                intent: .switchToColony
            ))
        case .unknown:
            if !mode.readingWallet {
                steps.append(AntseedReadinessStep(
                    id: "use.wallet",
                    status: .blocked,
                    title: "Wallet could not be read",
                    detail: "Recheck the local Antseed CLI to read your wallet address.",
                    buttonLabel: "Check Again",
                    intent: .checkCliSetup
                ))
            }
        case .ready(let address):
            let walletPos = Antseed.hasPositiveDecimal(mode.balance?.walletUSDC)
            let creditsPos = Antseed.hasPositiveDecimal(mode.balance?.depositsAvailable)
            if walletPos == false && creditsPos == false {
                steps.append(AntseedReadinessStep(
                    id: "use.fund",
                    status: .actionNeeded,
                    title: "Account not funded yet ($0 USDC)",
                    detail: "Send at least $1 USDC on Base to \(ShieldedWalletAddressShortener.short(address)) "
                        + "for paid models, or try free offers on Network first.",
                    buttonLabel: "Browse Free Offers",
                    intent: .browseFreeOffers
                ))
            } else if mode.balance == nil && mode.balanceFailure == nil {
                steps.append(AntseedReadinessStep(
                    id: "use.balance",
                    status: .actionNeeded,
                    title: "Check Base USDC balance",
                    detail: "Refresh balance to verify wallet USDC and buyer credits.",
                    buttonLabel: "Refresh Balance",
                    intent: .refreshBalance
                ))
            }
        }

        if !buyerRunning && mode.wallet != .missing {
            steps.append(AntseedReadinessStep(
                id: "use.buyer",
                status: .actionNeeded,
                title: "Start local Antseed buyer",
                detail: "Starts http://127.0.0.1:\(Antseed.buyerPort)/v1 for Cloak Try, Chat, "
                    + "and connected coding agents (Claude Code, Codex, OpenCode).",
                buttonLabel: "Start Buyer",
                intent: .startBuyer
            ))
        } else if buyerRunning && mode.models.isEmpty && !mode.modelsUnavailable {
            steps.append(AntseedReadinessStep(
                id: "use.models",
                status: .actionNeeded,
                title: "Waiting for peer models",
                detail: "Buyer is discovering peers on the network. Refresh or browse Network offers while peers connect.",
                buttonLabel: "Refresh Models",
                intent: .refreshBuyerModels
            ))
        }

        return steps
    }

    @MainActor
    public static func serveSteps(mode: AntseedMode, paid: Bool, nothingListed: Bool) -> [AntseedReadinessStep] {
        guard case .ready = mode.setup else { return [] }
        var steps: [AntseedReadinessStep] = []

        if mode.restoredSeller {
            steps.append(AntseedReadinessStep(
                id: "serve.restored",
                status: .blocked,
                title: "Stop restored seller to change payment mode",
                detail: "Cloak adopted a seller started before launch, so its paid/free flag is unknown until stopped.",
                buttonLabel: "Stop Restored Seller",
                intent: .stopRestoredSeller
            ))
        }

        if mode.localModels.isEmpty {
            steps.append(AntseedReadinessStep(
                id: "serve.localModel",
                status: .actionNeeded,
                title: "Start a local model server",
                detail: "No local models detected. Start a model in Cloak Models, Ollama, or LM Studio, then Refresh.",
                buttonLabel: "Open Models",
                intent: .openLocalModels
            ))
        } else if nothingListed {
            steps.append(AntseedReadinessStep(
                id: "serve.list",
                status: .actionNeeded,
                title: "Save a model to list",
                detail: "Choose a local model below and click Save before starting direct P2P serving "
                    + "(or use Colony for zero-CLI pool sharing).",
                buttonLabel: "Open Colony",
                intent: .switchToColony
            ))
        }

        if paid && !mode.restoredSeller {
            if mode.wallet == .missing {
                steps.append(AntseedReadinessStep(
                    id: "serve.wallet",
                    status: .actionNeeded,
                    title: "Create an Antseed wallet for paid serving",
                    detail: "Paid P2P serving requires an Antseed wallet on Base. Start Buyer or Seller once to initialize it.",
                    buttonLabel: "Go to Use",
                    intent: .switchToUse
                ))
            } else {
                let gasEmpty = mode.sellerStatus?.health?.gas?.depleted == true
                    || Antseed.hasPositiveUnits(mode.ants?.wallet?.eth) == false
                if gasEmpty {
                    steps.append(AntseedReadinessStep(
                        id: "serve.gas",
                        status: .actionNeeded,
                        title: "Add Base ETH for registration gas",
                        detail: "Copy your Antseed wallet address and send a small amount of ETH on Base to register on-chain.",
                        buttonLabel: "Copy Wallet Address",
                        intent: .copyWalletAddress
                    ))
                } else if mode.sellerStatus?.onChain?.registryBound == false {
                    steps.append(AntseedReadinessStep(
                        id: "serve.register",
                        status: .actionNeeded,
                        title: "Register this Mac as a seller",
                        detail: "Use Register in the Readiness section below to bind your wallet on Base."
                    ))
                } else if mode.sellerStatus?.onChain?.eligible == false {
                    steps.append(AntseedReadinessStep(
                        id: "serve.stake",
                        status: .actionNeeded,
                        title: "Stake ANTS for paid eligibility",
                        detail: "Paid sellers need staked ANTS to become eligible for paid buyer routing.",
                        buttonLabel: "Open ANTS",
                        intent: .switchToAnts
                    ))
                }
            }
        }

        return steps
    }

    @MainActor
    public static func antsSteps(mode: AntseedMode) -> [AntseedReadinessStep] {
        guard case .ready = mode.setup else { return [] }
        var steps: [AntseedReadinessStep] = []

        switch mode.wallet {
        case .missing:
            steps.append(AntseedReadinessStep(
                id: "ants.wallet",
                status: .actionNeeded,
                title: "Create an Antseed wallet first",
                detail: "Start Antseed once in Use to create your local Base wallet before staking or claiming ANTS.",
                buttonLabel: "Go to Use",
                intent: .switchToUse
            ))
        case .locked:
            steps.append(AntseedReadinessStep(
                id: "ants.wallet",
                status: .blocked,
                title: "Wallet locked by passphrase or Antseed Desktop",
                detail: "Staking, claiming, and withdrawals cannot be signed inside Cloak while this wallet is locked."
            ))
        case .unknown:
            if !mode.readingWallet {
                steps.append(AntseedReadinessStep(
                    id: "ants.wallet",
                    status: .blocked,
                    title: "Could not read Antseed wallet",
                    detail: "Check Antseed CLI status and try again.",
                    buttonLabel: "Check Again",
                    intent: .checkCliSetup
                ))
            }
        case .ready:
            if Antseed.hasPositiveUnits(mode.ants?.wallet?.eth) == false {
                steps.append(AntseedReadinessStep(
                    id: "ants.gas",
                    status: .actionNeeded,
                    title: "Add Base ETH for transaction gas",
                    detail: "Claiming rewards, staking, extending, Max Lock, and withdrawing ANTS all require a little ETH on Base.",
                    buttonLabel: "Copy Wallet Address",
                    intent: .copyWalletAddress
                ))
            }
            if Antseed.hasPositiveUnits(mode.ants?.wallet?.ants) == false && (mode.positions?.positions ?? []).isEmpty {
                steps.append(AntseedReadinessStep(
                    id: "ants.balance",
                    status: .actionNeeded,
                    title: "No ANTS balance yet",
                    detail: "Send ANTS on Base to your Antseed wallet or earn rewards via Colony / P2P serving "
                        + "before staking with a seller pool.",
                    buttonLabel: "Copy Wallet Address",
                    intent: .copyWalletAddress
                ))
            }
        }
        return steps
    }
}

private enum ShieldedWalletAddressShortener {
    static func short(_ address: String) -> String {
        let trimmed = address.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.count > 12 else { return trimmed }
        return "\(trimmed.prefix(6))…\(trimmed.suffix(4))"
    }
}
