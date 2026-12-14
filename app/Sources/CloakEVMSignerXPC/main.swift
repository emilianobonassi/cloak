import CloakEVMSignerCore
import Foundation
import os

let logger = Logger(subsystem: "sh.regents.cloak.evm-signer", category: "main")

guard let serviceBundleID = Bundle.main.bundleIdentifier,
      let expectedHostBundleID = EVMSignerXPCConstants.hostBundleIdentifier(fromServiceBundleID: serviceBundleID)
else {
    logger.fault("CloakEVMSignerXPC refused startup: invalid or missing service bundle identifier")
    exit(EX_CONFIG)
}

let service = EVMSignerServiceHandler(
    serviceBundleID: serviceBundleID,
    isolatedProcess: true,
    backend: MacOSKeychainEVMSignerBackend()
)
let authenticator = EVMSignerClientAuthenticator(
    expectedHostBundleID: expectedHostBundleID,
    expectedTeamID: EVMSignerXPCConstants.teamIdentifier,
    expectedEUID: geteuid(),
    requireHardenedRuntime: true
)
let delegate = EVMSignerXPCListenerDelegate(service: service, authenticator: authenticator)

let listener = NSXPCListener.service()
listener.delegate = delegate
logger.notice("CloakEVMSignerXPC listening for host=\(expectedHostBundleID, privacy: .public) service=\(serviceBundleID, privacy: .public)")
listener.resume()
