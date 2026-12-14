import CloakControl
import Foundation
import os
import Synchronization

/// Transport resolution for `EVMSignerXPCClient`.
/// Bundled macOS `.app` builds enforce XPC process isolation (fail-closed);
/// `swift test` and non-bundled CLI runs gracefully use the in-process fallback handler.
public enum EVMSignerExecutionMode: Equatable, Sendable {
    case xpcService(serviceName: String, expectedTeamID: String)
    case inProcessFallback
}

/// Async Swift client for Cloak's isolated EVM Signer XPC service (`CloakEVMSigner.xpc`).
public final class EVMSignerXPCClient: Sendable {
    public static let shared = EVMSignerXPCClient()

    private enum Transport: @unchecked Sendable {
        case xpcService(serviceName: String, expectedTeamID: String)
        case xpcEndpoint(NSXPCListenerEndpoint)
        case inProcess(EVMSignerServiceHandler)
    }

    private struct ConnectionBox: @unchecked Sendable {
        let connection: NSXPCConnection
    }

    private let transport: Transport
    private let connectionBox = Mutex<ConnectionBox?>(nil)
    private let logger = Logger(subsystem: "sh.regents.cloak.app", category: "evm-signer-client")

    public init(mode: EVMSignerExecutionMode = EVMSignerXPCClient.resolveExecutionMode()) {
        switch mode {
        case .xpcService(let serviceName, let expectedTeamID):
            self.transport = .xpcService(serviceName: serviceName, expectedTeamID: expectedTeamID)
        case .inProcessFallback:
            let bundleID = Bundle.main.bundleIdentifier ?? "sh.regents.cloak.test"
            self.transport = .inProcess(EVMSignerServiceHandler(
                serviceBundleID: bundleID + EVMSignerXPCConstants.serviceSuffix,
                isolatedProcess: false
            ))
        }
    }

    /// Connects directly to an anonymous or custom `NSXPCListenerEndpoint` (used for real XPC round-trip tests).
    public init(endpoint: NSXPCListenerEndpoint) {
        self.transport = .xpcEndpoint(endpoint)
    }

    /// Direct in-process initializer with an injectable Keychain backend (used for unit testing).
    public init(inProcessHandler: EVMSignerServiceHandler) {
        self.transport = .inProcess(inProcessHandler)
    }

    deinit {
        let existing = connectionBox.withLock { box -> ConnectionBox? in
            let current = box
            box = nil
            return current
        }
        existing?.connection.invalidate()
    }

    public var isUsingIsolatedXPC: Bool {
        switch transport {
        case .xpcService, .xpcEndpoint: true
        case .inProcess: false
        }
    }

    /// Resolves whether the current process must enforce XPC isolation or use the test fallback.
    public static func resolveExecutionMode(
        bundleURL: URL = Bundle.main.bundleURL,
        bundleIdentifier: String? = Bundle.main.bundleIdentifier,
        isRunningUnderUnitTests: Bool = OwnerAuth.isRunningUnderUnitTests,
        fileManager: FileManager = .default
    ) -> EVMSignerExecutionMode {
        guard !isRunningUnderUnitTests else { return .inProcessFallback }
        guard bundleURL.pathExtension == "app",
              let bundleIdentifier,
              let serviceName = EVMSignerXPCConstants.serviceName(forHostBundleID: bundleIdentifier)
        else {
            return .inProcessFallback
        }
        let xpcBundlePath = bundleURL
            .appending(path: "Contents/XPCServices/\(EVMSignerXPCConstants.xpcBundleName)")
            .path
        guard fileManager.fileExists(atPath: xpcBundlePath) else {
            return .inProcessFallback
        }
        return .xpcService(serviceName: serviceName, expectedTeamID: EVMSignerXPCConstants.teamIdentifier)
    }

    public func invalidate() {
        let existing = connectionBox.withLock { box -> ConnectionBox? in
            let current = box
            box = nil
            return current
        }
        existing?.connection.invalidate()
    }

    // MARK: - Public Async API

    public func ping(requestId: String = UUID().uuidString) async throws(EVMSignerError) -> EVMSignerPingResponse {
        let req = EVMSignerPingRequest(requestId: requestId)
        switch transport {
        case .inProcess(let handler):
            return try handler.handlePing(req)
        case .xpcService, .xpcEndpoint:
            return try await invokeXPC(request: req, responseType: EVMSignerPingResponse.self) { proxy, data, reply in
                proxy.ping(data, withReply: reply)
            }
        }
    }

