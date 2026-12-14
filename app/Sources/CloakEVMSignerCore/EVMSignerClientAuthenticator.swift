import Darwin.Mach
import Foundation
import os
import Security

/// Snapshot of a connecting XPC peer's kernel audit token & code-signing attributes.
public struct EVMSignerPeerIdentity: Equatable, Sendable {
    public let effectiveUID: uid_t
    public let pid: pid_t
    public let bundleIdentifier: String?
    public let teamIdentifier: String?
    public let hasHardenedRuntime: Bool
    public let passesDesignatedRequirement: Bool

    public init(
        effectiveUID: uid_t,
        pid: pid_t,
        bundleIdentifier: String?,
        teamIdentifier: String?,
        hasHardenedRuntime: Bool,
        passesDesignatedRequirement: Bool
    ) {
        self.effectiveUID = effectiveUID
        self.pid = pid
        self.bundleIdentifier = bundleIdentifier
        self.teamIdentifier = teamIdentifier
        self.hasHardenedRuntime = hasHardenedRuntime
        self.passesDesignatedRequirement = passesDesignatedRequirement
    }
}

public enum EVMSignerAuthDecision: Equatable, Sendable {
    case accepted(EVMSignerPeerIdentity)
    case rejected(reason: String)

    public var isAccepted: Bool {
        if case .accepted = self { true } else { false }
    }
}

/// Hardened peer-identity verifier for `NSXPCListenerDelegate.listener(_:shouldAcceptNewConnection:)`.
/// Uses the kernel `audit_token_t` (never a racy PID lookup) with `SecCodeCopyGuestWithAttributes`
/// plus kernel-enforced `NSXPCConnection.setCodeSigningRequirement(_:)`.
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
        self.expectedHostBundleID = expectedHostBundleID
        self.expectedTeamID = expectedTeamID
        self.expectedEUID = expectedEUID
        self.requireHardenedRuntime = requireHardenedRuntime
        self.inspector = inspector
    }

    public var codeSigningRequirement: String {
        EVMSignerXPCConstants.codeSigningRequirement(
            forBundleID: expectedHostBundleID,
            teamID: expectedTeamID
        )
    }

    /// Evaluates a connecting `NSXPCConnection` and, if accepted, pins the connection's
    /// kernel code-signing requirement as defense-in-depth.
    public func authorize(connection: NSXPCConnection) -> EVMSignerAuthDecision {
        guard let tokenData = Self.extractAuditTokenData(from: connection) else {
            Self.logger.error("Rejected XPC peer: missing kernel audit token")
            return .rejected(reason: "Missing kernel audit token on XPC connection.")
        }
        let decision = evaluate(auditTokenData: tokenData)
        if case .accepted = decision {
            connection.setCodeSigningRequirement(codeSigningRequirement)
        }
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
        guard EVMSignerXPCConstants.isAllowedHostBundleIdentifier(expectedHostBundleID) else {
            return .rejected(reason: "Disallowed host bundle identifier.")
        }
        guard identity.effectiveUID == expectedEUID else {
            Self.logger.error("Rejected XPC peer pid=\(identity.pid): euid \(identity.effectiveUID) != \(self.expectedEUID)")
            return .rejected(reason: "Connecting process effective UID does not match service owner.")
        }
        guard identity.passesDesignatedRequirement else {
            Self.logger.error("Rejected XPC peer pid=\(identity.pid): failed SecCodeCheckValidity")
            return .rejected(reason: "Connecting process failed macOS code signing requirement.")
        }
        guard identity.teamIdentifier == expectedTeamID else {
            Self.logger.error("Rejected XPC peer pid=\(identity.pid): unexpected team ID")
            return .rejected(reason: "Connecting process team identifier does not match Regents Cloak.")
        }
        guard identity.bundleIdentifier == expectedHostBundleID else {
            Self.logger.error("Rejected XPC peer pid=\(identity.pid): unexpected bundle ID")
            return .rejected(reason: "Connecting process bundle identifier does not match host Cloak app.")
        }
        if requireHardenedRuntime && !identity.hasHardenedRuntime {
            Self.logger.error("Rejected XPC peer pid=\(identity.pid): hardened runtime flag missing")
            return .rejected(reason: "Connecting process is not signed with the macOS hardened runtime.")
        }
        return .accepted(identity)
    }

    /// Extracts the kernel `audit_token_t` from `NSXPCConnection` via Foundation's `auditToken` property.
    public static func extractAuditTokenData(from connection: NSXPCConnection) -> Data? {
        guard connection.responds(to: NSSelectorFromString("auditToken")),
              let value = connection.value(forKey: "auditToken") as? NSValue
        else {
            return nil
        }
        var token = audit_token_t()
        let expectedSize = MemoryLayout<audit_token_t>.size
        value.getValue(&token, size: expectedSize)
        return withUnsafeBytes(of: &token) { Data($0) }
    }

    /// Reads `(euid, pid)` from a raw `audit_token_t` buffer (`val.1` = euid, `val.5` = pid on Darwin).
    public static func decodeAuditToken(_ data: Data) -> (euid: uid_t, pid: pid_t)? {
        guard data.count == MemoryLayout<audit_token_t>.size else { return nil }
        let token = data.withUnsafeBytes { $0.load(as: audit_token_t.self) }
        return (euid: uid_t(token.val.1), pid: pid_t(bitPattern: token.val.5))
    }

    /// Live macOS Security.framework inspection using `kSecGuestAttributeAudit` (TOCTOU-free).
    public static func liveInspectPeer(auditTokenData: Data, requirement requirementString: String) -> EVMSignerPeerIdentity? {
        guard let decoded = decodeAuditToken(auditTokenData) else { return nil }
        let attributes: [CFString: Any] = [kSecGuestAttributeAudit: auditTokenData as CFData]
        var guestCode: SecCode?
        guard SecCodeCopyGuestWithAttributes(nil, attributes as CFDictionary, [], &guestCode) == errSecSuccess,
              let guestCode
        else {
            return nil
        }

        var secRequirement: SecRequirement?
        guard SecRequirementCreateWithString(requirementString as CFString, [], &secRequirement) == errSecSuccess,
              let secRequirement
        else {
            return nil
        }

        let validityStatus = SecCodeCheckValidity(guestCode, SecCSFlags(rawValue: kSecCSCheckAllArchitectures), secRequirement)
        let passesRequirement = (validityStatus == errSecSuccess)

        var staticCode: SecStaticCode?
        guard SecCodeCopyStaticCode(guestCode, [], &staticCode) == errSecSuccess,
              let staticCode
        else {
            return nil
        }

        var infoCF: CFDictionary?
        guard SecCodeCopySigningInformation(staticCode, SecCSFlags(rawValue: kSecCSSigningInformation), &infoCF) == errSecSuccess,
              let info = infoCF as? [String: Any]
        else {
            return nil
        }

        let bundleID = info[kSecCodeInfoIdentifier as String] as? String
        let teamID = info[kSecCodeInfoTeamIdentifier as String] as? String
        let flags = (info[kSecCodeInfoFlags as String] as? NSNumber)?.uint32Value ?? 0
        let hasHardenedRuntime = (flags & SecCodeSignatureFlags.runtime.rawValue) != 0

        return EVMSignerPeerIdentity(
            effectiveUID: decoded.euid,
            pid: decoded.pid,
            bundleIdentifier: bundleID,
            teamIdentifier: teamID,
            hasHardenedRuntime: hasHardenedRuntime,
            passesDesignatedRequirement: passesRequirement
        )
    }
}
