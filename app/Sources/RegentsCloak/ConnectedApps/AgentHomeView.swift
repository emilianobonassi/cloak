import CloakChat
import CloakControl
import CloakDoor
import CloakSupervisor
import CryptoKit
import Foundation
import Observation
import SwiftUI

/// Live @MainActor coordinator for Personal Agent Home (PolicyEpoch, Proposals Inbox, Project Context Packs, Jobs & Receipts).
@MainActor @Observable
final class AgentHomeStore {
    static let shared = AgentHomeStore()

    private(set) var livePolicy: PolicySnapshot?
    private(set) var packs: [ProjectContextPack] = []
    private(set) var proposals: [WorkProposal] = []
    private(set) var siwaProposals: [SiwaGrantProposalRecord] = []
    private(set) var jobs: [DurableJob] = []
    private(set) var receipts: [VerifiedReceiptEntry] = []
    private(set) var loading = false
    private(set) var busyJobIDs: Set<UUID> = []
    var errorMessage: String?
    var statusNotice: String?

    private var refreshGen: UInt64 = 0
    private var startupReconciled = false

    private static func privateTermsDigest(_ raw: String) -> String {
        let terms = Array(Set(PrivacyShieldPolicy.parsePrivateTerms(raw))).sorted()
        guard !terms.isEmpty else { return "" }
        var hasher = SHA256()
        for term in terms {
            hasher.update(data: Data(term.utf8))
            hasher.update(data: Data([0]))
        }
        return "sha256:" + hasher.finalize().map { String(format: "%02x", $0) }.joined()
    }

    static func liveDimensions(settings: AppSettings, supervisor: Supervisor) -> PolicyDimensions {
        let effective = settings.effectiveSecurityProfile
        let offline = settings.offlineSessionEnforced
        let requireTor = settings.tokenTor || effective == .anonCloud
        let antseedServing = (AppDelegate.current?.madeAntseedMode?.servingActive == true)
            || (AppDelegate.current?.madeAntseedMode?.colony.active == true)
        let malibuServing = AppDelegate.current?.madeMalibuStore?.hostDaemonRunning == true
        #if DARKBLOOM
        let dbState = AppDelegate.current?.madeDarkbloomMode?.state
        let darkbloomServing = dbState == .serving || dbState == .loading || dbState == .connecting
        #else
        let darkbloomServing = false
        #endif
        var dims = PolicyDimensions(
            securityProfile: effective.rawValue,
            offlineSessionEnforced: offline,
            torRunning: supervisor.phase == .running,
            appsPaused: settings.doorPaused,
            servingEnabled: antseedServing || malibuServing || darkbloomServing,
            requireTorForWork: requireTor
        )
        dims.requireTorForCloud = requireTor
        dims.coverTrafficEnabled = settings.cover && !offline && effective != .localOnly
        dims.localRewriterRequired = settings.promptRewriting != .off
        dims.allowHttpsProvisioning = !offline && effective != .localOnly
        dims.allowP2pDownload = !offline && effective == .privateCloud
        dims.allowP2pSeeding = !offline && effective == .privateCloud
        dims.firewallLevel = settings.firewallLevel.rawValue
        dims.neuralPiiFailClosed = settings.doorNeuralPIIFailurePolicy == .block
        dims.globalPrivateTermsDigest = privateTermsDigest(settings.doorPrivateTerms)
        dims.paranoidModeEnabled = settings.paranoidModeEnabled ? true : nil
        return dims
    }

    func refresh(settings: AppSettings, supervisor: Supervisor) async {
        refreshGen &+= 1
        let gen = refreshGen
        loading = true
        defer { if gen == refreshGen { loading = false } }
        let dir = Launch.layout.support.path
        if !startupReconciled {
            startupReconciled = true
            _ = try? await PersonalAgentHomeClient.reconcileJobsOnStartup(dataDir: dir)
        }
        let dims = Self.liveDimensions(settings: settings, supervisor: supervisor)
        do {
            async let policyTask = PersonalAgentHomeClient.observePolicy(dataDir: dir, dimensions: dims)
            async let packsTask = PersonalAgentHomeClient.listPacks(dataDir: dir)
            async let propsTask = PersonalAgentHomeClient.listProposals(dataDir: dir)
            async let siwaTask = PersonalAgentHomeClient.listSiwaGrantProposals(dataDir: dir)
            async let jobsTask = PersonalAgentHomeClient.listJobs(dataDir: dir)
            async let receiptsTask = PersonalAgentHomeClient.listReceipts(dataDir: dir, limit: 40)
            let (p, pk, pr, sp, jb, rc) = try await (policyTask, packsTask, propsTask, siwaTask, jobsTask, receiptsTask)
            guard gen == refreshGen else { return }
            livePolicy = p
            packs = pk
            proposals = pr
            siwaProposals = sp
            jobs = jb
            receipts = rc
            errorMessage = nil
        } catch {
            guard gen == refreshGen else { return }
            errorMessage = error.localizedDescription
        }
    }

    func upsertPack(_ pack: ProjectContextPack, settings: AppSettings, supervisor: Supervisor) async -> Bool {
        let dir = Launch.layout.support.path
        do {
            let saved = try await PersonalAgentHomeClient.upsertPack(dataDir: dir, pack: pack)
            statusNotice = "Saved context pack \"\(saved.name)\" (v\(saved.packVersion))."
            errorMessage = nil
            await refresh(settings: settings, supervisor: supervisor)
            return true
        } catch {
            errorMessage = error.localizedDescription
            return false
        }
    }