    public func walletAddress(
        slot: EVMSignerSlot,
        requestId: String = UUID().uuidString
    ) async throws(EVMSignerError) -> String? {
        let req = EVMSignerAddressRequest(slot: slot, requestId: requestId)
        let res: EVMSignerAddressResponse
        switch transport {
        case .inProcess(let handler):
            res = try handler.handleWalletAddress(req)
        case .xpcService, .xpcEndpoint:
            res = try await invokeXPC(request: req, responseType: EVMSignerAddressResponse.self) { proxy, data, reply in
                proxy.walletAddress(data, withReply: reply)
            }
        }
        return res.address
    }

    public func createWallet(
        slot: EVMSignerSlot,
        requestId: String = UUID().uuidString
    ) async throws(EVMSignerError) -> String {
        let req = EVMSignerCreateWalletRequest(slot: slot, requestId: requestId)
        let res: EVMSignerProvisionResponse
        switch transport {
        case .inProcess(let handler):
            res = try handler.handleCreateWallet(req)
        case .xpcService, .xpcEndpoint:
            res = try await invokeXPC(request: req, responseType: EVMSignerProvisionResponse.self) { proxy, data, reply in
                proxy.createWallet(data, withReply: reply)
            }
        }
        return res.address
    }

    public func importWallet(
        slot: EVMSignerSlot,
        privateKeyHex: String,
        expectedAddress: String? = nil,
        requestId: String = UUID().uuidString
    ) async throws(EVMSignerError) -> String {
        let req = EVMSignerImportWalletRequest(
            slot: slot,
            privateKeyHex: privateKeyHex,
            expectedAddress: expectedAddress,
            requestId: requestId
        )
        let res: EVMSignerProvisionResponse
        switch transport {
        case .inProcess(let handler):
            res = try handler.handleImportWallet(req)
        case .xpcService, .xpcEndpoint:
            res = try await invokeXPC(request: req, responseType: EVMSignerProvisionResponse.self) { proxy, data, reply in
                proxy.importWallet(data, withReply: reply)
            }
        }
        return res.address
    }

    public func signDigest(
        slot: EVMSignerSlot,
        digestHex: String,
        purpose: String,
        expectedAddress: String? = nil,
        requestId: String = UUID().uuidString
    ) async throws(EVMSignerError) -> EVMSignerSignatureResponse {
        let req = EVMSignerSignDigestRequest(
            slot: slot,
            digestHex: digestHex,
            purpose: purpose,
            expectedAddress: expectedAddress,
            requestId: requestId
        )
        switch transport {
        case .inProcess(let handler):
            return try handler.handleSignDigest(req)
        case .xpcService, .xpcEndpoint:
            return try await invokeXPC(request: req, responseType: EVMSignerSignatureResponse.self) { proxy, data, reply in
                proxy.signDigest(data, withReply: reply)
            }
        }
    }

    public func signPersonalMessage(
        slot: EVMSignerSlot,
        message: String,
        policy: EVMSignerPersonalSignPolicy = .general,
        expectedAddress: String? = nil,
        requestId: String = UUID().uuidString
    ) async throws(EVMSignerError) -> EVMSignerSignatureResponse {
        let req = EVMSignerSignPersonalMessageRequest(
            slot: slot,
            message: message,
            policy: policy,
            expectedAddress: expectedAddress,
            requestId: requestId
        )
        switch transport {
        case .inProcess(let handler):
            return try handler.handleSignPersonalMessage(req)
        case .xpcService, .xpcEndpoint:
            return try await invokeXPC(request: req, responseType: EVMSignerSignatureResponse.self) { proxy, data, reply in
                proxy.signPersonalMessage(data, withReply: reply)
            }
        }
    }

    public func signTypedData(
        slot: EVMSignerSlot,
        typedDataJSON: String,
        policy: EVMSignerTypedDataPolicy,
        expectedAddress: String? = nil,
        requestId: String = UUID().uuidString
    ) async throws(EVMSignerError) -> EVMSignerSignatureResponse {
        let req = EVMSignerSignTypedDataRequest(
            slot: slot,
            typedDataJSON: typedDataJSON,
            policy: policy,
            expectedAddress: expectedAddress,
            requestId: requestId
        )
        switch transport {
        case .inProcess(let handler):
            return try handler.handleSignTypedData(req)
        case .xpcService, .xpcEndpoint:
            return try await invokeXPC(request: req, responseType: EVMSignerSignatureResponse.self) { proxy, data, reply in
                proxy.signTypedData(data, withReply: reply)
            }
        }
    }

