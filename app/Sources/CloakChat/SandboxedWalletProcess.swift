import CloakControl
import Darwin
import Foundation

/// Shared macOS `sandbox-exec` launcher for network-denied private wallet helpers
/// (`cloak-wallet` EVM engine, `cloak-zcash-wallet`, and future sandboxed workers).
public enum SandboxedWalletProcess {
    public struct Spawned {
        public let process: Process
        public let stdin: FileHandle
        public let stdout: FileHandle
    }

    public static func sandboxPolicy(
        tunnelPort: UInt16?,
        loopbackPorts: [UInt16] = [],
        bindLoopbackPort: UInt16? = nil
    ) -> String {
        var policy = "(version 1)(allow default)(deny network*)(allow network-bind (local unix-socket))(allow network-inbound (local unix-socket))"
        if let tunnelPort { policy += "(allow network-outbound (remote tcp \"localhost:\(tunnelPort)\"))" }
        for port in loopbackPorts { policy += "(allow network-outbound (remote tcp \"localhost:\(port)\"))" }
        if let port = bindLoopbackPort {
            policy += "(allow network-bind (local tcp \"localhost:\(port)\"))(allow network-inbound (local tcp \"localhost:\(port)\"))(allow network-outbound (remote tcp \"localhost:\(port)\"))"
        }
        return policy
    }

    public static func spawn(binaryPath: String, policy: String, env: [String: String]) throws -> Spawned {
        let requests = Pipe(), answers = Pipe()
        guard fcntl(requests.fileHandleForWriting.fileDescriptor, F_SETNOSIGPIPE, 1) == 0 else {
            throw ShieldedWalletProblem.cannotStart
        }
        let process = Process()
        process.executableURL = URL(filePath: "/usr/bin/sandbox-exec")
        process.arguments = ["-p", policy, binaryPath]
        process.environment = env
        process.standardInput = requests.fileHandleForReading
        process.standardOutput = answers.fileHandleForWriting
        process.standardError = FileHandle.nullDevice
        do {
            try process.run()
            try requests.fileHandleForReading.close()
            try answers.fileHandleForWriting.close()
        } catch {
            if process.isRunning { process.terminate() }
            throw ShieldedWalletProblem.cannotStart
        }
        return Spawned(process: process, stdin: requests.fileHandleForWriting, stdout: answers.fileHandleForReading)
    }

    public static func reserveLoopbackPort() -> UInt16? { VerifiedScriptEnvelope.reserveLoopbackPort() }
}
