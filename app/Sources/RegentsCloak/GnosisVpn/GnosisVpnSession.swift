import CloakChat
import CloakControl
import CloakFFI
import CloakSupervisor
import Foundation
import Observation

struct PendingGnosisVpnApproval: Identifiable, Sendable {
    let review: GnosisVpnApprovalReviewDTO
    let action: String
    let destinationId: String?
    let sourceProposalId: String?
    let expectedRevision: UInt64

    var id: String { review.id }
}

@MainActor
@Observable
final class GnosisVpnSession {
    static private(set) var ifInitialized: GnosisVpnSession?
    static var shared: GnosisVpnSession {
        if let existing = ifInitialized {
            return existing
        }
        let created = GnosisVpnSession()
        ifInitialized = created
        return created
    }

    private(set) var snapshot: GnosisVpnWorkspaceSnapshotDTO?
    private(set) var busy = false
    private(set) var actionInFlight: String?
    var lastError: String?
    var lastNotice: String?
    var pendingApproval: PendingGnosisVpnApproval?

    private var guardState = GnosisVpnGenerationGuard()
    private var visible = false
    private var pollTask: Task<Void, Never>?
    private let principalId = UUID()

    private init() {}

    private var dataDir: String {
        Launch.layout.support.path
    }

    private var currentProfile: SecurityProfile {
        AppSettings.standard.effectiveSecurityProfile
    }

    private var currentOffline: Bool {
        AppSettings.standard.offlineSessionEnforced
    }

    private var cloakTorRunning: Bool {
        Launch.supervisor.torSocket != nil
    }

    func setVisible(_ isVisible: Bool) {
        guard visible != isVisible else { return }
        visible = isVisible
        if isVisible {
            Task { await refreshStatus() }
            startPolling()
        } else {
            stopPolling()
            _ = guardState.invalidate()
            pendingApproval = nil
        }
    }

    func stopForQuit() {
        visible = false
        stopPolling()
        _ = guardState.invalidate()
        pendingApproval = nil
    }

    func deactivate(reason: PrivateFundsTeardownReason) {
        visible = false
        stopPolling()
        _ = guardState.invalidate()
        pendingApproval = nil
        if reason.locksWalletsHard || currentProfile == .localOnly || currentOffline {
            teardownTunnel(reason: reason.lockMessage)
        }
    }

    func profileChanged(reason: PrivateFundsTeardownReason) {
        let token = guardState.invalidate()
        pendingApproval = nil
        if reason.locksWalletsHard || currentProfile == .localOnly || currentOffline {
            teardownTunnel(reason: reason.lockMessage)
        } else if visible {
            Task { await refreshStatus(expectedToken: token) }
        }
    }

    func refreshStatus(expectedToken: UInt64? = nil) async {
        let token = expectedToken ?? guardState.generation
        busy = true
        defer {
            if guardState.isCurrent(token) {
                busy = false
            }
        }
        do {
            let next = try await GnosisVpnEngine.status(
                dataDir: dataDir,
                profile: currentProfile,
                offlineSessionEnforced: currentOffline,
                cloakTorRunning: cloakTorRunning
            )
            guard guardState.accept(token: token, revision: next.revision) else { return }
            snapshot = next
            lastError = nil
        } catch {
            guard guardState.isCurrent(token) else { return }
            lastError = displayError(error)
        }
    }

    func pinBinary(role: String, path: String, expectedSha256: String) async {
        let token = guardState.generation
        actionInFlight = "pin:\(role)"
        lastError = nil
        defer {
            if guardState.isCurrent(token) {
                actionInFlight = nil
            }
        }
        do {
            let pinned = try await GnosisVpnEngine.pinBinary(
                dataDir: dataDir,
                role: role,
                binaryPath: path,
                expectedSha256: expectedSha256,
                releaseTag: snapshot?.verification.installGuide.latestReleaseVersion
            )
            guard guardState.isCurrent(token) else { return }
            lastNotice = "Pinned \(role) SHA-256 (\(GnosisVpnDisplayHelpers.shortMiddle(pinned.sha256, head: 10, tail: 6)))."
            await refreshStatus(expectedToken: token)
        } catch {
            guard guardState.isCurrent(token) else { return }
            lastError = displayError(error)
        }
    }

    func unpinBinary(role: String) async {
        let token = guardState.generation
        actionInFlight = "unpin:\(role)"
        lastError = nil
        defer {
            if guardState.isCurrent(token) {
                actionInFlight = nil
            }
        }
        do {
            _ = try await GnosisVpnEngine.unpinBinary(dataDir: dataDir, role: role)
            guard guardState.isCurrent(token) else { return }
            lastNotice = "Removed SHA-256 pin for \(role)."
            await refreshStatus(expectedToken: token)
        } catch {
            guard guardState.isCurrent(token) else { return }
            lastError = displayError(error)
        }
    }

