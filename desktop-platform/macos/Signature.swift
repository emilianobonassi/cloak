import Foundation
import Security

extension Platform {
    // Inspect the bytes in Cloak’s private copy. Never launch a provider or
    // contact a certificate service. The result describes this copy only.
    static func providerSignature(_ service: String, _ path: String) throws {
        let policy: String
        switch service {
        case "darkbloom":
            policy = #"anchor apple generic and identifier "io.darkbloom.provider" and certificate leaf[subject.OU] = "SLDQ2GJ6TL" and certificate leaf = H"95b67556e04653f56ba5411d20d33dd263ef6e2a""#
        case "malibu":
            policy = #"anchor apple generic and identifier "live.malibu.provider.cli" "#
                + "and certificate 1[field.1.2.840.113635.100.6.2.6] exists "
                + "and certificate leaf[field.1.2.840.113635.100.6.1.13] exists "
                + #"and certificate leaf[subject.OU] = "YF7XNRJUG4""#
        default:
            throw Notice("Choose a supported provider.")
        }

        var requirement: SecRequirement?
        if SecRequirementCreateWithString(policy as CFString, [], &requirement) != errSecSuccess {
            throw Notice("The provider’s signature policy is unavailable.")
        }
        let flags = SecCSFlags(rawValue: kSecCSCheckAllArchitectures | kSecCSStrictValidate)
            .union(.noNetworkAccess)
        var binary: SecStaticCode?
        let url = URL(fileURLWithPath: path, isDirectory: false)
        if let requirement,
           SecStaticCodeCreateWithPath(url as CFURL, [], &binary) == errSecSuccess,
           let binary,
           SecStaticCodeCheckValidity(binary, flags, requirement) == errSecSuccess,
           service != "malibu" || malibuRuntime(binary) {
            try Event(state: "ready", text: "The signature matches this provider.").send()
        } else {
            try Event(state: "mismatch", text: "The signature could not be confirmed offline.").send()
        }
    }

    private static func malibuRuntime(_ binary: SecStaticCode) -> Bool {
        var details: CFDictionary?
        let options = SecCSFlags(rawValue: kSecCSSigningInformation)
        if SecCodeCopySigningInformation(binary, options, &details) == errSecSuccess,
           let info = details as? [String: Any],
           let flags = info[kSecCodeInfoFlags as String] as? NSNumber {
            let runtime: UInt32 = 0x0001_0000
            let debug: UInt32 = 0x0000_0004
            let entitlements = info[kSecCodeInfoEntitlementsDict as String] as? [String: Any]
            let exceptions = [
                "com.apple.security.get-task-allow",
                "com.apple.security.cs.allow-dyld-environment-variables",
                "com.apple.security.cs.disable-library-validation",
            ]
            return flags.uint32Value & (runtime | debug) == runtime
                && !exceptions.contains { entitlements?[$0] as? Bool == true }
        }
        return false
    }
}
