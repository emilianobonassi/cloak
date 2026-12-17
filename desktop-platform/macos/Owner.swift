import Foundation
import LocalAuthentication

extension Platform {
    static func authorize() async throws {
        let bytes = FileHandle.standardInput.readDataToEndOfFile()
        guard let reason = String(data: bytes, encoding: .utf8), !reason.isEmpty else {
            throw Notice("Request details are unavailable.")
        }
        let context = LAContext()
        do {
            let approved = try await context.evaluatePolicy(
                .deviceOwnerAuthentication,
                localizedReason: reason
            )
            if approved { return }
        } catch {}
        throw Notice("The request was declined.")
    }
}