    func beginApproval(
        action: String,
        destinationId: String? = nil,
        keepAlive: String? = "15m",
        sourceProposalId: String? = nil
    ) async {
        let token = guardState.generation
        actionInFlight = "prepare:\(action)"
        lastError = nil
        defer {
            if guardState.isCurrent(token) {
                actionInFlight = nil
            }
        }
        do {
            let review = try await GnosisVpnEngine.prepareApproval(
                dataDir: dataDir,
                profile: currentProfile,
                offlineSessionEnforced: currentOffline,
                cloakTorRunning: cloakTorRunning,
                action: action,
                destinationId: destinationId,
                keepAlive: keepAlive,
                approvingPrincipalId: principalId,
                approvingDeviceId: "mac-local-owner"
            )
            guard guardState.isCurrent(token) else { return }
            pendingApproval = PendingGnosisVpnApproval(
                review: review,
                action: action,
                destinationId: destinationId,
                sourceProposalId: sourceProposalId,
                expectedRevision: snapshot?.revision ?? 0
            )
        } catch {
            guard guardState.isCurrent(token) else { return }
            lastError = displayError(error)
        }
    }

    func confirmPendingApproval() async {
        guard let pending = pendingApproval else { return }
        let token = guardState.generation
        actionInFlight = "exec:\(pending.action)"
        lastError = nil
        defer {
            if guardState.isCurrent(token) {
                actionInFlight = nil
            }
        }
        do {
            let outcome = try await GnosisVpnEngine.executeAction(
                dataDir: dataDir,
                profile: currentProfile,
                offlineSessionEnforced: currentOffline,
                cloakTorRunning: cloakTorRunning,
                action: pending.action,
                destinationId: pending.destinationId,
                keepAlive: pending.review.keepAlive,
                expectedRevision: pending.expectedRevision,
                approvalBinding: pending.review.binding,
                sourceProposalId: pending.sourceProposalId
            )
            guard guardState.accept(token: token, revision: outcome.revision) else { return }
            pendingApproval = nil
            snapshot = outcome.snapshot
            lastNotice = outcome.message
        } catch {
            guard guardState.isCurrent(token) else { return }
            lastError = displayError(error)
        }
    }

    func runDirectAction(
        _ action: String,
        destinationId: String? = nil,
        sourceProposalId: String? = nil
    ) async {
        let token = guardState.generation
        actionInFlight = "exec:\(action)"
        lastError = nil
        defer {
            if guardState.isCurrent(token) {
                actionInFlight = nil
            }
        }
        do {
            let outcome = try await GnosisVpnEngine.executeAction(
                dataDir: dataDir,
                profile: currentProfile,
                offlineSessionEnforced: currentOffline,
                cloakTorRunning: cloakTorRunning,
                action: action,
                destinationId: destinationId,
                keepAlive: nil,
                expectedRevision: snapshot?.revision,
                approvalBinding: nil,
                sourceProposalId: sourceProposalId
            )
            guard guardState.accept(token: token, revision: outcome.revision) else { return }
            snapshot = outcome.snapshot
            lastNotice = outcome.message
        } catch {
            guard guardState.isCurrent(token) else { return }
            lastError = displayError(error)
        }
    }

    func dismissProposal(_ proposalId: String) async {
        let token = guardState.generation
        actionInFlight = "dismiss:\(proposalId)"
        defer {
            if guardState.isCurrent(token) {
                actionInFlight = nil
            }
        }
        do {
            _ = try await GnosisVpnEngine.resolveProposal(
                dataDir: dataDir,
                proposalId: proposalId,
                status: "dismissed"
            )
            guard guardState.isCurrent(token) else { return }
            lastNotice = "Dismissed Gnosis VPN proposal."
            await refreshStatus(expectedToken: token)
        } catch {
            guard guardState.isCurrent(token) else { return }
            lastError = displayError(error)
        }
    }

    private func teardownTunnel(reason: String) {
        let dir = dataDir
        let token = guardState.generation
        Task {
            if let outcome = try? await GnosisVpnEngine.teardownForPosture(
                dataDir: dir,
                reason: reason
            ) {
                if guardState.isCurrent(token), outcome.disconnected {
                    lastNotice = outcome.note
                }
            }
            if visible, guardState.isCurrent(token) {
                await refreshStatus(expectedToken: token)
            }
        }
    }

    private func startPolling() {
        stopPolling()
        pollTask = Task { @MainActor [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(8))
                guard let self, self.visible, !Task.isCancelled else { break }
                if self.actionInFlight == nil {
                    await self.refreshStatus()
                }
            }
        }
    }

    private func stopPolling() {
        pollTask?.cancel()
        pollTask = nil
    }

    private func displayError(_ error: Error) -> String {
        if let ffi = error as? CloakFFIError {
            return ffi.message
        }
        return error.localizedDescription
    }
}
