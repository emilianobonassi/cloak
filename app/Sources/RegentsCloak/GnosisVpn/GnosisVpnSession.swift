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

    private var postureRequiresTeardown: Bool {
        currentProfile != .privateCloud || currentOffline
    }

    private struct PolicyDriftError: LocalizedError {
        let errorDescription: String?
    }

    private static func observeLivePolicy() async throws -> PolicySnapshot {
        try await PersonalAgentHomeClient.observePolicy(
            dataDir: Launch.layout.support.path,
            dimensions: AgentHomeStore.liveDimensions(
                settings: AppSettings.standard,
                supervisor: Launch.supervisor
            )
        )
    }

    private static func verifyOwnerAndRecheckPolicy(
        reason: String,
        expectedEpoch: UInt64? = nil,
        expectedPostureHash: String? = nil
    ) async throws -> Bool {
        let before = try await observeLivePolicy()
        if let exp = expectedEpoch, before.policyEpoch != exp {
            throw PolicyDriftError(
                errorDescription: "Security posture changed after preparation. Review and confirm again."
            )
        }
        if let hash = expectedPostureHash, before.postureHash != hash {
            throw PolicyDriftError(
                errorDescription: "Security posture hash drifted. Review and confirm again."
            )
        }
        do {
            try await OwnerAuth.authenticateForSigning(reason: reason, bypassGrace: true)
        } catch OwnerAuth.Failure.cancelled {
            return false
        }
        let after = try await observeLivePolicy()
        if after.policyEpoch != before.policyEpoch || after.postureHash != before.postureHash {
            throw PolicyDriftError(
                errorDescription: "Security posture changed during authentication. Retry after reviewing."
            )
        }
        return true
    }

    static func teardownDetachedIfNeeded(reason: PrivateFundsTeardownReason) {
        let restricted = AppSettings.standard.effectiveSecurityProfile != .privateCloud
            || AppSettings.standard.offlineSessionEnforced
        guard reason.locksWalletsHard || restricted else { return }
        let dir = Launch.layout.support.path
        let journalPath = (dir as NSString).appendingPathComponent("gnosis-vpn-journal.json")
        guard FileManager.default.fileExists(atPath: journalPath) else { return }
        let lockReason = reason.lockMessage
        Task {
            do {
                let outcome = try await GnosisVpnEngine.teardownForPosture(
                    dataDir: dir,
                    reason: lockReason
                )
                if outcome.disconnected, let session = ifInitialized {
                    session.lastNotice = outcome.note
                }
            } catch {
                if let session = ifInitialized {
                    session.lastError = session.displayError(error)
                }
            }
        }
    }

    func deactivate(reason: PrivateFundsTeardownReason) {
        visible = false
        stopPolling()
        _ = guardState.invalidate()
        pendingApproval = nil
        if reason.locksWalletsHard || postureRequiresTeardown {
            snapshot = nil
            teardownTunnel(reason: reason.lockMessage)
        }
    }

    func profileChanged(reason: PrivateFundsTeardownReason) {
        let token = guardState.invalidate()
        pendingApproval = nil
        if reason.locksWalletsHard || postureRequiresTeardown {
            snapshot = nil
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
            let reason = "Confirm it's you to pin the verified SHA-256 digest for Gnosis VPN (\(role))."
            let authed = try await Self.verifyOwnerAndRecheckPolicy(reason: reason)
            guard guardState.isCurrent(token) else { return }
            guard authed else {
                lastError = "Owner authentication was cancelled — binary was not pinned."
                return
            }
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
            let reason = "Confirm it's you to remove the SHA-256 pin for Gnosis VPN (\(role))."
            let authed = try await Self.verifyOwnerAndRecheckPolicy(reason: reason)
            guard guardState.isCurrent(token) else { return }
            guard authed else {
                lastError = "Owner authentication was cancelled — pin was not removed."
                return
            }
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
            _ = try await Self.observeLivePolicy()
            guard guardState.isCurrent(token) else { return }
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
            let authed = try await Self.verifyOwnerAndRecheckPolicy(
                reason: pending.review.summary,
                expectedEpoch: pending.review.binding.policyEpoch,
                expectedPostureHash: pending.review.binding.postureHash
            )
            guard guardState.isCurrent(token) else { return }
            guard authed else {
                lastError = "Owner authentication was cancelled — Gnosis VPN action was not run."
                return
            }
            let liveProfile = currentProfile
            let liveOffline = currentOffline
            let liveTor = cloakTorRunning
            guard liveProfile == .privateCloud, !liveOffline else {
                lastError = "Security posture no longer allows connecting Gnosis VPN."
                pendingApproval = nil
                return
            }
            let outcome = try await GnosisVpnEngine.executeAction(
                dataDir: dataDir,
                profile: liveProfile,
                offlineSessionEnforced: liveOffline,
                cloakTorRunning: liveTor,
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
            do {
                let outcome = try await GnosisVpnEngine.teardownForPosture(
                    dataDir: dir,
                    reason: reason
                )
                if guardState.isCurrent(token), outcome.disconnected {
                    lastNotice = outcome.note
                }
            } catch {
                if guardState.isCurrent(token) {
                    lastError = displayError(error)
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