    func deletePack(_ projectId: UUID, name: String, settings: AppSettings, supervisor: Supervisor) async {
        let dir = Launch.layout.support.path
        do {
            _ = try await PersonalAgentHomeClient.deletePack(dataDir: dir, projectId: projectId)
            statusNotice = "Removed context pack \"\(name)\". Your workspace folders were not modified."
            errorMessage = nil
            await refresh(settings: settings, supervisor: supervisor)
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    func approveStagedProposal(_ proposal: WorkProposal, settings: AppSettings, supervisor: Supervisor) async -> HandoffCommitOutcome? {
        let dir = Launch.layout.support.path
        do {
            let prePolicy = try await PersonalAgentHomeClient.observePolicy(
                dataDir: dir,
                dimensions: Self.liveDimensions(settings: settings, supervisor: supervisor)
            )
            _ = try prePolicy.requireAuthoritativeHash()
            try proposal.validateBindingV3ForApproval(livePolicy: prePolicy, expectedStage: .finalPublish)
            do {
                try await OwnerAuth.authenticateForSigning(
                    reason: "Approve and save staged agent handoff",
                    bypassGrace: true
                )
            } catch OwnerAuth.Failure.cancelled {
                errorMessage = "Touch ID / password verification was cancelled — proposal was not approved."
                return nil
            }
            let freshPolicy = try await PersonalAgentHomeClient.observePolicy(
                dataDir: dir,
                dimensions: Self.liveDimensions(settings: settings, supervisor: supervisor)
            )
            _ = try freshPolicy.requireAuthoritativeHash()
            try proposal.validateBindingV3ForApproval(livePolicy: freshPolicy, expectedStage: .finalPublish)
            let owner = AgentPrincipal(kind: .owner, label: NSFullUserName().isEmpty ? "Owner" : NSFullUserName())
            let outcome = try await PersonalAgentHomeClient.approveStagedHandoff(StagedHandoffApproveRequest(
                dataDir: dir,
                proposalId: proposal.proposalId,
                expectedProposalHash: proposal.proposalHash,
                approver: owner,
                livePolicy: freshPolicy
            ))
            statusNotice = "Saved verified handoff \(outcome.artifact.fileName) (0600) with Ed25519 receipt."
            errorMessage = nil
            await refresh(settings: settings, supervisor: supervisor)
            await UnifiedAgentProposalsStore.shared.refresh(settings: settings)
            return outcome
        } catch {
            errorMessage = error.localizedDescription
            await refresh(settings: settings, supervisor: supervisor)
            await UnifiedAgentProposalsStore.shared.refresh(settings: settings)
            return nil
        }
    }

    func upgradeLegacyProposal(_ proposal: WorkProposal, settings: AppSettings, supervisor: Supervisor) async -> WorkProposal? {
        let dir = Launch.layout.support.path
        do {
            let freshPolicy = try await PersonalAgentHomeClient.observePolicy(
                dataDir: dir,
                dimensions: Self.liveDimensions(settings: settings, supervisor: supervisor)
            )
            let upgraded = try await PersonalAgentHomeClient.upgradeLegacyHandoffProposal(
                dataDir: dir,
                proposalId: proposal.proposalId,
                livePolicy: freshPolicy
            )
            statusNotice = "Re-rehearsed draft under Epoch #\(freshPolicy.policyEpoch). Review and approve with Touch ID."
            errorMessage = nil
            await refresh(settings: settings, supervisor: supervisor)
            await UnifiedAgentProposalsStore.shared.refresh(settings: settings)
            return upgraded
        } catch {
            errorMessage = error.localizedDescription
            await refresh(settings: settings, supervisor: supervisor)
            return nil
        }
    }

    func recoverHandoffJob(_ job: DurableJob, settings: AppSettings, supervisor: Supervisor) async -> HandoffCommitOutcome? {
        guard busyJobIDs.insert(job.jobId).inserted else { return nil }
        defer { busyJobIDs.remove(job.jobId) }
        guard let proposalId = job.proposalId else {
            errorMessage = "Job is missing its proposal reference and cannot be recovered automatically."
            return nil
        }
        let dir = Launch.layout.support.path
        do {
            do {
                try await OwnerAuth.authenticateForSigning(
                    reason: "Recover and finish interrupted agent handoff commit",
                    bypassGrace: true
                )
            } catch OwnerAuth.Failure.cancelled {
                errorMessage = "Touch ID / password verification was cancelled — recovery did not run."
                return nil
            }
            let freshPolicy = try await PersonalAgentHomeClient.observePolicy(
                dataDir: dir,
                dimensions: Self.liveDimensions(settings: settings, supervisor: supervisor)
            )
            let owner = AgentPrincipal(kind: .owner, label: NSFullUserName().isEmpty ? "Owner" : NSFullUserName())
            let outcome = try await PersonalAgentHomeClient.recoverHandoff(
                dataDir: dir,
                proposalId: proposalId,
                approver: owner,
                livePolicy: freshPolicy
            )
            statusNotice = "Recovered verified handoff \(outcome.artifact.fileName) (0600) with Ed25519 receipt."
            errorMessage = nil
            await refresh(settings: settings, supervisor: supervisor)
            await UnifiedAgentProposalsStore.shared.refresh(settings: settings)
            return outcome
        } catch {
            errorMessage = error.localizedDescription
            await refresh(settings: settings, supervisor: supervisor)
            return nil
        }
    }

    func denyProposal(_ proposal: WorkProposal, reason: String?, settings: AppSettings, supervisor: Supervisor) async -> Bool {
        let dir = Launch.layout.support.path
        let owner = AgentPrincipal(kind: .owner, label: NSFullUserName().isEmpty ? "Owner" : NSFullUserName())
        do {
            _ = try await PersonalAgentHomeClient.denyProposal(
                dataDir: dir,
                proposalId: proposal.proposalId,
                approver: owner,
                reason: reason?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == true ? nil : reason
            )
            statusNotice = "Dismissed proposal."
            errorMessage = nil
            await refresh(settings: settings, supervisor: supervisor)
            await UnifiedAgentProposalsStore.shared.refresh(settings: settings)
            return true
        } catch {
            errorMessage = error.localizedDescription
            return false
        }
    }

    func approveSiwaProposal(_ proposal: SiwaGrantProposalRecord, settings: AppSettings, supervisor: Supervisor) async -> SiwaGrantApprovalOutcome? {
        let dir = Launch.layout.support.path
        do {
            guard proposal.policyEpoch > 0 else {
                errorMessage = "This SIWA grant proposal is missing a valid PolicyEpoch. Run cloak siwa grant again to re-stage."
                return nil
            }
            let prePolicy = try await PersonalAgentHomeClient.observePolicy(
                dataDir: dir,
                dimensions: Self.liveDimensions(settings: settings, supervisor: supervisor)
            )
            if prePolicy.policyEpoch != proposal.policyEpoch {
                errorMessage = "Security posture changed since Epoch #\(proposal.policyEpoch) (now #\(prePolicy.policyEpoch)). Re-propose this grant to review."
                await refresh(settings: settings, supervisor: supervisor)
                return nil
            }
            do {
                try await OwnerAuth.authenticateForSigning(
                    reason: "Approve SIWA access grant for \(proposal.agentName)",
                    bypassGrace: true
                )
            } catch OwnerAuth.Failure.cancelled {
                errorMessage = "Touch ID / password verification was cancelled — grant was not approved."
                return nil
            } catch {
                errorMessage = error.localizedDescription
                return nil
            }
            let livePolicy = try await PersonalAgentHomeClient.observePolicy(
                dataDir: dir,
                dimensions: Self.liveDimensions(settings: settings, supervisor: supervisor)
            )
            let outcome = try await PersonalAgentHomeClient.approveSiwaGrantProposal(
                dataDir: dir,
                proposalId: proposal.proposalId,
                expectedProposalHash: proposal.proposalHash,
                livePolicyEpoch: livePolicy.policyEpoch,
                expectedPolicyEpoch: proposal.policyEpoch
            )
            statusNotice = "Approved SIWA access grant \(outcome.grant.grantId.uuidString.lowercased().prefix(8))… for \(proposal.agentName)."
            errorMessage = nil
            await refresh(settings: settings, supervisor: supervisor)
            await UnifiedAgentProposalsStore.shared.refresh(settings: settings)
            return outcome
        } catch {
            errorMessage = error.localizedDescription
            await refresh(settings: settings, supervisor: supervisor)
            await UnifiedAgentProposalsStore.shared.refresh(settings: settings)
            return nil
        }
    }

    func denySiwaProposal(_ proposal: SiwaGrantProposalRecord, reason: String?, settings: AppSettings, supervisor: Supervisor) async -> Bool {
        let dir = Launch.layout.support.path
        let trimmed = reason?.trimmingCharacters(in: .whitespacesAndNewlines)
        do {
            _ = try await PersonalAgentHomeClient.denySiwaGrantProposal(
                dataDir: dir,
                proposalId: proposal.proposalId,
                reason: trimmed?.isEmpty == true ? nil : trimmed
            )
            statusNotice = "Denied SIWA grant proposal for \(proposal.agentName)."
            errorMessage = nil
            await refresh(settings: settings, supervisor: supervisor)
            await UnifiedAgentProposalsStore.shared.refresh(settings: settings)
            return true
        } catch {
            errorMessage = error.localizedDescription
            return false
        }
    }

    func requestStop(jobId: UUID, settings: AppSettings, supervisor: Supervisor) async {
        guard busyJobIDs.insert(jobId).inserted else { return }
        defer { busyJobIDs.remove(jobId) }
        let dir = Launch.layout.support.path
        do {
            _ = try await PersonalAgentHomeClient.requestStopJob(dataDir: dir, jobId: jobId)
            statusNotice = "Stop requested. Waiting for confirmation."
            errorMessage = nil
            await refresh(settings: settings, supervisor: supervisor)
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    func confirmStop(jobId: UUID, settings: AppSettings, supervisor: Supervisor) async {
        guard busyJobIDs.insert(jobId).inserted else { return }
        defer { busyJobIDs.remove(jobId) }
        let dir = Launch.layout.support.path
        do {
            _ = try await PersonalAgentHomeClient.confirmStopJob(dataDir: dir, jobId: jobId)
            statusNotice = "Confirmed job stopped."
            errorMessage = nil
            await refresh(settings: settings, supervisor: supervisor)
        } catch {
            errorMessage = error.localizedDescription
        }
    }
}

/// Native macOS 26 Personal Agent Home workspace inside Connected Apps:
/// live PolicyEpoch posture, Proposals Inbox with verified staged-draft approval, Project Context Packs, and Jobs/Receipts.
struct AgentHomeView: View {
    let door: Door
    let supervisor: Supervisor
    @Bindable var settings: AppSettings
    @Bindable var selection: MainWindowSelection

    @State private var store = AgentHomeStore.shared
    @State private var activeSheet: ActiveSheet?
    @State private var deletingPack: ProjectContextPack?
    @State private var showResolvedProposals = false
    @State private var copiedMCPSnippet = false
    @State private var handoffError: String?

    enum ActiveSheet: Identifiable {
        case newPack
        case editPack(ProjectContextPack)
        case reviewProposal(WorkProposal)
        case reviewSiwaProposal(SiwaGrantProposalRecord)
        case previewHandoff(VerifiedHandoffReadResult)

        var id: String {
            switch self {
            case .newPack: "new-pack"
            case .editPack(let p): "edit-\(p.projectId.uuidString)"
            case .reviewProposal(let pr): "review-\(pr.proposalId.uuidString)"
            case .reviewSiwaProposal(let sp): "siwa-\(sp.proposalId.uuidString)"
            case .previewHandoff(let h): "handoff-\(h.artifact.artifactId.uuidString)"
            }
        }
    }

    private var pendingOrStaleProposals: [WorkProposal] {
        store.proposals.filter { $0.status == .pending || $0.status == .stale }
    }

    private var pendingSiwaProposals: [SiwaGrantProposalRecord] {
        store.siwaProposals.filter { $0.status == .pending }
    }

    private var displayedProposals: [WorkProposal] {
        showResolvedProposals ? store.proposals : pendingOrStaleProposals
    }

    private var displayedSiwaProposals: [SiwaGrantProposalRecord] {
        showResolvedProposals ? store.siwaProposals : pendingSiwaProposals
    }

    private var postureObservationKey: PolicyDimensions {
        AgentHomeStore.liveDimensions(settings: settings, supervisor: supervisor)
    }

    var body: some View {
        Form {
            postureSection
            if let err = store.errorMessage ?? handoffError {
                Section {
                    HStack(alignment: .top, spacing: 8) {
                        Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange)
                        Text(verbatim: err).font(.callout).fixedSize(horizontal: false, vertical: true)
                        Spacer()
                        Button("Dismiss") { store.errorMessage = nil; handoffError = nil }.buttonStyle(.borderless).font(.caption)
                    }
                }
            } else if let notice = store.statusNotice {
                Section {
                    HStack(spacing: 8) {
                        Image(systemName: "checkmark.circle.fill").foregroundStyle(.green)
                        Text(verbatim: notice).font(.callout).fixedSize(horizontal: false, vertical: true)
                        Spacer()
                        Button("Dismiss") { store.statusNotice = nil }.buttonStyle(.borderless).font(.caption)
                    }
                }
            }
            proposalsSection
            packsSection
            jobsAndReceiptsSection
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .contentMargins(.top, 8, for: .scrollContent)
        .textSelection(.enabled)
        .task {
            await store.refresh(settings: settings, supervisor: supervisor)
            await openDeepLinkedProposalIfNeeded(allowRefresh: false)
        }
        .onChange(of: postureObservationKey) { _, _ in
            Task { await store.refresh(settings: settings, supervisor: supervisor) }
        }
        .onChange(of: selection.selectedAgentHomeProposalID) { _, next in
            guard let next, !next.isEmpty else { return }
            Task { await openDeepLinkedProposalIfNeeded(allowRefresh: true) }
        }
        .sheet(item: $activeSheet) { sheet in
            switch sheet {
            case .newPack:
                ContextPackEditorSheet(
                    existing: nil,
                    approvedFolders: settings.localContextOptions.approvedFolders
                ) { pack in
                    await store.upsertPack(pack, settings: settings, supervisor: supervisor)
                }
            case .editPack(let pack):
                ContextPackEditorSheet(
                    existing: pack,
                    approvedFolders: settings.localContextOptions.approvedFolders
                ) { updated in
                    await store.upsertPack(updated, settings: settings, supervisor: supervisor)
                }
            case .reviewProposal(let proposal):
                ProposalReviewSheet(
                    proposal: proposal,
                    store: store,
                    onApprove: { await store.approveStagedProposal(proposal, settings: settings, supervisor: supervisor) != nil },
                    onUpgradeLegacy: {
                        if let upgraded = await store.upgradeLegacyProposal(proposal, settings: settings, supervisor: supervisor) {
                            activeSheet = .reviewProposal(upgraded)
                        }
                    },
                    onDeny: { reason in await store.denyProposal(proposal, reason: reason, settings: settings, supervisor: supervisor) }
                )
            case .reviewSiwaProposal(let siwaProposal):
                SiwaProposalReviewSheet(
                    proposal: siwaProposal,
                    store: store,
                    onApprove: { await store.approveSiwaProposal(siwaProposal, settings: settings, supervisor: supervisor) != nil },
                    onDeny: { reason in await store.denySiwaProposal(siwaProposal, reason: reason, settings: settings, supervisor: supervisor) }
                )
            case .previewHandoff(let verified):
                VerifiedHandoffSheet(result: verified)
            }
        }
        .confirmationDialog(
            "Remove context pack \"\(deletingPack?.name ?? "")\"?",
            isPresented: Binding(get: { deletingPack != nil }, set: { if !$0 { deletingPack = nil } }),
            presenting: deletingPack
        ) { pack in
            Button("Remove Pack", role: .destructive) {
                Task { await store.deletePack(pack.projectId, name: pack.name, settings: settings, supervisor: supervisor) }
            }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("Cloak removes only this pack metadata. Your local workspace folders and files are never deleted.")
        }
    }

    private func openDeepLinkedProposalIfNeeded(allowRefresh: Bool) async {
        guard let target = selection.selectedAgentHomeProposalID, !target.isEmpty else { return }
        func tryOpen(_ id: String) -> Bool {
            if let match = store.proposals.first(where: { $0.proposalId.uuidString.caseInsensitiveCompare(id) == .orderedSame }) {
                activeSheet = .reviewProposal(match)
                selection.selectedAgentHomeProposalID = nil
                return true
            }
            if let siwaMatch = store.siwaProposals.first(where: { $0.proposalId.uuidString.caseInsensitiveCompare(id) == .orderedSame }) {
                activeSheet = .reviewSiwaProposal(siwaMatch)
                selection.selectedAgentHomeProposalID = nil
                return true
            }
            return false
        }
        if tryOpen(target) { return }
        if allowRefresh {
            await store.refresh(settings: settings, supervisor: supervisor)
            guard selection.selectedAgentHomeProposalID == target else { return }
            if tryOpen(target) { return }
        }
        selection.selectedAgentHomeProposalID = nil
        store.statusNotice = "That proposal is no longer waiting for approval."
    }

    private var postureSection: some View {
        Section {
            AdaptiveSplitRow(trailingWrap: .trailing) {
                VStack(alignment: .leading, spacing: 6) {
                    TMFlowLayout(spacing: 6) {
                        CalmStatusLabel(
                            store.livePolicy.map { "Policy epoch #\($0.policyEpoch)" } ?? "Syncing posture…",
                            .ready,
                            symbol: "checkmark.shield"
                        )
                        CalmStatusLabel(settings.effectiveSecurityProfile.title, settings.effectiveSecurityProfile == .localOnly ? .ready : .attention)
                        if settings.offlineSessionEnforced { CalmStatusLabel("Offline session", .blocked) }
                        if supervisor.phase == .running { CalmStatusLabel("Tor active", .ready) }
                        if settings.doorPaused { CalmStatusLabel("Apps paused", .blocked) }
                    }
                    if let hash = store.livePolicy?.postureHash, !hash.isEmpty {
                        let shown = hash.count > 26 ? "\(hash.prefix(15))…\(hash.suffix(8))" : hash
                        Text(verbatim: "Posture digest: \(shown)")
                            .font(.caption.monospaced())
                            .foregroundStyle(.secondary)
                            .help(hash)
                    }
                    Text("Hard-blocked for every agent: modify security posture, private financial info, and external publication.")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            } trailing: {
                HStack(spacing: 8) {
                    Button {
                        Clipboard.copy(mcpConfigSnippet)
                        copiedMCPSnippet = true
                        Task { try? await Task.sleep(for: .seconds(1.5)); copiedMCPSnippet = false }
                    } label: {
                        Label(copiedMCPSnippet ? "Copied MCP" : "Copy MCP", systemImage: copiedMCPSnippet ? "checkmark" : "doc.on.doc")
                    }
                    .controlSize(.small)
                    Button("Refresh") {
                        Task {
                            await store.refresh(settings: settings, supervisor: supervisor)
                            await UnifiedAgentProposalsStore.shared.refresh(settings: settings)
                        }
                    }
                    .controlSize(.small)
                    .disabled(store.loading)
                }
            }
        } header: {
            Text("Personal Agent Home")
        } footer: {
            Text("Any security posture change bumps PolicyEpoch automatically and marks rehearsed proposals stale before execution.")
        }
    }

    private var proposalsSection: some View {
        let totalPendingCount = pendingOrStaleProposals.count + pendingSiwaProposals.count
        let totalRecordedCount = store.proposals.count + store.siwaProposals.count
        return Section {
            if displayedProposals.isEmpty && displayedSiwaProposals.isEmpty {
                VStack(alignment: .leading, spacing: 4) {
                    Text(showResolvedProposals ? "No proposals recorded yet." : "No pending agent proposals.")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                    Text("Staged agent handoffs and CLI SIWA grant requests (cloak siwa grant) appear here for owner review and Touch ID approval.")
                        .font(.caption)
                        .foregroundStyle(.tertiary)
                }
                .padding(.vertical, 4)
            } else {
                ForEach(displayedSiwaProposals.prefix(30)) { sp in
                    let drifted = isSiwaDrifted(sp)
                    AdaptiveSplitRow(trailingWrap: .trailing) {
                        VStack(alignment: .leading, spacing: 4) {
                            TMFlowLayout(spacing: 6) {
                                Text(verbatim: "SIWA Grant · \(sp.agentName)")
                                    .font(.callout.weight(.semibold))
                                CalmStatusLabel(siwaStatusLabel(sp, drifted: drifted), siwaStatusTone(sp, drifted: drifted))
                                if sp.policyEpoch > 0 { CalmStatusLabel("Epoch #\(sp.policyEpoch)", .off) }
                            }
                            Text(verbatim: "Allow \(sp.allowedActions.joined(separator: ", ")) · up to \(sp.maxCalls) call\(sp.maxCalls == 1 ? "" : "s")\(sp.ttlMinutes.map { " · \($0)m TTL" } ?? "")")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                            if let label = sp.taskLabel, !label.isEmpty {
                                Text(verbatim: "Task: \(label)").font(.caption2).foregroundStyle(.tertiary)
                            }
                        }
                    } trailing: {
                        if sp.status == .pending {
                            Button("Review…") { activeSheet = .reviewSiwaProposal(sp) }
                                .buttonStyle(.cloakProminent)
                                .controlSize(.small)
                                .fixedSize()
                        } else if let gid = sp.approvedGrantId {
                            Text(verbatim: "Grant \(gid.uuidString.lowercased().prefix(8))…")
                                .font(.caption2.monospaced())
                                .foregroundStyle(.tertiary)
                        }
                    }
                    .padding(.vertical, 2)
                }
                ForEach(displayedProposals.prefix(30)) { prop in
                    let drifted = isDrifted(prop)
                    let expired = prop.expiresAt <= Date()
                    AdaptiveSplitRow(trailingWrap: .trailing) {
                        VStack(alignment: .leading, spacing: 4) {
                            TMFlowLayout(spacing: 6) {
                                Text(verbatim: prop.plainEnglishSummary)
                                    .font(.callout.weight(.semibold))
                                    .lineLimit(2)
                                    .fixedSize(horizontal: false, vertical: true)
                                CalmStatusLabel(statusLabel(prop, drifted: drifted, expired: expired), statusTone(prop, drifted: drifted, expired: expired))
                                CalmStatusLabel("Epoch #\(prop.policyEpoch)", .off)
                            }
                            Text(verbatim: prop.exactEffect)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                            if prop.redactedTermCount > 0 {
                                let n = prop.redactedTermCount
                                Text(verbatim: "\(n.formatted()) private project term \(n == 1 ? "mention" : "mentions") flagged for review")
                                    .font(.caption2.monospacedDigit())
                                    .foregroundStyle(.orange)
                            }
                        }
                    } trailing: {
                        if prop.status == .pending || prop.status == .stale {
                            Button("Review…") { activeSheet = .reviewProposal(prop) }
                                .buttonStyle(.cloakProminent)
                                .controlSize(.small)
                                .fixedSize()
                        } else {
                            Text(verbatim: prop.opId)
                                .font(.caption2.monospaced())
                                .foregroundStyle(.tertiary)
                        }
                    }
                    .padding(.vertical, 2)
                }
                if displayedProposals.count > 30 {
                    Text("Showing 30 of \(displayedProposals.count.formatted()) proposals.")
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
            }
        } header: {
            HStack(spacing: 8) {
                Text("Proposals Inbox")
                if totalPendingCount > 0 {
                    CalmStatusLabel(totalPendingCount.formatted(), .attention)
                        .monospacedDigit()
                        .fixedSize()
                }
                Spacer()
                if totalRecordedCount > totalPendingCount {
                    Toggle("Show resolved", isOn: $showResolvedProposals)
                        .toggleStyle(.checkbox)
                        .controlSize(.small)
                        .font(.caption)
                }
            }
        }
    }

    private var packsSection: some View {
        Section {
            if store.packs.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    Text("No Project Context Packs yet.")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                    Text("Create a pack to define approved folders, private terms, and a verified 0600 handoff channel between local agents.")
                        .font(.caption)
                        .foregroundStyle(.tertiary)
                }
                .padding(.vertical, 4)
            } else {
                ForEach(store.packs) { pack in
                    VStack(alignment: .leading, spacing: 8) {
                        AdaptiveSplitRow(trailingWrap: .trailing) {
                            VStack(alignment: .leading, spacing: 3) {
                                TMFlowLayout(spacing: 6) {
                                    Text(verbatim: pack.name).font(.callout.weight(.semibold))
                                    CalmStatusLabel("v\(pack.packVersion)", .off)
                                    CalmStatusLabel("\(pack.handoffArtifacts.count) handoff\(pack.handoffArtifacts.count == 1 ? "" : "s")", pack.handoffArtifacts.isEmpty ? .off : .ready)
                                    if !pack.privateTerms.isEmpty {
                                        CalmStatusLabel("\(pack.privateTerms.count) private term\(pack.privateTerms.count == 1 ? "" : "s")", .attention)
                                    }
                                }
                                Text(verbatim: "ID: \(pack.projectId.uuidString.lowercased())")
                                    .font(.caption2.monospaced())
                                    .foregroundStyle(.tertiary)
                                if !pack.localNotes.isEmpty {
                                    Text(verbatim: pack.localNotes)
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                        .lineLimit(2)
                                }
                                if !pack.approvedFolders.isEmpty {
                                    TMFlowLayout(spacing: 4) {
                                        ForEach(pack.approvedFolders, id: \.self) { folder in
                                            CalmStatusLabel(CloakByteFormat.folderLabel(for: folder, among: settings.localContextOptions.approvedFolders), .off, symbol: "folder")
                                        }
                                    }
                                }
                            }
                        } trailing: {
                            HStack(spacing: 6) {
                                Button("Edit") { activeSheet = .editPack(pack) }.controlSize(.small)
                                Button(role: .destructive) { deletingPack = pack } label: {
                                    Image(systemName: "trash")
                                }
                                .controlSize(.small)
                                .accessibilityLabel("Remove \(pack.name)")
                            }
                        }
                        if !pack.handoffArtifacts.isEmpty {
                            Divider()
                            VStack(alignment: .leading, spacing: 5) {
                                ForEach(pack.handoffArtifacts.prefix(5)) { art in
                                    AdaptiveSplitRow(trailingWrap: .trailing) {
                                        HStack(spacing: 8) {
                                            Image(systemName: "doc.text.magnifyingglass").font(.caption).foregroundStyle(.secondary)
                                            VStack(alignment: .leading, spacing: 1) {
                                                Text(verbatim: art.title)
                                                    .font(.caption.weight(.medium))
                                                    .lineLimit(1)
                                                    .truncationMode(.tail)
                                                    .tip(art.title)
                                                Text(verbatim: "\(art.fileName) · \(art.createdByPrincipal) · sha256:\(String(art.sha256.prefix(8)))…\(String(art.sha256.suffix(4)))")
                                                    .font(.caption2.monospaced())
                                                    .foregroundStyle(.tertiary)
                                                    .lineLimit(1)
                                                    .truncationMode(.middle)
                                                    .tip("\(art.fileName) · sha256:\(art.sha256)")
                                            }
                                        }
                                    } trailing: {
                                        Button("Verify & Read") {
                                            Task { await openVerifiedHandoff(projectId: pack.projectId, artifactId: art.artifactId) }
                                        }
                                        .controlSize(.mini)
                                        .fixedSize()
                                    }
                                }
                                if pack.handoffArtifacts.count > 5 {
                                    Text("Showing 5 of \(pack.handoffArtifacts.count.formatted()) handoffs.")
                                        .font(.caption2.monospacedDigit())
                                        .foregroundStyle(.tertiary)
                                }
                            }
                        }
                    }
                    .padding(.vertical, 4)
                }
            }
        } header: {
            HStack {
                Text("Project Context Packs")
                Spacer()
                Button("New Pack…") { activeSheet = .newPack }
                    .buttonStyle(.cloakProminent)
                    .controlSize(.small)
            }
        }
    }

    private var jobsAndReceiptsSection: some View {
        Section {
            if store.jobs.isEmpty && store.receipts.isEmpty {
                Text("Durable jobs and Ed25519-signed execution receipts appear here after an approved action completes.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            } else {
                ForEach(store.jobs.prefix(10)) { job in
                    AdaptiveSplitRow(trailingWrap: .trailing) {
                        VStack(alignment: .leading, spacing: 2) {
                            TMFlowLayout(spacing: 6) {
                                Text(verbatim: job.opId).font(.caption.weight(.semibold).monospaced())
                                CalmStatusLabel(jobStateLabel(job.state), jobStateTone(job.state))
                            }
                            if let reason = job.stopUnconfirmedReason, !reason.isEmpty {
                                Text(verbatim: reason).font(.caption2).foregroundStyle(.orange)
                            }
                            Text(verbatim: "Updated \(job.updatedAt.formatted(date: .abbreviated, time: .shortened))")
                                .font(.caption2)
                                .foregroundStyle(.tertiary)
                        }
                    } trailing: {
                        let jobBusy = store.busyJobIDs.contains(job.jobId)
                        HStack(spacing: 6) {
                            if (job.state == .reconciling || job.state == .partialCompleted), job.opId == "cloak_pack_save_handoff", job.proposalId != nil {
                                Button(jobBusy ? "Recovering…" : "Recover Commit") {
                                    Task { _ = await store.recoverHandoffJob(job, settings: settings, supervisor: supervisor) }
                                }
                                .buttonStyle(.cloakProminent)
                                .controlSize(.mini)
                                .disabled(jobBusy)
                            }
                            if job.state == .running || job.state == .reconciling || job.state == .queued || job.state == .suspendedOnSleep {
                                Button("Request Stop") {
                                    Task { await store.requestStop(jobId: job.jobId, settings: settings, supervisor: supervisor) }
                                }
                                .controlSize(.mini)
                                .disabled(jobBusy)
                            } else if job.state == .stopRequested || job.state == .stopUnconfirmed {
                                Button("Confirm Stopped") {
                                    Task { await store.confirmStop(jobId: job.jobId, settings: settings, supervisor: supervisor) }
                                }
                                .controlSize(.mini)
                                .disabled(jobBusy)
                            }
                        }
                    }
                }
                if store.jobs.count > 10 {
                    Text("Showing 10 of \(store.jobs.count.formatted()) jobs.")
                        .font(.caption2.monospacedDigit())
                        .foregroundStyle(.tertiary)
                }
                if !store.receipts.isEmpty {
                    ForEach(store.receipts.prefix(10)) { entry in
                        HStack(spacing: 8) {
                            CalmStatusLabel(entry.verified ? "Ed25519 verified" : "Invalid signature", entry.verified ? .ready : .blocked, symbol: entry.verified ? "checkmark.seal" : "xmark.seal")
                                .fixedSize()
                            VStack(alignment: .leading, spacing: 1) {
                                Text(verbatim: entry.receipt.payload.opId).font(.caption.weight(.medium).monospaced()).lineLimit(1).truncationMode(.middle)
                                let keyShort = entry.receipt.signerKeyId.count > 16
                                    ? "\(entry.receipt.signerKeyId.prefix(8))…\(entry.receipt.signerKeyId.suffix(6))"
                                    : entry.receipt.signerKeyId
                                Text(verbatim: "Epoch #\(entry.receipt.payload.policyEpoch) · key \(keyShort) · \(entry.receipt.payload.recordedAt.formatted(date: .abbreviated, time: .shortened))")
                                    .font(.caption2.monospacedDigit())
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                                    .help(entry.receipt.signerKeyId)
                            }
                            Spacer()
                        }
                    }
                    if store.receipts.count > 10 {
                        Text("Showing 10 of \(store.receipts.count.formatted()) receipts.")
                            .font(.caption2.monospacedDigit())
                            .foregroundStyle(.tertiary)
                    }
                }
            }
        } header: {
            Text("Durable Jobs & Signed Receipts")
        }
    }

    private func openVerifiedHandoff(projectId: UUID, artifactId: UUID) async {
        do {
            let verified = try await PersonalAgentHomeClient.readVerifiedHandoff(
                dataDir: Launch.layout.support.path,
                projectId: projectId,
                artifactId: artifactId
            )
            handoffError = nil
            activeSheet = .previewHandoff(verified)
        } catch {
            handoffError = "Read verification failed: \(error.localizedDescription)"
        }
    }

    private func isDrifted(_ prop: WorkProposal) -> Bool {
        guard let live = store.livePolicy else { return false }
        return prop.policyEpoch != live.policyEpoch || prop.postureHash != live.postureHash
    }

    private func isSiwaDrifted(_ prop: SiwaGrantProposalRecord) -> Bool {
        if prop.policyEpoch == 0 { return true }
        guard let live = store.livePolicy else { return false }
        return prop.policyEpoch != live.policyEpoch
    }

    private func siwaStatusLabel(_ prop: SiwaGrantProposalRecord, drifted: Bool) -> String {
        switch prop.status {
        case .pending: drifted ? "Stale (posture drifted)" : "Needs Touch ID"
        case .approved: "Approved"
        case .denied: "Denied"
        }
    }

    private func siwaStatusTone(_ prop: SiwaGrantProposalRecord, drifted: Bool) -> Tone {
        switch prop.status {
        case .pending: drifted ? .blocked : .attention
        case .approved: .ready
        case .denied: .off
        }
    }

    private func statusLabel(_ prop: WorkProposal, drifted: Bool, expired: Bool) -> String {
        switch prop.status {
        case .pending:
            if prop.isLegacyPreV3Proposal { return "Needs re-rehearsal (pre-V3)" }
            if expired { return "Expired" }
            if drifted { return "Stale (posture drifted)" }
            return "Needs approval"
        case .stale: return "Stale"
        case .approved: return "Approved"
        case .rejected: return "Denied"
        case .expired: return "Expired"
        }
    }

    private func statusTone(_ prop: WorkProposal, drifted: Bool, expired: Bool) -> Tone {
        switch prop.status {
        case .pending: (prop.isLegacyPreV3Proposal || expired || drifted) ? .blocked : .attention
        case .approved: .ready
        case .stale, .expired: .blocked
        case .rejected: .off
        }
    }

    private func jobStateLabel(_ state: JobState) -> String {
        switch state {
        case .drafted: "Drafted"
        case .rehearsing: "Rehearsing"
        case .awaitingApproval: "Awaiting approval"
        case .queued: "Queued"
        case .running: "Running"
        case .suspendedOnSleep: "Suspended"
        case .reconciling: "Reconciling"
        case .stopRequested: "Stop requested"
        case .stopUnconfirmed: "Stop unconfirmed"
        case .stopped: "Stopped"
        case .completed: "Completed"
        case .partialCompleted: "Partially completed"
        case .failed: "Failed"
        case .cancelled: "Cancelled"
        }
    }

    private func jobStateTone(_ state: JobState) -> Tone {
        switch state {
        case .completed: .ready
        case .rehearsing, .running, .queued, .reconciling, .stopRequested, .awaitingApproval, .partialCompleted: .attention
        case .stopUnconfirmed, .failed: .blocked
        case .drafted, .suspendedOnSleep, .stopped, .cancelled: .off
        }
    }

    private var mcpConfigSnippet: String {
        "{\n  \"mcpServers\": {\n    \"cloak-context\": {\n      \"type\": \"http\",\n      \"url\": \"\(door.contextMCPURL)\",\n      \"headers\": {\n        \"Authorization\": \"Bearer <YOUR_CLOAK_APP_KEY>\"\n      }\n    }\n  }\n}"
    }
}

private struct ProposalReviewSheet: View {
    let proposal: WorkProposal
    let store: AgentHomeStore
    let onApprove: () async -> Bool
    let onUpgradeLegacy: () async -> Void
    let onDeny: (String?) async -> Bool

    @Environment(\.dismiss) private var dismiss
    @State private var preview: StagedHandoffPreview?
    @State private var loadError: String?
    @State private var loading = true
    @State private var busy = false
    @State private var denyReason = ""

    private var livePolicy: PolicySnapshot? { store.livePolicy }
    private var drifted: Bool {
        guard let live = livePolicy else { return false }
        return proposal.policyEpoch != live.policyEpoch || proposal.postureHash != live.postureHash
    }
    private var expired: Bool { proposal.expiresAt <= Date() }
    private var canApprove: Bool {
        proposal.status == .pending
            && !proposal.isLegacyPreV3Proposal
            && !drifted
            && !expired
            && preview?.verified == true
            && !busy
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text("Review Handoff Proposal").font(.title3.weight(.semibold))
                Spacer()
                CalmStatusLabel("Rehearsed Epoch #\(proposal.policyEpoch)", .off)
                if let live = livePolicy {
                    CalmStatusLabel("Live Epoch #\(live.policyEpoch)", drifted ? .blocked : .ready)
                }
            }
            Text(verbatim: proposal.plainEnglishSummary).font(.callout)
            Text(verbatim: proposal.exactEffect).font(.caption).foregroundStyle(.secondary)
            if proposal.isLegacyPreV3Proposal {
                HStack(spacing: 6) {
                    Image(systemName: "arrow.triangle.2.circlepath.circle.fill").foregroundStyle(.orange)
                    Text("This draft predates exact-effect ApprovalBindingV3. Your draft content below is preserved — re-rehearse it under the current security posture to approve with Touch ID.")
                        .font(.caption)
                }
            } else if drifted {
                HStack(spacing: 6) {
                    Image(systemName: "exclamationmark.shield.fill").foregroundStyle(.orange)
                    Text("Security posture changed after this handoff was rehearsed. Approval is blocked until the agent rehearses again.")
                        .font(.caption)
                }
            } else if expired {
                HStack(spacing: 6) {
                    Image(systemName: "clock.badge.exclamationmark").foregroundStyle(.orange)
                    Text("This proposal expired before approval. Ask the agent to rehearse a fresh handoff.").font(.caption)
                }
            }

            if loading {
                ProgressView("Verifying staged handoff SHA-256 and scanning for secrets…")
                    .frame(maxWidth: .infinity, minHeight: 160)
            } else if let err = loadError {
                VStack(alignment: .leading, spacing: 6) {
                    Label("Staged draft failed integrity verification", systemImage: "xmark.shield.fill")
                        .font(.callout.weight(.semibold))
                        .foregroundStyle(.red)
                    Text(verbatim: err).font(.caption).foregroundStyle(.secondary)
                }
                .padding(12)
                .frame(maxWidth: .infinity, alignment: .leading)
                .cloakSurfaceCard(cornerRadius: 8)
            } else if let preview {
                VStack(alignment: .leading, spacing: 6) {
                    HStack(spacing: 8) {
                        CalmStatusLabel("SHA-256 verified", .ready, symbol: "checkmark.seal")
                        CalmStatusLabel("0 secrets", .ready)
                        if proposal.redactedTermCount > 0 {
                            let hits = proposal.redactedTermCount
                            CalmStatusLabel("\(hits.formatted()) private term \(hits == 1 ? "hit" : "hits")", .attention)
                                .monospacedDigit()
                                .fixedSize()
                        }
                        Spacer()
                        Text(verbatim: "By \(preview.proposer.label)").font(.caption2).foregroundStyle(.secondary)
                    }
                    ScrollView {
                        Text(verbatim: preview.content)
                            .font(.system(.caption, design: .monospaced))
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .textSelection(.enabled)
                    }
                    .padding(10)
                    .frame(minHeight: 180, maxHeight: 280)
                    .background(Color(nsColor: .textBackgroundColor), in: RoundedRectangle(cornerRadius: 8))
                    .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(.separator))
                }
            }

            TextField("Optional denial note", text: $denyReason)
                .textFieldStyle(.roundedBorder)

            HStack {
                Button("Close") { dismiss() }.keyboardShortcut(.cancelAction)
                Spacer()
                Button(drifted || expired || proposal.status == .stale ? "Dismiss" : "Deny", role: .destructive) {
                    busy = true
                    Task {
                        let ok = await onDeny(denyReason)
                        busy = false
                        if ok { dismiss() }
                    }
                }
                .disabled(busy)
                if proposal.isLegacyPreV3Proposal, proposal.status == .pending, preview?.verified == true {
                    Button("Re-rehearse for Approval") {
                        busy = true
                        Task {
                            await onUpgradeLegacy()
                            busy = false
                        }
                    }
                    .buttonStyle(.cloakProminent)
                    .disabled(busy)
                } else {
                    Button("Approve with Touch ID") {
                        busy = true
                        Task {
                            let ok = await onApprove()
                            busy = false
                            if ok { dismiss() }
                        }
                    }
                    .buttonStyle(.cloakProminent)
                    .disabled(!canApprove)
                }
            }
        }
        .padding(20)
        .frame(width: 580)
        .task(id: proposal.proposalId) {
            preview = nil
            loadError = nil
            loading = true
            do {
                let loaded = try await PersonalAgentHomeClient.inspectStagedHandoff(
                    dataDir: Launch.layout.support.path,
                    proposalId: proposal.proposalId
                )
                guard !Task.isCancelled else { return }
                preview = loaded
            } catch {
                guard !Task.isCancelled else { return }
                loadError = error.localizedDescription
            }
            if !Task.isCancelled { loading = false }
        }
    }
}

private struct ContextPackEditorSheet: View {
    let existing: ProjectContextPack?
    let approvedFolders: [String]
    let onSave: (ProjectContextPack) async -> Bool

    @Environment(\.dismiss) private var dismiss
    @State private var name: String
    @State private var selectedFolders: Set<String>
    @State private var privateTermsText: String
    @State private var localNotes: String
    @State private var saving = false

    init(existing: ProjectContextPack?, approvedFolders: [String], onSave: @escaping (ProjectContextPack) async -> Bool) {
        self.existing = existing
        self.approvedFolders = approvedFolders
        self.onSave = onSave
        _name = State(initialValue: existing?.name ?? "")
        _selectedFolders = State(initialValue: Set(existing?.approvedFolders ?? []))
        _privateTermsText = State(initialValue: existing?.privateTerms.joined(separator: ", ") ?? "")
        _localNotes = State(initialValue: existing?.localNotes ?? "")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(existing == nil ? "New Project Context Pack" : "Edit Project Context Pack")
                .font(.title3.weight(.semibold))
            TextField("Pack name (e.g. Regents API Review)", text: $name)
                .textFieldStyle(.roundedBorder)
            TextField("Private terms (comma-separated, flagged on handoffs)", text: $privateTermsText)
                .textFieldStyle(.roundedBorder)
            VStack(alignment: .leading, spacing: 4) {
                Text("Local notes shared with authorized agents").font(.caption).foregroundStyle(.secondary)
                TextEditor(text: $localNotes)
                    .font(.callout)
                    .frame(height: 84)
                    .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(.separator))
            }
            if !approvedFolders.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Scoped workspace folders (subset of Cloak approved folders)").font(.caption).foregroundStyle(.secondary)
                    ForEach(approvedFolders, id: \.self) { folder in
                        Toggle(isOn: Binding(
                            get: { selectedFolders.contains(folder) },
                            set: { on in if on { selectedFolders.insert(folder) } else { selectedFolders.remove(folder) } }
                        )) {
                            Text(verbatim: CloakByteFormat.folderLabel(for: folder, among: approvedFolders)).font(.callout)
                        }
                        .toggleStyle(.checkbox)
                    }
                }
            }
            HStack {
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Spacer()
                Button(existing == nil ? "Create Pack" : "Save Changes") {
                    saving = true
                    let terms = privateTermsText
                        .split(separator: ",")
                        .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
                        .filter { !$0.isEmpty }
                    let keptOutput = existing?.outputFolder.flatMap { selectedFolders.contains($0) ? $0 : nil }
                    let pack = ProjectContextPack(
                        projectId: existing?.projectId ?? UUID(),
                        name: name.trimmingCharacters(in: .whitespacesAndNewlines),
                        approvedFolders: Array(selectedFolders).sorted(),
                        outputFolder: keptOutput,
                        privateTerms: terms,
                        localNotes: localNotes.trimmingCharacters(in: .whitespacesAndNewlines)
                    )
                    Task {
                        let ok = await onSave(pack)
                        saving = false
                        if ok { dismiss() }
                    }
                }
                .buttonStyle(.cloakProminent)
                .disabled(saving || name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
        }
        .padding(20)
        .frame(width: 500)
    }
}

