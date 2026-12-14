import Darwin.Mach
import Foundation
import os
import Security

public struct EVMSignerPeerIdentity: Equatable, Sendable {
    public let effectiveUID: uid_t; public let pid: pid_t
    public let bundleIdentifier: String?; public let teamIdentifier: String?
    public let hasHardenedRuntime: Bool; public let passesDesignatedRequirement: Bool

    public init(effectiveUID: uid_t, pid: pid_t, bundleIdentifier: String?, teamIdentifier: String?, hasHardenedRuntime: Bool, passesDesignatedRequirement: Bool) {
        self.effectiveUID = effectiveUID; self.pid = pid; self.bundleIdentifier = bundleIdentifier
        self.teamIdentifier = teamIdentifier; self.hasHardenedRuntime = hasHardenedRuntime; self.passesDesignatedRequirement = passesDesignatedRequirement
    }
}

public enum EVMSignerAuthDecision: Equatable, Sendable {
    case accepted(EVMSignerPeerIdentity)
    case rejected(reason: String)
    public var isAccepted: Bool { if case .accepted = self { true } else { false } }
}

/// Hardened peer-identity verifier using kernel `audit_token_t` (`SecCodeCopyGuestWithAttributes`) + `setCodeSigningRequirement`.
public struct EVMSignerClientAuthenticator: Sendable {
    public typealias PeerInspector = @Sendable (_ auditTokenData: Data, _ requirement: String) -> EVMSignerPeerIdentity?

    public let expectedHostBundleID: String
    public let expectedTeamID: String
    public let expectedEUID: uid_t
    public let requireHardenedRuntime: Bool
    private let inspector: PeerInspector
    private static let logger = Logger(subsystem: "sh.regents.cloak.evm-signer", category: "auth")

    public init(
        expectedHostBundleID: String,
        expectedTeamID: String = EVMSignerXPCConstants.teamIdentifier,
        expectedEUID: uid_t = geteuid(),
        requireHardenedRuntime: Bool = true,
        inspector: @escaping PeerInspector = EVMSignerClientAuthenticator.liveInspectPeer
    ) {
        self.expectedHostBundleID = expectedHostBundleID; self.expectedTeamID = expectedTeamID
        self.expectedEUID = expectedEUID; self.requireHardenedRuntime = requireHardenedRuntime; self.inspector = inspector
    }

    public var codeSigningRequirement: String {
        EVMSignerXPCConstants.codeSigningRequirement(forBundleID: expectedHostBundleID, teamID: expectedTeamID)
    }

    public func authorize(connection: NSXPCConnection) -> EVMSignerAuthDecision {
        guard let tokenData = Self.extractAuditTokenData(from: connection) else {
            Self.logger.error("Rejected XPC peer: missing kernel audit token")
            return .rejected(reason: "Missing kernel audit token on XPC connection.")
        }
        let decision = evaluate(auditTokenData: tokenData)
        if case .accepted = decision { connection.setCodeSigningRequirement(codeSigningRequirement) }
        return decision
    }

    public func evaluate(auditTokenData: Data) -> EVMSignerAuthDecision {
        guard EVMSignerXPCConstants.isAllowedHostBundleIdentifier(expectedHostBundleID) else {
            return .rejected(reason: "Service configured with disallowed host bundle identifier.")
        }
        guard auditTokenData.count == MemoryLayout<audit_token_t>.size else {
            return .rejected(reason: "Malformed kernel audit token.")
        }
        guard let identity = inspector(auditTokenData, codeSigningRequirement) else {
            Self.logger.error("Rejected XPC peer: code signature inspection failed")
            return .rejected(reason: "Connecting process code signature could not be verified.")
        }
        return evaluate(identity: identity)
    }

    public func evaluate(identity: EVMSignerPeerIdentity) -> EVMSignerAuthDecision {
        guard EVMSignerXPCConstants.isAllowedHostBundleIdentifier(expectedHostBundleID) else { return .rejected(reason: "Disallowed host bundle identifier.") }
        guard identity.effectiveUID == expectedEUID else { return .rejected(reason: "Connecting process effective UID does not match service owner.") }
        guard identity.passesDesignatedRequirement else { return .rejected(reason: "Connecting process failed macOS code signing requirement.") }
        guard identity.teamIdentifier == expectedTeamID else { return .rejected(reason: "Connecting process team identifier does not match Regents Cloak.") }
        guard identity.bundleIdentifier == expectedHostBundleID else { return .rejected(reason: "Connecting process bundle identifier does not match host Cloak app.") }
        if requireHardenedRuntime && !identity.hasHardenedRuntime { return .rejected(reason: "Connecting process is not signed with the macOS hardened runtime.") }
        return .accepted(identity)
    }

    public static func extractAuditTokenData(from connection: NSXPCConnection) -> Data? {
        guard connection.responds(to: NSSelectorFromString("auditToken")),
              let value = connection.value(forKey: "auditToken") as? NSValue else { return nil }
        var token = audit_token_t()
        value.getValue(&token, size: MemoryLayout<audit_token_t>.size)
        return withUnsafeBytes(of: &token) { Data($0) }
    }

    public static func decodeAuditToken(_ data: Data) -> (euid: uid_t, pid: pid_t)? {
        guard data.count == MemoryLayout<audit_token_t>.size else { return nil }
        let token = data.withUnsafeBytes { $0.load(as: audit_token_t.self) }
        return (euid: uid_t(token.val.1), pid: pid_t(bitPattern: token.val.5))
    }

    public static func liveInspectPeer(auditTokenData: Data, requirement requirementString: String) -> EVMSignerPeerIdentity? {
        guard let decoded = decodeAuditToken(auditTokenData) else { return nil }
        var guestCode: SecCode?
        guard SecCodeCopyGuestWithAttributes(nil, [kSecGuestAttributeAudit: auditTokenData as CFData] as CFDictionary, [], &guestCode) == errSecSuccess, let guestCode else { return nil }
        var secReq: SecRequirement?
        guard SecRequirementCreateWithString(requirementString as CFString, [], &secReq) == errSecSuccess, let secReq else { return nil }
        let valid = SecCodeCheckValidity(guestCode, SecCSFlags(rawValue: kSecCSCheckAllArchitectures), secReq) == errSecSuccess
        var staticCode: SecStaticCode?
        guard SecCodeCopyStaticCode(guestCode, [], &staticCode) == errSecSuccess, let staticCode else { return nil }
        var infoCF: CFDictionary?
        guard SecCodeCopySigningInformation(staticCode, SecCSFlags(rawValue: kSecCSSigningInformation), &infoCF) == errSecSuccess,
              let info = infoCF as? [String: Any] else { return nil }
        let flags = (info[kSecCodeInfoFlags as String] as? NSNumber)?.uint32Value ?? 0
        return EVMSignerPeerIdentity(
            effectiveUID: decoded.euid, pid: decoded.pid,
            bundleIdentifier: info[kSecCodeInfoIdentifier as String] as? String,
            teamIdentifier: info[kSecCodeInfoTeamIdentifier as String] as? String,
            hasHardenedRuntime: (flags & SecCodeSignatureFlags.runtime.rawValue) != 0,
            passesDesignatedRequirement: valid
        )
    }
}
