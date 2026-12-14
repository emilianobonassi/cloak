#if CLOAK_DEV_PRIVATE_FUNDS
import CloakFFI; import Darwin; import Foundation; import os

public struct SealPositionDTO: Codable, Equatable, Identifiable, Sendable { public let id, token, symbol, mode: String; public let decimals: UInt8; public var isAaveEarn: Bool { mode == "aave" }; public var cliSpec: String { symbol == "ETH" && mode == "idle" ? "eth" : "\(token):\(mode)" } }
public struct SealProverMemoryDTO: Codable, Equatable, Sendable { public let requiredHeadroomBytes, usableBudgetBytes, activeGovernorBytes, availableHeadroomBytes: UInt64; public let sufficient, recommendUnloadLocalModels: Bool }
public struct SealRegistryDTO: Codable, Equatable, Sendable { public let deploymentId, chainName, pool, aavePool, intentAdapter, rfqAdapter, convertAdapter, defaultRpcUrl, relayerUrl, securityDisclosure, backupWarning: String; public let chainId, deploymentBlock, proverMinHeadroomBytes: UInt64; public let mainnetAudited: Bool; public let pinnedCodeHashCount: Int; public let positions: [SealPositionDTO]; public let proverMemory: SealProverMemoryDTO }
public struct SealAddressSummaryDTO: Codable, Equatable, Sendable { public let suite: UInt8; public let pkHex, fingerprint: String; public let length: Int }
public struct SealBalanceRowDTO: Codable, Equatable, Identifiable, Sendable { public let positionId, token, symbol, mode, shares, assets: String; public let decimals: UInt8; public var id: String { "\(positionId):\(mode)" } }
public struct SealPendingPaymentDTO: Codable, Equatable, Identifiable, Sendable { public let direction, status, commitment, position, shares, source: String; public var id: String { "\(direction):\(commitment)" } }
public struct SealBalanceSnapshotDTO: Codable, Equatable, Sendable { public let block, blockHash: String; public let idleBalances, aaveEarnBalances: [SealBalanceRowDTO]; public let noteCount, reservedNoteCount: Int; public let payments: [SealPendingPaymentDTO] }
public struct SealCliInvocationDTO: Codable, Equatable, Sendable { public let argv: [String]; public let torProxyEnv, seatbeltProfile: String; public let requiresTouchId, executesOnChain: Bool; public let proverMemory: SealProverMemoryDTO; public let disclosures: [String] }
public struct SealBackupReceiptDTO: Codable, Equatable, Sendable { public let path, sha256Hex, modeOctal, format, stack: String; public let bytes: Int }