private struct VerifiedHandoffSheet: View {
    let result: VerifiedHandoffReadResult
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text(verbatim: result.artifact.title).font(.title3.weight(.semibold))
                Spacer()
                CalmStatusLabel("SHA-256 verified", .ready, symbol: "checkmark.seal")
            }
            Text(verbatim: "\(result.artifact.fileName) · \(result.artifact.bytes) bytes · sha256:\(result.verifiedSha256)")
                .font(.caption2.monospaced())
                .foregroundStyle(.secondary)
            ScrollView {
                Text(verbatim: result.content)
                    .font(.system(.caption, design: .monospaced))
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .textSelection(.enabled)
            }
            .padding(10)
            .frame(minHeight: 220, maxHeight: 360)
            .background(Color(nsColor: .textBackgroundColor), in: RoundedRectangle(cornerRadius: 8))
            .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(.separator))
            HStack {
                Button("Copy Content") { Clipboard.copy(result.content) }
                Spacer()
                Button("Done") { dismiss() }.keyboardShortcut(.cancelAction)
            }
        }
        .padding(20)
        .frame(width: 580)
    }
}

private struct SiwaProposalReviewSheet: View {
    let proposal: SiwaGrantProposalRecord
    let store: AgentHomeStore
    let onApprove: () async -> Bool
    let onDeny: (String?) async -> Bool

