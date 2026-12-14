import CloakControl
import Foundation
import os
import Synchronization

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

    private struct ConnectionBox: @unchecked Sendable { let connection: NSXPCConnection }

    private let transport: Transport
    private let connectionBox = Mutex<ConnectionBox?>(nil)
    private let logger = Logger(subsystem: "sh.regents.cloak.app", category: "evm-signer-client")

    public init(mode: EVMSignerExecutionMode = EVMSignerXPCClient.resolveExecutionMode()) {
        switch mode {
        case .xpcService(let name, let team): self.transport = .xpcService(serviceName: name, expectedTeamID: team)
        case .inProcessFallback:
            let bundleID = Bundle.main.bundleIdentifier ?? "sh.regents.cloak.test"
            self.transport = .inProcess(EVMSignerServiceHandler(serviceBundleID: bundleID + EVMSignerXPCConstants.serviceSuffix, isolatedProcess: false))
        }
    }
    public init(endpoint: NSXPCListenerEndpoint) { self.transport = .xpcEndpoint(endpoint) }
    public init(inProcessHandler: EVMSignerServiceHandler) { self.transport = .inProcess(inProcessHandler) }
    deinit { invalidate() }

    public var isUsingIsolatedXPC: Bool { if case .inProcess = transport { false } else { true } }

    public static func resolveExecutionMode(
        bundleURL: URL = Bundle.main.bundleURL, bundleIdentifier: String? = Bundle.main.bundleIdentifier,
        isRunningUnderUnitTests: Bool = OwnerAuth.isRunningUnderUnitTests, fileManager: FileManager = .default
    ) -> EVMSignerExecutionMode {
        guard !isRunningUnderUnitTests, bundleURL.pathExtension == "app", let bundleIdentifier,
              let serviceName = EVMSignerXPCConstants.serviceName(forHostBundleID: bundleIdentifier) else { return .inProcessFallback }
        let xpcPath = bundleURL.appending(path: "Contents/XPCServices/\(EVMSignerXPCConstants.xpcBundleName)").path
        guard fileManager.fileExists(atPath: xpcPath) else { return .inProcessFallback }
        return .xpcService(serviceName: serviceName, expectedTeamID: EVMSignerXPCConstants.teamIdentifier)
    }

    public func invalidate() {
        connectionBox.withLock { box -> ConnectionBox? in let cur = box; box = nil; return cur }?.connection.invalidate()
    }

    // MARK: - Public Async API

    public func ping(requestId: String = UUID().uuidString) async throws(EVMSignerError) -> EVMSignerPingResponse {
        try await call(EVMSignerPingRequest(requestId: requestId), local: { $0.handlePing }) { $0.ping($1, withReply: $2) }
    }
    public func walletAddress(slot: EVMSignerSlot, requestId: String = UUID().uuidString) async throws(EVMSignerError) -> String? {
        try await call(EVMSignerAddressRequest(slot: slot, requestId: requestId), local: { $0.handleWalletAddress }) { $0.walletAddress($1, withReply: $2) }.address
    }
    public func createWallet(slot: EVMSignerSlot, requestId: String = UUID().uuidString) async throws(EVMSignerError) -> String {
        try await call(EVMSignerCreateWalletRequest(slot: slot, requestId: requestId), local: { $0.handleCreateWallet }) { $0.createWallet($1, withReply: $2) }.address
    }
    public func importWallet(slot: EVMSignerSlot, privateKeyHex: String, expectedAddress: String? = nil, requestId: String = UUID().uuidString) async throws(EVMSignerError) -> String {
        try await call(EVMSignerImportWalletRequest(slot: slot, privateKeyHex: privateKeyHex, expectedAddress: expectedAddress, requestId: requestId), local: { $0.handleImportWallet }) { $0.importWallet($1, withReply: $2) }.address
    }
    public func cloneWallet(sourceSlot: EVMSignerSlot, destinationSlot: EVMSignerSlot, requestId: String = UUID().uuidString) async throws(EVMSignerError) -> String {
        try await call(EVMSignerCloneWalletRequest(sourceSlot: sourceSlot, destinationSlot: destinationSlot, requestId: requestId), local: { $0.handleCloneWallet }) { $0.cloneWallet($1, withReply: $2) }.address
    }
    public func signDigest(slot: EVMSignerSlot, digestHex: String, purpose: String, expectedAddress: String? = nil, requestId: String = UUID().uuidString) async throws(EVMSignerError) -> EVMSignerSignatureResponse {
        try await call(EVMSignerSignDigestRequest(slot: slot, digestHex: digestHex, purpose: purpose, expectedAddress: expectedAddress, requestId: requestId), local: { $0.handleSignDigest }) { $0.signDigest($1, withReply: $2) }
    }
    public func signPersonalMessage(slot: EVMSignerSlot, message: String, policy: EVMSignerPersonalSignPolicy = .general, expectedAddress: String? = nil, requestId: String = UUID().uuidString) async throws(EVMSignerError) -> EVMSignerSignatureResponse {
        try await call(EVMSignerSignPersonalMessageRequest(slot: slot, message: message, policy: policy, expectedAddress: expectedAddress, requestId: requestId), local: { $0.handleSignPersonalMessage }) { $0.signPersonalMessage($1, withReply: $2) }
    }
    public func signTypedData(slot: EVMSignerSlot, typedDataJSON: String, policy: EVMSignerTypedDataPolicy, expectedAddress: String? = nil, requestId: String = UUID().uuidString) async throws(EVMSignerError) -> EVMSignerSignatureResponse {
        try await call(EVMSignerSignTypedDataRequest(slot: slot, typedDataJSON: typedDataJSON, policy: policy, expectedAddress: expectedAddress, requestId: requestId), local: { $0.handleSignTypedData }) { $0.signTypedData($1, withReply: $2) }
    }
    public func signTransaction(_ req: EVMSignerSignTransactionRequest) async throws(EVMSignerError) -> EVMSignerSignedTransactionResponse {
        try await call(req, local: { $0.handleSignTransaction }) { $0.signTransaction($1, withReply: $2) }
    }
    public func sealRecoveryVault(slots: [EVMSignerSlot], passphrase: String, rounds: UInt32 = 600_000, requestId: String = UUID().uuidString) async throws(EVMSignerError) -> EVMSignerSealRecoveryVaultResponse {
        try await call(EVMSignerSealRecoveryVaultRequest(slots: slots, passphrase: passphrase, rounds: rounds, requestId: requestId), local: { $0.handleSealRecoveryVault }) { $0.sealRecoveryVault($1, withReply: $2) }
    }

    // MARK: - Transport Dispatch

    private func call<Req: Encodable, Res: Decodable & Sendable>(
        _ request: Req,
        local: (EVMSignerServiceHandler) -> (Req) throws(EVMSignerError) -> Res,
        remote: @escaping @Sendable (EVMSignerXPCProtocol, Data, @escaping @Sendable (Data?, NSError?) -> Void) -> Void
    ) async throws(EVMSignerError) -> Res {
        if case .inProcess(let handler) = transport { return try local(handler)(request) }
        let payload: Data
        do { payload = try JSONEncoder().encode(request) } catch { throw .invalidRequest("Failed to encode XPC request.") }
        let box = try activeConnection()
        let result: Result<Data, EVMSignerError> = await withCheckedContinuation { continuation in
            let resumed = Mutex(false)
            @Sendable func finish(_ outcome: Result<Data, EVMSignerError>) {
                guard resumed.withLock({ done -> Bool in if done { return false }; done = true; return true }) else { return }
                continuation.resume(returning: outcome)
            }
            guard let proxy = box.connection.remoteObjectProxyWithErrorHandler({ err in
                finish(.failure(.serviceUnavailable("EVM Signer XPC transport error: \((err as NSError).localizedDescription)")))
            }) as? EVMSignerXPCProtocol else {
                finish(.failure(.serviceUnavailable("EVM Signer XPC proxy did not conform to protocol."))); return
            }
            remote(proxy, payload) { data, error in
                if let error { finish(.failure(EVMSignerError.from(error))) }
                else if let data { finish(.success(data)) }
                else { finish(.failure(.serviceUnavailable("EVM Signer XPC service returned an empty reply."))) }
            }
        }
        let responseData = try result.get()
        do { return try JSONDecoder().decode(Res.self, from: responseData) }
        catch { throw .serviceUnavailable("Failed to decode EVM Signer XPC response.") }
    }

    private func activeConnection() throws(EVMSignerError) -> ConnectionBox {
        if let existing = connectionBox.withLock({ $0 }) { return existing }
        let connection: NSXPCConnection
        switch transport {
        case .xpcService(let serviceName, let expectedTeamID):
            connection = NSXPCConnection(serviceName: serviceName)
            connection.setCodeSigningRequirement(EVMSignerXPCConstants.codeSigningRequirement(forBundleID: serviceName, teamID: expectedTeamID))
        case .xpcEndpoint(let endpoint): connection = NSXPCConnection(listenerEndpoint: endpoint)
        case .inProcess: throw .serviceUnavailable("In-process client does not open an XPC connection.")
        }
        let box = ConnectionBox(connection: connection)
        connection.remoteObjectInterface = EVMSignerXPCInterface.makeInterface()
        connection.invalidationHandler = { [weak self, box] in
            self?.connectionBox.withLock { if $0?.connection === box.connection { $0 = nil } }
            self?.logger.notice("EVM Signer XPC connection invalidated; will reconnect on next request")
        }
        connection.interruptionHandler = { [weak self] in self?.logger.warning("EVM Signer XPC connection interrupted") }
        connection.resume()
        connectionBox.withLock { $0 = box }
        return box
    }
}