public enum SealPaymentKind: String, CaseIterable, Identifiable, Codable, Sendable {
    case reclaimable7Day = "Reclaimable (7 days)", finalDirect = "Final (no reclaim)"
    public var id: Self { self }; public var isDirectFinal: Bool { self == .finalDirect }
    public var disclosure: String { isDirectFinal ? "Final on arrival: recipient receives immediately and you cannot reclaim it." : "Default safe mode: recipient claims privately, or you can reclaim after 7 days." }
}
public struct SealRfqQuoteSummary: Codable, Equatable, Sendable {
    public static let pinnedSepoliaAdapter = "0x6CB08b1073CabEBFfE12304979f18526a064e846"
    public static let makerVisibilityNote = "Contacted quote makers see the trading pair, rounded size, and your accepted proof/nullifiers. Export an encrypted backup after private swaps."
    public let sellPosition, buyPosition, shares, toPrecommitment, tradeHash, adapter: String; public let deadline: UInt64
    public var isAdapterPinned: Bool { adapter.trimmingCharacters(in: .whitespacesAndNewlines).caseInsensitiveCompare(Self.pinnedSepoliaAdapter) == .orderedSame }
    public func isExpired(nowUnix: UInt64 = UInt64(Date.now.timeIntervalSince1970)) -> Bool { deadline <= nowUnix }
    public init(sellPosition: String, buyPosition: String, shares: String, toPrecommitment: String, tradeHash: String, adapter: String = Self.pinnedSepoliaAdapter, deadline: UInt64) { self.sellPosition = sellPosition; self.buyPosition = buyPosition; self.shares = shares; self.toPrecommitment = toPrecommitment; self.tradeHash = tradeHash; self.adapter = adapter; self.deadline = deadline }
}
public enum SealBackupState: Equatable, Sendable {
    case requiredBeforeDeposits, verified(path: String, sha256Prefix: String, exportedAt: Date), staleAfterActivity(reason: String)
    public static let mandatoryWarning = "Your 24 recovery words alone do NOT recover private swap quotes, peer payment memos, or pending outgoing payments. Save an encrypted backup file after activity."
    public var needsExport: Bool { if case .verified = self { return false }; return true }
    public var statusTitle: String { switch self { case .requiredBeforeDeposits: "Encrypted backup recommended"; case .verified(_, let p, _): "Backup verified (\(p)…)"; case .staleAfterActivity(let r): "Updated backup needed · \(r)" } }
}
public struct SealDepositBridgeIntent: Equatable, Sendable {
    public static let sepoliaChainId: UInt64 = 11_155_111
    public let chainId: UInt64; public let poolAddress, fundingAddress, positionSpec, symbol, amountAtomic: String; public let requiresErc20Approve: Bool; public let disclosures: [String]
    public static func build(position: SealPositionDTO, amountAtomic: String, fundingAddress: String, poolAddress: String = "0x0B81B27C1F6Be9e38e3c26a1704733a8605525d3") -> Self? {
        let amt = amountAtomic.trimmingCharacters(in: .whitespacesAndNewlines), addr = fundingAddress.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !amt.isEmpty, amt.allSatisfy(\.isNumber), amt.contains(where: { $0 != "0" }), addr.hasPrefix("0x"), addr.count == 42, addr.dropFirst(2).allSatisfy(\.isHexDigit) else { return nil }
        return Self(chainId: sepoliaChainId, poolAddress: poolAddress, fundingAddress: addr, positionSpec: position.cliSpec, symbol: position.symbol, amountAtomic: amt, requiresErc20Approve: !(position.symbol == "ETH" && position.mode == "idle"), disclosures: ["Sepolia testnet only — funded by Cloak's built-in wallet.", "Deposits are public on Sepolia (funding address, token, and amount).", SealBackupState.mandatoryWarning])
    }
}
public enum SealNetworkPosture: Equatable, Sendable {
    case ready(torProxy: String), blockedLocalOnly, blockedOffline, needsTor
    public var isAllowed: Bool { if case .ready = self { return true }; return false }
    public var label: String { switch self { case .ready: "Protected over Tor"; case .blockedLocalOnly: "Paused by Local Only mode"; case .blockedOffline: "Paused by Offline Session"; case .needsTor: "Turn on Tor to connect" } }
    public static func evaluate(isLocalOnly: Bool, offlineEnforced: Bool, torEnabled: Bool, torProxy: String?) -> Self {
        if offlineEnforced { return .blockedOffline }; if isLocalOnly { return .blockedLocalOnly }
        guard torEnabled, let p = torProxy?.trimmingCharacters(in: .whitespacesAndNewlines), !p.isEmpty else { return .needsTor }
        return .ready(torProxy: p)
    }
}
public struct SealPinnedBinary: Equatable, Sendable {
    public let executablePath, sha256Hex: String; public let sizeBytes: Int64
    public static func verify(at url: URL, expectedSha256Hex: String, requireSafeParent: Bool = true) throws(TacitBinaryError) -> Self {
        let exp = expectedSha256Hex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(); guard TacitBinaryVerifier.isValidSha256Hex(exp) else { throw .invalidExpectedPin }
        let (actual, size) = try TacitBinaryVerifier.streamSHA256(at: url, maxBytes: TacitBinaryPins.maxBinaryBytes, requireSafeParent: requireSafeParent)
        guard actual == exp else { throw .sha256Mismatch(expected: exp, actual: actual) }
        return Self(executablePath: url.path, sha256Hex: actual, sizeBytes: size)
    }
}
public enum SealAddressFormatter { public static func abbreviated(_ raw: String) -> String { let s = raw.trimmingCharacters(in: .whitespacesAndNewlines); return s.count > 28 ? "\(s.prefix(14))…\(s.suffix(10)) (\(s.count) chars)" : s } }
public enum SealSandboxedRunner {
    public static let maxOutputBytes = 1_048_576
    public enum RunnerError: LocalizedError, Equatable, Sendable {
        case outputExceededLimit, timedOut, launchFailed(String)
        public var errorDescription: String? { switch self { case .outputExceededLimit: "SEAL output exceeded 1 MiB safety limit."; case .timedOut: "SEAL worker timed out and was stopped."; case .launchFailed(let m): "Could not start confined SEAL worker: \(m)" } }
    }
    public static func run(binary: SealPinnedBinary, invocation: SealCliInvocationDTO, workDirectory: URL, timeoutSeconds: TimeInterval = 30) throws(RunnerError) -> (exitCode: Int32, stdout: Data) {
        do { try FileManager.default.createDirectory(at: workDirectory, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700]) } catch { throw .launchFailed(error.localizedDescription) }
        let proc = Process(), outPipe = Pipe(), errPipe = Pipe()
        proc.executableURL = URL(filePath: "/usr/bin/sandbox-exec"); proc.arguments = ["-p", invocation.seatbeltProfile, binary.executablePath] + invocation.argv
        proc.currentDirectoryURL = workDirectory; proc.standardInput = FileHandle.nullDevice; proc.standardOutput = outPipe; proc.standardError = errPipe
        proc.environment = ["PATH": "/usr/bin:/bin", "HOME": workDirectory.path, "TMPDIR": workDirectory.path, "HTTPS_PROXY": invocation.torProxyEnv, "ALL_PROXY": invocation.torProxyEnv, "NO_PROXY": ""]
        let state = OSAllocatedUnfairLock(initialState: (buf: Data(), overflow: false, pid: pid_t(0)))
        outPipe.fileHandleForReading.readabilityHandler = { h in let c = h.availableData; if c.isEmpty { h.readabilityHandler = nil; return }; let killPid = state.withLock { s -> pid_t in if s.buf.count + c.count > maxOutputBytes { s.overflow = true; return s.pid }; s.buf.append(c); return 0 }; if killPid > 0 { kill(killPid, SIGKILL) } }
        errPipe.fileHandleForReading.readabilityHandler = { h in if h.availableData.isEmpty { h.readabilityHandler = nil } }
        do { try proc.run() } catch { throw .launchFailed(error.localizedDescription) }
        let killEarly = state.withLock { s -> Bool in s.pid = proc.processIdentifier; return s.overflow }; if killEarly { kill(proc.processIdentifier, SIGKILL) }
        let deadline = Date.now.addingTimeInterval(max(1, timeoutSeconds)); while proc.isRunning && Date.now < deadline { Thread.sleep(forTimeInterval: 0.02) }
        let timedOut = proc.isRunning; if timedOut { proc.terminate(); Thread.sleep(forTimeInterval: 0.1); if proc.isRunning { kill(proc.processIdentifier, SIGKILL) } }
        proc.waitUntilExit(); outPipe.fileHandleForReading.readabilityHandler = nil; errPipe.fileHandleForReading.readabilityHandler = nil
        let final = state.withLock { $0 }; if final.overflow { throw .outputExceededLimit }; if timedOut { throw .timedOut }
        return (proc.terminationStatus, final.buf)
    }
}
#endif