    @Environment(\.dismiss) private var dismiss
    @State private var busy = false
    @State private var denyReason = ""

    private var livePolicy: PolicySnapshot? { store.livePolicy }
    private var drifted: Bool {
        if proposal.policyEpoch == 0 { return true }
        guard let live = livePolicy else { return false }
        return proposal.policyEpoch != live.policyEpoch
    }

    private var canApprove: Bool {
        proposal.status == .pending && !drifted && !busy
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text("Review SIWA Grant Proposal").font(.title3.weight(.semibold))
                Spacer()
                CalmStatusLabel(proposal.policyEpoch > 0 ? "Staged Epoch #\(proposal.policyEpoch)" : "Missing Epoch", proposal.policyEpoch > 0 ? .off : .blocked)
                if let live = livePolicy {
                    CalmStatusLabel("Live Epoch #\(live.policyEpoch)", drifted ? .blocked : .ready)
                }
            }
            Text(verbatim: "Agent: \(proposal.agentName) (\(proposal.agentId.uuidString.lowercased().prefix(8))…)")
                .font(.callout.weight(.medium))
            VStack(alignment: .leading, spacing: 6) {
                Text(verbatim: "Typed actions: \(proposal.allowedActions.joined(separator: ", "))").font(.caption)
                Text(verbatim: "Allowed origins: \(proposal.allowedOrigins.joined(separator: ", "))").font(.caption)
                Text(verbatim: "Call limit: \(proposal.maxCalls) · Lifetime: \(proposal.ttlMinutes.map { "\($0) min" } ?? "Until revoked") · Audience: \(proposal.serviceAudience)")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                if let label = proposal.taskLabel, !label.isEmpty {
                    Text(verbatim: "Task note: \(label)").font(.caption).foregroundStyle(.secondary)
                }
                Text(verbatim: "JCS digest: \(String(proposal.proposalHash.prefix(28)))…")
                    .font(.caption2.monospaced())
                    .foregroundStyle(.tertiary)
            }
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .cloakSurfaceCard(cornerRadius: 8)
            if drifted {
                HStack(spacing: 6) {
                    Image(systemName: "exclamationmark.shield.fill").foregroundStyle(.orange)
                    Text(proposal.policyEpoch == 0
                         ? "This grant proposal predates PolicyEpoch tracking. Approval is blocked until you run cloak siwa grant again."
                         : "Security posture changed after this grant was proposed. Approval is blocked until you run cloak siwa grant again to re-stage.")
                        .font(.caption)
                }
            }
            TextField("Optional denial note", text: $denyReason)
                .textFieldStyle(.roundedBorder)
            HStack {
                Button("Close") { dismiss() }.keyboardShortcut(.cancelAction)
                Spacer()
                Button(drifted ? "Dismiss" : "Deny", role: .destructive) {
                    busy = true
                    Task {
                        let ok = await onDeny(denyReason)
                        busy = false
                        if ok { dismiss() }
                    }
                }
                .disabled(busy)
                Button("Approve with Touch ID") {
                    busy = true
                    Task {
                        let ok = await onApprove()
                        busy = false
                        if ok { dismiss() }
                    }
                }
                .buttonStyle(.cloakProminent)
                .disabled(!canApprove)
            }
        }
        .padding(20)
        .frame(width: 560)
    }
}
