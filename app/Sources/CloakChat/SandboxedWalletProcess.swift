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

    public static func reserveLoopbackPort() -> UInt16? {
        let fd = socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else { return nil }
        defer { Darwin.close(fd) }
        var reuse: Int32 = 1
        _ = setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &reuse, socklen_t(MemoryLayout<Int32>.size))
        var addr = sockaddr_in()
        addr.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        addr.sin_family = sa_family_t(AF_INET)
        addr.sin_addr = in_addr(s_addr: inet_addr("127.0.0.1"))
        let ok = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.bind(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) == 0
            }
        }
        guard ok else { return nil }
        var bound = sockaddr_in()
        var len = socklen_t(MemoryLayout<sockaddr_in>.size)
        let named = withUnsafeMutablePointer(to: &bound) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.getsockname(fd, $0, &len) == 0
            }
        }
        return named ? UInt16(bigEndian: bound.sin_port) : nil
    }
}