    public func sealRecoveryVault(
        slots: [EVMSignerSlot],
        passphrase: String,
        rounds: UInt32 = 600_000,
        requestId: String = UUID().uuidString
    ) async throws(EVMSignerError) -> EVMSignerSealRecoveryVaultResponse {
        let req = EVMSignerSealRecoveryVaultRequest(
            slots: slots,
            passphrase: passphrase,
            rounds: rounds,
            requestId: requestId
        )
        switch transport {
        case .inProcess(let handler):
            return try handler.handleSealRecoveryVault(req)
        case .xpcService, .xpcEndpoint:
            return try await invokeXPC(request: req, responseType: EVMSignerSealRecoveryVaultResponse.self) { proxy, data, reply in
                proxy.sealRecoveryVault(data, withReply: reply)
            }
        }
    }

    // MARK: - XPC Connection Management

    private func activeConnection() throws(EVMSignerError) -> ConnectionBox {
        if let existing = connectionBox.withLock({ $0 }) {
            return existing
        }
        let connection: NSXPCConnection
        switch transport {
        case .xpcService(let serviceName, let expectedTeamID):
            connection = NSXPCConnection(serviceName: serviceName)
            let req = EVMSignerXPCConstants.codeSigningRequirement(forBundleID: serviceName, teamID: expectedTeamID)
            connection.setCodeSigningRequirement(req)
        case .xpcEndpoint(let endpoint):
            connection = NSXPCConnection(listenerEndpoint: endpoint)
        case .inProcess:
            throw .serviceUnavailable("In-process client does not open an XPC connection.")
        }

        let box = ConnectionBox(connection: connection)
        connection.remoteObjectInterface = EVMSignerXPCInterface.makeInterface()
        connection.invalidationHandler = { [weak self, box] in
            self?.connectionBox.withLock { current in
                if current?.connection === box.connection { current = nil }
            }
            self?.logger.notice("EVM Signer XPC connection invalidated; will reconnect on next request")
        }
        connection.interruptionHandler = { [weak self] in
            self?.logger.warning("EVM Signer XPC connection interrupted")
        }
        connection.resume()
        connectionBox.withLock { $0 = box }
        return box
    }

    private func invokeXPC<Req: Encodable, Res: Decodable & Sendable>(
        request: Req,
        responseType: Res.Type,
        call: @escaping @Sendable (EVMSignerXPCProtocol, Data, @escaping @Sendable (Data?, NSError?) -> Void) -> Void
    ) async throws(EVMSignerError) -> Res {
        let payload: Data
        do {
            payload = try JSONEncoder().encode(request)
        } catch {
            throw .invalidRequest("Failed to encode XPC request.")
        }
        let box = try activeConnection()
        let result: Result<Data, EVMSignerError> = await withCheckedContinuation { continuation in
            let resumed = Mutex(false)
            @Sendable func finish(_ outcome: Result<Data, EVMSignerError>) {
                let shouldResume = resumed.withLock { done -> Bool in
                    if done { return false }
                    done = true
                    return true
                }
                guard shouldResume else { return }
                continuation.resume(returning: outcome)
            }
            let proxy = box.connection.remoteObjectProxyWithErrorHandler { error in
                let nsErr = error as NSError
                finish(.failure(.serviceUnavailable("EVM Signer XPC transport error: \(nsErr.localizedDescription)")))
            } as? EVMSignerXPCProtocol
            guard let proxy else {
                finish(.failure(.serviceUnavailable("EVM Signer XPC proxy did not conform to protocol.")))
                return
            }
            call(proxy, payload) { data, error in
                if let error {
                    finish(.failure(EVMSignerError.from(error)))
                } else if let data {
                    finish(.success(data))
                } else {
                    finish(.failure(.serviceUnavailable("EVM Signer XPC service returned an empty reply.")))
                }
            }
        }
        let responseData = try result.get()
        do {
            return try JSONDecoder().decode(Res.self, from: responseData)
        } catch {
            throw .serviceUnavailable("Failed to decode EVM Signer XPC response.")
        }
    }
}
