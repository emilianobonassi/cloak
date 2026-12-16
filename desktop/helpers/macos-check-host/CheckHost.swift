import Darwin
import Foundation
import Virtualization

/// A single guest and a single outbound virtual socket. No host-side command
/// execution, storage attachment, host directory, networking or device relay.
@main
struct CheckHost {
    enum Failure: Error {
        case unsupported
        case boot
        case disconnected
        case frame
    }

    @MainActor
    static func main() async {
        alarm(55)
        do {
            let args = CommandLine.arguments
            guard args.count == 3, VZVirtualMachine.isSupported else { throw Failure.unsupported }
            let loader = VZLinuxBootLoader(kernelURL: URL(filePath: args[1]))
            loader.initialRamdiskURL = URL(filePath: args[2])
            loader.commandLine = "console=hvc0 rdinit=/init quiet panic=1"
            let config = VZVirtualMachineConfiguration()
            let console = VZVirtioConsoleDeviceSerialPortConfiguration()
            console.attachment = VZFileHandleSerialPortAttachment(
                fileHandleForReading: nil,
                fileHandleForWriting: .standardError
            )
            config.cpuCount = 2
            config.memorySize = 768 * 1024 * 1024
            config.bootLoader = loader
            config.serialPorts = [console]
            config.entropyDevices = [VZVirtioEntropyDeviceConfiguration()]
            config.socketDevices = [VZVirtioSocketDeviceConfiguration()]
            try config.validate()

            let vm = VZVirtualMachine(configuration: config)
            try await vm.start()
            do {
                let channel = try await openSocket(vm)
                try await exchange(channel)
            } catch {
                if vm.canStop { try? await vm.stop() }
                throw error
            }
            if vm.canStop { try await vm.stop() }
        } catch {
            FileHandle.standardError.write(Data("Cloak Linux helper: \(error)\n".utf8))
            exit(1)
        }
    }

    @MainActor
    static func openSocket(_ vm: VZVirtualMachine) async throws -> FileHandle {
        guard let device = vm.socketDevices.first as? VZVirtioSocketDevice else {
            throw Failure.boot
        }
        let deadline = ContinuousClock.now + .seconds(12)
        while vm.state == .running, ContinuousClock.now < deadline {
            let descriptor: Int32 = await withCheckedContinuation { continuation in
                device.connect(toPort: 41370) { result in
                    switch result {
                    case let .success(connection):
                        let copy = dup(connection.fileDescriptor)
                        connection.close()
                        continuation.resume(returning: copy)
                    case .failure:
                        continuation.resume(returning: -1)
                    }
                }
            }
            if descriptor >= 0 {
                _ = fcntl(descriptor, F_SETFL, fcntl(descriptor, F_GETFL) & ~O_NONBLOCK)
                return FileHandle(fileDescriptor: descriptor, closeOnDealloc: true)
            }
            try await Task.sleep(for: .milliseconds(65))
        }
        throw Failure.boot
    }

    @concurrent
    static func exchange(_ channel: FileHandle) async throws {
        defer { try? channel.close() }
        let output = FileHandle.standardOutput
        try forward(channel, to: output) // guest ready
        try forward(.standardInput, to: channel, maximum: 16 << 20)
        try forward(channel, to: output) // snapshot loaded, command running
        try forward(channel, to: output) // final exit and excerpt
    }

    static func forward(_ input: FileHandle, to output: FileHandle, maximum: Int = 256 << 10) throws {
        func exact(_ count: Int) throws -> Data {
            var result = Data()
            while result.count < count {
                guard let next = try input.read(upToCount: count - result.count), !next.isEmpty else {
                    throw Failure.disconnected
                }
                result.append(next)
            }
            return result
        }
        let header = try exact(4)
        let size = header.reduce(0) { ($0 << 8) | Int($1) }
        guard (1...maximum).contains(size) else { throw Failure.frame }
        try output.write(contentsOf: header)
        try output.write(contentsOf: exact(size))
    }
}
