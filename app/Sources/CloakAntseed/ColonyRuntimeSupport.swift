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
        return "External Colony worker detected (\(names)). Quit it from the menu bar before starting Cloak’s built-in worker so both do not drop in and out of the pool or collide on unified memory."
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
        return "Active \(parts.joined(separator: " and ")) detected. If connecting to the pool stalls, pause VPN, proxy, or firewall apps and retry."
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
        lines.append("External Colony app running: \(worker.externalColony.isRunning ? "YES (\(worker.externalColony.matchedProcesses.joined(separator: ", ")))" : "no")")
        lines.append("VPN/Proxy conflict hint: \(worker.networkConflicts.diagnosticHint ?? "none detected")")
        lines.append("Host conditions: battery=\(worker.hostConditions.onBattery), lowPower=\(worker.hostConditions.lowPowerMode), thermalHigh=\(worker.hostConditions.thermalSeriousOrCritical), ramOK=\(worker.hostConditions.ramHeadroomSufficient)")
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
                (IOPSGetPowerSourceDescription(info, src)?.takeUnretainedValue() as? [String: Any])?[kIOPSPowerSourceStateKey as String] as? String == (kIOPSBatteryPowerValue as String)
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
