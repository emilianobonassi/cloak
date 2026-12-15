import Foundation
import LocalAuthentication

/// Reusable macOS device-owner re-authentication gate for sensitive wallet signing actions (P1-6).
///
/// Uses `LAContext` (`deviceOwnerAuthentication`: Touch ID / Watch / macOS account password)
/// with a short configurable grace window (default 60s) to protect user-initiated transfers,
/// bridges, and top-ups without breaking headless `XCTest` / Swift Testing runs.
public enum OwnerAuth {
    public enum Failure: Error, LocalizedError, Equatable, Sendable {
        case unavailable(String)
        case cancelled
        case failed(String)

        public var errorDescription: String? {
            switch self {
            case .unavailable(let detail): return detail
            case .cancelled: return "Authentication was cancelled."
            case .failed(let detail): return detail
            }
        }
    }

    public static let defaultGraceWindow: TimeInterval = 60

    private static let lock = NSLock()
    private nonisolated(unsafe) static var lastAuthenticatedAt: Date?

    /// Returns true ONLY when running inside automated XCTest / Swift Testing harnesses (DEBUG builds only).
    public static var isRunningUnderUnitTests: Bool {
        #if DEBUG
        guard NSClassFromString("XCTestCase") != nil else { return false }
        let env = ProcessInfo.processInfo.environment
        if env["XCTestConfigurationFilePath"] != nil { return true }
        let proc = ProcessInfo.processInfo.processName
        return proc == "xctest" || proc == "swiftpm-testing-helper"
        #else
        return false
        #endif
    }

    public static func invalidateGraceWindow() {
        lock.withLock { lastAuthenticatedAt = nil }
    }

    /// Prompts the device owner (Touch ID / macOS account password) before executing a
    /// user-initiated wallet signing operation. Defaults to requiring fresh authentication
    /// (`bypassGrace: true`) so one action cannot silently authorize another within 60s.
    public static func authenticateForSigning(
        reason: String,
        graceWindow: TimeInterval = defaultGraceWindow,
        bypassGrace: Bool = true
    ) async throws(Failure) {
        if isRunningUnderUnitTests { return }
        try await authenticateForSigning(
            reason: reason,
            graceWindow: graceWindow,
            bypassGrace: bypassGrace,
            now: { .now },
            evaluator: { prompt throws(Failure) in try await Self.evaluateDeviceOwner(reason: prompt) }
        )
    }

    /// Testable core accepting a clock and custom evaluator closure.
    public static func authenticateForSigning(
        reason: String,
        graceWindow: TimeInterval = defaultGraceWindow,
        bypassGrace: Bool = true,
        now: @Sendable () -> Date,
        evaluator: @Sendable (String) async throws(Failure) -> Void
    ) async throws(Failure) {
        let current = now()
        if !bypassGrace, graceWindow > 0 {
            let withinGrace = lock.withLock {
                if let last = lastAuthenticatedAt, current.timeIntervalSince(last) >= 0,
                   current.timeIntervalSince(last) < graceWindow {
                    return true
                }
                return false
            }
            if withinGrace { return }
        }
        do {
            try await evaluator(reason)
        } catch {
            invalidateGraceWindow()
            throw error
        }
        if !bypassGrace, graceWindow > 0 {
            lock.withLock { lastAuthenticatedAt = now() }
        }
    }

    private final class CancelableLAContext: @unchecked Sendable {
        let context = LAContext()
        func invalidate() { context.invalidate() }
    }

    private static func evaluateDeviceOwner(reason: String) async throws(Failure) {
        let box = CancelableLAContext()
        var canErr: NSError?
        guard box.context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &canErr) else {
            throw .unavailable(canErr?.localizedDescription ?? "Device owner authentication is unavailable on this Mac.")
        }
        if Task.isCancelled {
            box.invalidate()
            throw .cancelled
        }
        do {
            let ok = try await withTaskCancellationHandler {
                try await box.context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason)
            } onCancel: {
                box.invalidate()
            }
            guard ok else { throw Failure.failed("Device owner authentication did not succeed.") }
        } catch let failure as Failure {
            throw failure
        } catch is CancellationError {
            throw .cancelled
        } catch let la as LAError where la.code == .userCancel || la.code == .appCancel || la.code == .systemCancel {
            throw .cancelled
        } catch {
            throw .failed(error.localizedDescription)
        }
    }
}
