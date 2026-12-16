import { useCallback, useEffect, useRef, useState } from "react";
import { CheckCircle2, FileCheck2, FolderOpen, KeyRound, Plus, RefreshCw, ShieldCheck, Square, Trash2 } from "lucide-react";
import {
  formatMicroUsd, formatRelativeTime,
  type AgentHomeContextPackDto, type AgentHomeDurableJobDto, type AgentHomePendingItemDto, type AgentHomePendingSnapshotDto,
  type AgentHomePolicySnapshotDto, type AgentHomeProposalDto, type AgentHomeStagedDraftDto, type AgentHomeVerifiedHandoffDto,
  type AgentHomeVerifiedReceiptDto, type AppStateSnapshot, type SiwaGrantProposalDto,
} from "../types/cloak";
import {
  canRecoverHandoffJob, formatAgentHomeProfile, formatJobState, formatProposalStatus, formatSiwaActionName,
  isHandoffProposalStale, isLegacyPreV3Handoff, isSiwaProposalStale, jobActionKind, ownerAuthLabel, parseMultilineList,
} from "../lib/agentHome";
import { errText, shortMiddle } from "../lib/format";
import { useKeyedAsync } from "../lib/hooks";
import { cloakIpc } from "../lib/ipc";
import { ConfirmModal, Modal } from "../components/Controls";
import { AlertBanner, CopyButton, FormRow, MetricStrip, SectionCard, SubtlePanel } from "../components/primitives";

export function AgentHomeView({
  state,
  onOpenTaskmarket,
  onOpenVisa,
  onAnnounce,
}: {
  state: AppStateSnapshot;
  onOpenTaskmarket?: () => void;
  onOpenVisa?: () => void;
  onAnnounce: (msg: string) => void;
}) {
  const [policy, setPolicy] = useState<AgentHomePolicySnapshotDto | null>(null);
  const [packs, setPacks] = useState<AgentHomeContextPackDto[]>([]);
  const [proposals, setProposals] = useState<AgentHomeProposalDto[]>([]);
  const [siwaProposals, setSiwaProposals] = useState<SiwaGrantProposalDto[]>([]);
  const [pendingSnapshot, setPendingSnapshot] = useState<AgentHomePendingSnapshotDto | null>(null);
  const [jobs, setJobs] = useState<AgentHomeDurableJobDto[]>([]);
  const [receipts, setReceipts] = useState<AgentHomeVerifiedReceiptDto[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const [draftPreview, setDraftPreview] = useState<AgentHomeStagedDraftDto | null>(null);
  const [verifiedHandoff, setVerifiedHandoff] = useState<AgentHomeVerifiedHandoffDto | null>(null);
  const [denyTarget, setDenyTarget] = useState<{ kind: "handoff" | "siwa"; id: string; title: string } | null>(null);
  const [denyReason, setDenyReason] = useState("");
  const [deletePack, setDeletePack] = useState<AgentHomeContextPackDto | null>(null);
  const [packModalOpen, setPackModalOpen] = useState(false);
  const [packForm, setPackForm] = useState({ name: "", folders: "", outputFolder: "", privateTerms: "", notes: "" });

  const refreshSeq = useRef(0);
  const act = useKeyedAsync();
  const authName = ownerAuthLabel(state.platform);

  const refresh = useCallback(async () => {
    const seq = ++refreshSeq.current;
    setLoading(true);
    try {
      const [pol, pk, pr, sp, pend, jb, rc] = await Promise.all([
        cloakIpc.agentHomeAction<AgentHomePolicySnapshotDto>("policy_snapshot"),
        cloakIpc.agentHomeAction<AgentHomeContextPackDto[]>("pack_list"),
        cloakIpc.agentHomeAction<AgentHomeProposalDto[]>("proposal_list"),
        cloakIpc.agentHomeAction<SiwaGrantProposalDto[]>("siwa_grant_proposals"),
        cloakIpc.agentHomeAction<AgentHomePendingSnapshotDto>("pending_proposals"),
        cloakIpc.agentHomeAction<AgentHomeDurableJobDto[]>("job_list"),
        cloakIpc.agentHomeAction<AgentHomeVerifiedReceiptDto[]>("receipt_list", { limit: 40 }),
      ]);
      if (refreshSeq.current !== seq) return;
      setPolicy(pol);
      setPacks(pk);
      setProposals(pr);
      setSiwaProposals(sp);
      setPendingSnapshot(pend);
      setJobs(jb);
      setReceipts(rc);
      setError(null);
    } catch (err) {
      if (refreshSeq.current === seq) setError(errText(err));
    } finally {
      if (refreshSeq.current === seq) setLoading(false);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh, state.securityProfile, state.offlineSessionEnforced, state.doorPaused, state.firewallLevel]);

  const pendingHandoffs = proposals.filter((p) => p.status === "pending");
  const resolvedHandoffs = proposals.filter((p) => p.status !== "pending");
  const pendingSiwa = siwaProposals.filter((p) => p.status === "pending");
  const resolvedSiwa = siwaProposals.filter((p) => p.status !== "pending");
  const crossDomainItems: AgentHomePendingItemDto[] = (pendingSnapshot?.items ?? []).filter(
    (item) => item.domainId !== "agent_home" && item.domainId !== "siwa",
  );
  const totalPending = pendingHandoffs.length + pendingSiwa.length + crossDomainItems.length;
  const verifiedReceiptCount = receipts.filter((r) => r.verified).length;

  const handlePreviewDraft = (proposalId: string) =>
    void act.run(`draft:${proposalId}`, async () => {
      try {
        const preview = await cloakIpc.agentHomeAction<AgentHomeStagedDraftDto>("proposal_draft", { proposalId });
        setDraftPreview(preview);
        setError(null);
      } catch (err) {
        setError(errText(err));
      }
    });

  const handleApproveHandoff = (proposal: AgentHomeProposalDto) =>
    void act.run(`approve:${proposal.proposalId}`, async () => {
      try {
        await cloakIpc.agentHomeAction("proposal_approve_handoff", {
          proposalId: proposal.proposalId,
          expectedProposalHash: proposal.proposalHash,
          expectedPolicyEpoch: proposal.policyEpoch,
        });
        setDraftPreview(null);
        setError(null);
        onAnnounce("Approved and saved verified handoff with Ed25519 receipt.");
        await refresh();
      } catch (err) {
        setError(errText(err));
        await refresh();
      }
    });

  const handleUpgradeLegacyProposal = (proposal: AgentHomeProposalDto) =>
    void act.run(`upgrade:${proposal.proposalId}`, async () => {
      try {
        await cloakIpc.agentHomeAction("proposal_upgrade_legacy", { proposalId: proposal.proposalId });
        setDraftPreview(null);
        setError(null);
        onAnnounce("Re-rehearsed draft under the current privacy settings. Review and approve it.");
        await refresh();
      } catch (err) {
        setError(errText(err));
        await refresh();
      }
    });

  const handleRecoverHandoffJob = (job: AgentHomeDurableJobDto) => {
    if (!job.proposalId || !policy || policy.policyEpoch <= 0) return;
    const expectedPolicyEpoch = policy.policyEpoch;
    void act.run(`recover:${job.jobId}`, async () => {
      try {
        await cloakIpc.agentHomeAction("handoff_recover", {
          proposalId: job.proposalId,
          expectedPolicyEpoch,
        });
        setError(null);
        onAnnounce("Recovered verified handoff and Ed25519 receipt.");
        await refresh();
      } catch (err) {
        setError(errText(err));
        await refresh();
      }
    });
  };

  const handleApproveSiwa = (proposal: SiwaGrantProposalDto) =>
    void act.run(`siwa-approve:${proposal.proposalId}`, async () => {
      try {
        if (!proposal.policyEpoch || proposal.policyEpoch <= 0) {
          setError("This SIWA grant request is missing a valid PolicyEpoch. Run cloak siwa grant again.");
          return;
        }
        await cloakIpc.agentHomeAction("siwa_grant_approve", {
          proposalId: proposal.proposalId,
          expectedProposalHash: proposal.proposalHash,
          expectedPolicyEpoch: proposal.policyEpoch,
        });
        setError(null);
        onAnnounce(`Approved SIWA access grant for ${proposal.agentName}.`);
        await refresh();
      } catch (err) {
        setError(errText(err));
        await refresh();
      }
    });

  const handleConfirmDeny = () => {
    if (!denyTarget) return;
    const target = denyTarget;
    const trimmed = denyReason.trim() || null;
    void act.run(`deny:${target.id}`, async () => {
      try {
        await cloakIpc.agentHomeAction(
          target.kind === "siwa" ? "siwa_grant_deny" : "proposal_deny",
          { proposalId: target.id, reason: trimmed },
        );
        setDenyTarget(null);
        setDenyReason("");
        setError(null);
        onAnnounce(target.kind === "siwa" ? "Denied SIWA grant proposal." : "Dismissed proposal.");
        await refresh();
      } catch (err) {
        setError(errText(err));
      }
    });
  };

  const handleSavePack = () => {
    const cleanName = packForm.name.trim();
    if (!cleanName) return;
    void act.run("pack-save", async () => {
      try {
        const projectId = typeof crypto !== "undefined" && "randomUUID" in crypto
          ? crypto.randomUUID()
          : `00000000-0000-4000-8000-${Date.now().toString(16).padStart(12, "0")}`;
        await cloakIpc.agentHomeAction("pack_upsert", {
          pack: {
            projectId,
            name: cleanName,
            approvedFolders: parseMultilineList(packForm.folders),
            outputFolder: packForm.outputFolder.trim() || null,
            privateTerms: parseMultilineList(packForm.privateTerms),
            localNotes: packForm.notes.trim(),
            allowedProviders: [],
            handoffArtifacts: [],
            updatedAt: new Date().toISOString(),
          },
        });
        setPackModalOpen(false);
        setPackForm({ name: "", folders: "", outputFolder: "", privateTerms: "", notes: "" });
        setError(null);
        onAnnounce(`Saved context pack "${cleanName}".`);
        await refresh();
      } catch (err) {
        setError(errText(err));
      }
    });
  };

  const handleInspectHandoff = (projectId: string, artifactId: string) =>
    void act.run(`handoff:${artifactId}`, async () => {
      try {
        const res = await cloakIpc.agentHomeAction<AgentHomeVerifiedHandoffDto>("handoff_read_verified", { projectId, artifactId });
        setVerifiedHandoff(res);
        setError(null);
      } catch (err) {
        setError(errText(err));
      }
    });

  const handleJobAction = (job: AgentHomeDurableJobDto, kind: "stop" | "confirmStop") =>
    void act.run(`job:${job.jobId}`, async () => {
      try {
        await cloakIpc.agentHomeAction(kind === "stop" ? "job_request_stop" : "job_confirm_stop", { jobId: job.jobId });
        setError(null);
        onAnnounce(kind === "stop" ? "Stop requested for job." : "Confirmed job stopped.");
        await refresh();
      } catch (err) {
        setError(errText(err));
      }
    });

  return (
    <div className="space-y-4 select-text" data-testid="cloak.agentHome.view">
      {error && <AlertBanner tone="err" role="alert">{error}</AlertBanner>}

      <SectionCard
        headingId="agent-home-posture"
        title="Personal Agent Home"
        subtitle="Review staged agent work, verify privacy posture, and approve sensitive actions with OS verification."
        icon={<ShieldCheck aria-hidden="true" className="h-4 w-4 text-ok" />}
        actions={
          <button
            type="button"
            disabled={loading}
            onClick={() => void refresh()}
            className="cloak-btn-secondary inline-flex items-center gap-1.5"
            data-testid="cloak.agentHome.refresh"
          >
            <RefreshCw aria-hidden="true" className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />
            {loading ? "Refreshing…" : "Refresh"}
          </button>
        }
      >
        <MetricStrip
          items={[
            { label: "Policy Epoch", value: policy ? `#${policy.policyEpoch}` : "—", sub: formatAgentHomeProfile(policy), mono: true },
            { label: "Proposals", value: totalPending, sub: totalPending === 0 ? "Nothing waiting" : "Waiting for review", tone: totalPending > 0 ? "warn" : "ok" },
            { label: "Context Packs", value: packs.length, sub: "Approved folders" },
            { label: "Receipts", value: `${verifiedReceiptCount}/${receipts.length}`, sub: "Ed25519 verified", tone: verifiedReceiptCount === receipts.length ? "ok" : "warn" },
          ]}
        />
        <div className="flex flex-wrap items-center justify-between gap-2 text-[11.5px] text-sec">
          <span>Changing your privacy mode increments Policy Epoch automatically and marks older proposals stale before anything runs.</span>
          {policy?.postureHash && (
            <span className="inline-flex items-center gap-1.5 font-mono-cloak text-[11px] text-muted">
              <span title={policy.postureHash}>{shortMiddle(policy.postureHash, 14, 8)}</span>
              <CopyButton value={policy.postureHash} label="Copy hash" size="xs" onAnnounce={onAnnounce} />
            </span>
          )}
        </div>
      </SectionCard>

      <SectionCard
        headingId="agent-home-proposals"
        title="Proposals Inbox"
        subtitle={`Approving a proposal verifies its exact digest against the live Policy Epoch and asks for ${authName}.`}
      >
        {totalPending === 0 ? (
          <p className="text-[12.5px] text-sec">No proposals waiting for review. When a connected agent stages a handoff, Taskmarket action, or SIWA grant request, it appears here.</p>
        ) : (
          <div className="space-y-2.5">
            {pendingHandoffs.map((prop) => {
              const staleMsg = isHandoffProposalStale(prop, policy);
              const isLegacy = isLegacyPreV3Handoff(prop);
              const approving = act.isBusy(`approve:${prop.proposalId}`);
              const upgrading = act.isBusy(`upgrade:${prop.proposalId}`);
              return (
                <SubtlePanel key={prop.proposalId} className="space-y-2">
                  <div className="flex flex-wrap items-start justify-between gap-2">
                    <div className="min-w-0 flex-1 space-y-0.5">
                      <p className="text-[13px] font-semibold">{prop.plainEnglishSummary}</p>
                      <p className="text-[12px] text-sec">{prop.exactEffect}</p>
                      <p className="text-[11px] text-muted font-mono-cloak">
                        Epoch #{prop.policyEpoch} · {shortMiddle(prop.proposalHash, 14, 8)} · Destination: {prop.destinationLabel}
                        {prop.secretCount > 0 ? ` · ${prop.secretCount} secret blocked` : ""}
                      </p>
                    </div>
                    <div className="flex flex-wrap shrink-0 items-center gap-1.5">
                      <button type="button" className="cloak-btn-secondary" disabled={act.isBusy(`draft:${prop.proposalId}`)} onClick={() => handlePreviewDraft(prop.proposalId)}>Preview draft</button>
                      {isLegacy ? (
                        <button
                          type="button"
                          className="cloak-btn-primary"
                          disabled={upgrading}
                          onClick={() => handleUpgradeLegacyProposal(prop)}
                          data-testid={`cloak.agentHome.upgrade.${prop.proposalId}`}
                        >
                          {upgrading ? "Re-rehearsing…" : "Re-rehearse for Approval"}
                        </button>
                      ) : (
                        <button
                          type="button"
                          className="cloak-btn-primary"
                          disabled={Boolean(staleMsg) || approving}
                          onClick={() => handleApproveHandoff(prop)}
                          data-testid={`cloak.agentHome.approve.${prop.proposalId}`}
                        >
                          {approving ? "Verifying…" : "Approve & Save"}
                        </button>
                      )}
                      <button type="button" className="cloak-btn-secondary" onClick={() => setDenyTarget({ kind: "handoff", id: prop.proposalId, title: prop.plainEnglishSummary })}>Dismiss</button>
                    </div>
                  </div>
                  {staleMsg && <p className="text-[11.5px] text-warn">{staleMsg}</p>}
                </SubtlePanel>
              );
            })}

            {pendingSiwa.map((prop) => {
              const staleMsg = isSiwaProposalStale(prop, policy);
              const approving = act.isBusy(`siwa-approve:${prop.proposalId}`);
              return (
                <SubtlePanel key={prop.proposalId} className="space-y-2">
                  <div className="flex flex-wrap items-start justify-between gap-2">
                    <div className="min-w-0 flex-1 space-y-0.5">
                      <p className="inline-flex items-center gap-1.5 text-[13px] font-semibold">
                        <KeyRound aria-hidden="true" className="h-3.5 w-3.5 text-info" />
                        SIWA access request for {prop.agentName}
                      </p>
                      <p className="text-[12px] text-sec">
                        Actions: {prop.allowedActions.map(formatSiwaActionName).join(", ")} · Up to {prop.maxCalls} {prop.maxCalls === 1 ? "call" : "calls"}
                        {prop.ttlMinutes ? ` · ${prop.ttlMinutes} min` : ""}
                        {prop.taskLabel ? ` · ${prop.taskLabel}` : ""}
                      </p>
                      <p className="text-[11px] text-muted font-mono-cloak">
                        {prop.policyEpoch > 0 ? `Epoch #${prop.policyEpoch} · ` : ""}{shortMiddle(prop.proposalHash, 14, 8)} · Origin: {prop.allowedOrigins.join(", ")}
                      </p>
                    </div>
                    <div className="flex flex-wrap shrink-0 items-center gap-1.5">
                      <button
                        type="button"
                        className="cloak-btn-primary"
                        disabled={Boolean(staleMsg) || approving}
                        onClick={() => handleApproveSiwa(prop)}
                        data-testid={`cloak.agentHome.siwaApprove.${prop.proposalId}`}
                      >
                        {approving ? "Verifying…" : "Approve Grant"}
                      </button>
                      <button type="button" className="cloak-btn-secondary" onClick={() => setDenyTarget({ kind: "siwa", id: prop.proposalId, title: `SIWA grant for ${prop.agentName}` })}>Deny</button>
                    </div>
                  </div>
                  {staleMsg && <p className="text-[11.5px] text-warn">{staleMsg}</p>}
                </SubtlePanel>
              );
            })}

            {crossDomainItems.map((item) => (
              <SubtlePanel key={`${item.domainId}:${item.id}`} className="flex flex-wrap items-start justify-between gap-2">
                <div className="min-w-0 flex-1 space-y-0.5">
                  <p className="text-[13px] font-semibold">{item.domainTitle} · {item.title}</p>
                  <p className="text-[12px] text-sec">{item.exactEffect}</p>
                  <p className="text-[11px] text-muted">
                    Proposed by {item.proposedBy}
                    {typeof item.costMicroUsd === "number" && item.costMicroUsd > 0 ? ` · Max ${formatMicroUsd(item.costMicroUsd)}` : ""}
                    {item.status === "stale" && item.staleReason ? ` · ${item.staleReason}` : ""}
                  </p>
                </div>
                {item.domainId === "taskmarket" && onOpenTaskmarket && (
                  <button type="button" className="cloak-btn-primary shrink-0" onClick={onOpenTaskmarket}>Review in Taskmarket</button>
                )}
                {item.domainId === "visa" && onOpenVisa && (
                  <button type="button" className="cloak-btn-primary shrink-0" onClick={onOpenVisa}>
                    Review in Visa
                  </button>
                )}
              </SubtlePanel>
            ))}
          </div>
        )}

        {(resolvedHandoffs.length > 0 || resolvedSiwa.length > 0) && (
          <details className="pt-1">
            <summary className="cursor-pointer text-[12px] font-medium text-sec">Past proposals ({resolvedHandoffs.length + resolvedSiwa.length})</summary>
            <div className="mt-2 space-y-1.5">
              {resolvedHandoffs.slice(0, 20).map((prop) => (
                <div key={prop.proposalId} className="flex flex-wrap items-center justify-between gap-2 rounded-[6px] border border-hairline px-3 py-1.5 text-[12px]">
                  <span className="min-w-0 flex-1 truncate">{prop.plainEnglishSummary}</span>
                  <span className="shrink-0 text-[11px] text-sec">{formatProposalStatus(prop.status)}</span>
                </div>
              ))}
              {resolvedSiwa.slice(0, 20).map((prop) => (
                <div key={prop.proposalId} className="flex flex-wrap items-center justify-between gap-2 rounded-[6px] border border-hairline px-3 py-1.5 text-[12px]">
                  <span className="min-w-0 flex-1 truncate">SIWA · {prop.agentName} ({prop.allowedActions.map(formatSiwaActionName).join(", ")})</span>
                  <span className="shrink-0 text-[11px] text-sec">{formatProposalStatus(prop.status)}</span>
                </div>
              ))}
            </div>
          </details>
        )}
      </SectionCard>

      <SectionCard
        headingId="agent-home-packs"
        title="Project Context Packs"
        subtitle="Define which folders and private words connected agents can read for each project."
        icon={<FolderOpen aria-hidden="true" className="h-4 w-4 text-sec" />}
        actions={
          <button type="button" className="cloak-btn-secondary inline-flex items-center gap-1.5" onClick={() => setPackModalOpen(true)} data-testid="cloak.agentHome.newPack">
            <Plus aria-hidden="true" className="h-3.5 w-3.5" />New Context Pack…
          </button>
        }
      >
        {packs.length === 0 ? (
          <p className="text-[12.5px] text-sec">No context packs yet. Create a pack so agents can read approved project folders and stage verified handoff notes.</p>
        ) : (
          <div className="space-y-2">
            {packs.map((pack) => {
              const latest = pack.handoffArtifacts[pack.handoffArtifacts.length - 1] ?? null;
              return (
                <SubtlePanel key={pack.projectId} className="flex flex-wrap items-start justify-between gap-2">
                  <div className="min-w-0 flex-1 space-y-0.5">
                    <p className="text-[13px] font-semibold">{pack.name} <span className="font-normal text-[11.5px] text-muted">v{pack.packVersion}</span></p>
                    <p className="text-[12px] text-sec">
                      {pack.approvedFolders.length} {pack.approvedFolders.length === 1 ? "folder" : "folders"} · {pack.handoffArtifacts.length} {pack.handoffArtifacts.length === 1 ? "handoff" : "handoffs"}
                      {pack.privateTerms.length > 0 ? ` · ${pack.privateTerms.length} private words` : ""}
                    </p>
                  </div>
                  <div className="flex flex-wrap shrink-0 items-center gap-1.5">
                    {latest && (
                      <button type="button" className="cloak-btn-secondary" disabled={act.isBusy(`handoff:${latest.artifactId}`)} onClick={() => handleInspectHandoff(pack.projectId, latest.artifactId)}>
                        Inspect latest handoff
                      </button>
                    )}
                    <button type="button" className="cloak-btn-secondary inline-flex items-center gap-1" aria-label={`Remove ${pack.name}`} onClick={() => setDeletePack(pack)}>
                      <Trash2 aria-hidden="true" className="h-3.5 w-3.5" />Remove
                    </button>
                  </div>
                </SubtlePanel>
              );
            })}
          </div>
        )}
      </SectionCard>

      <SectionCard
        headingId="agent-home-jobs"
        title="Durable Jobs"
        subtitle="Active, completed, and recovering supervised agent runs."
      >
        {jobs.length === 0 ? (
          <p className="text-[12.5px] text-sec">No durable jobs recorded yet.</p>
        ) : (
          <div className="space-y-2">
            {jobs.slice(0, 20).map((job) => {
              const actionKind = jobActionKind(job);
              const recoverable = canRecoverHandoffJob(job);
              const busy = act.isBusy(`job:${job.jobId}`) || act.isBusy(`recover:${job.jobId}`);
              return (
                <SubtlePanel key={job.jobId} className="flex flex-wrap items-start justify-between gap-2">
                  <div className="min-w-0 flex-1 space-y-0.5">
                    <p className="text-[12.5px] font-semibold">{job.opId} · <span className="text-sec font-medium">{formatJobState(job.state)}</span></p>
                    <p className="text-[11px] text-muted font-mono-cloak">{shortMiddle(job.jobId, 10, 6)} · Updated {formatRelativeTime(job.updatedAt)}</p>
                    {job.stopUnconfirmedReason && <p className="text-[11.5px] text-warn">{job.stopUnconfirmedReason}</p>}
                  </div>
                  {(recoverable || actionKind) && (
                    <div className="flex flex-wrap shrink-0 items-center gap-1.5">
                      {recoverable && (
                        <button type="button" className="cloak-btn-primary shrink-0" disabled={busy || !policy || policy.policyEpoch <= 0} onClick={() => handleRecoverHandoffJob(job)}>
                          {act.isBusy(`recover:${job.jobId}`) ? "Recovering…" : "Recover Commit"}
                        </button>
                      )}
                      {actionKind && (
                        <button type="button" className="cloak-btn-secondary inline-flex items-center gap-1 shrink-0" disabled={busy} onClick={() => handleJobAction(job, actionKind)}>
                          <Square aria-hidden="true" className="h-3 w-3" />
                          {actionKind === "stop" ? "Stop" : "Confirm stopped"}
                        </button>
                      )}
                    </div>
                  )}
                </SubtlePanel>
              );
            })}
          </div>
        )}
      </SectionCard>

      <SectionCard
        headingId="agent-home-receipts"
        title="Execution Receipts"
        subtitle="Cryptographically signed Ed25519 records of completed approvals and handoffs."
        icon={<FileCheck2 aria-hidden="true" className="h-4 w-4 text-sec" />}
      >
        {receipts.length === 0 ? (
          <p className="text-[12.5px] text-sec">No execution receipts yet. Approved handoffs and supervised runs mint a verified receipt here.</p>
        ) : (
          <div className="space-y-2">
            {receipts.slice(0, 20).map((entry) => (
              <SubtlePanel key={entry.receipt.payload.receiptId} className="flex flex-wrap items-start justify-between gap-2">
                <div className="min-w-0 flex-1 space-y-0.5">
                  <p className="inline-flex items-center gap-1.5 text-[12.5px] font-semibold">
                    <CheckCircle2 aria-hidden="true" className={`h-3.5 w-3.5 ${entry.verified ? "text-ok" : "text-err"}`} />
                    {entry.receipt.payload.opId} · {entry.verified ? "Signature verified" : "Signature invalid"}
                  </p>
                  <p className="text-[11.5px] text-sec">
                    Epoch #{entry.receipt.payload.policyEpoch} · {formatRelativeTime(entry.receipt.payload.recordedAt)}
                    {entry.receipt.payload.costMicroUsd > 0 ? ` · ${formatMicroUsd(entry.receipt.payload.costMicroUsd)}` : ""}
                    {entry.receipt.payload.secretCount > 0 ? ` · ${entry.receipt.payload.secretCount} secrets blocked` : ""}
                  </p>
                  <p className="text-[11px] text-muted font-mono-cloak" title={entry.receipt.payloadDigest}>
                    {shortMiddle(entry.receipt.payloadDigest, 16, 10)} · Key {entry.receipt.signerKeyId}
                  </p>
                </div>
                <CopyButton value={entry.receipt.payloadDigest} label="Copy digest" size="xs" onAnnounce={onAnnounce} />
              </SubtlePanel>
            ))}
          </div>
        )}
      </SectionCard>

      {draftPreview && (
        <Modal
          open
          title={`Draft: ${draftPreview.title}`}
          subtitle={`Proposed by ${draftPreview.proposer.label} · ${draftPreview.verified ? "SHA-256 verified" : "Integrity check failed"}`}
          busy={act.isBusy(`approve:${draftPreview.proposal.proposalId}`)}
          onClose={() => setDraftPreview(null)}
          footer={
            <>
              <button type="button" className="cloak-btn-secondary" disabled={act.isBusy(`approve:${draftPreview.proposal.proposalId}`)} onClick={() => setDraftPreview(null)}>Close</button>
              <button
                type="button"
                className="cloak-btn-primary"
                disabled={!draftPreview.verified || act.isBusy(`approve:${draftPreview.proposal.proposalId}`) || Boolean(isHandoffProposalStale(draftPreview.proposal, policy))}
                onClick={() => handleApproveHandoff(draftPreview.proposal)}
              >
                {act.isBusy(`approve:${draftPreview.proposal.proposalId}`) ? "Approving…" : "Approve & Save"}
              </button>
            </>
          }
        >
          <pre className="max-h-80 overflow-auto rounded-[8px] border border-hairline bg-subtle p-3 font-mono-cloak text-[11.5px] whitespace-pre-wrap break-words select-text">
            {draftPreview.content}
          </pre>
        </Modal>
      )}

      {verifiedHandoff && (
        <Modal
          open
          title={verifiedHandoff.artifact.title}
          subtitle={`${verifiedHandoff.artifact.fileName} · SHA-256 verified`}
          onClose={() => setVerifiedHandoff(null)}
          footer={<button type="button" className="cloak-btn-primary" onClick={() => setVerifiedHandoff(null)}>Done</button>}
        >
          <pre className="max-h-80 overflow-auto rounded-[8px] border border-hairline bg-subtle p-3 font-mono-cloak text-[11.5px] whitespace-pre-wrap break-words select-text">
            {verifiedHandoff.content}
          </pre>
        </Modal>
      )}

      {packModalOpen && (
        <Modal
          open
          title="New Context Pack"
          subtitle="Choose a name and approved folders for connected agents."
          editing={Boolean(packForm.name || packForm.folders || packForm.outputFolder || packForm.privateTerms || packForm.notes)}
          busy={act.isBusy("pack-save")}
          onClose={() => setPackModalOpen(false)}
          footer={
            <>
              <button type="button" className="cloak-btn-secondary" onClick={() => setPackModalOpen(false)}>Cancel</button>
              <button type="button" className="cloak-btn-primary" disabled={!packForm.name.trim() || act.isBusy("pack-save")} onClick={handleSavePack}>Save Pack</button>
            </>
          }
        >
          <div className="space-y-3">
            <FormRow label="Pack name" htmlFor="ah-pack-name">
              <input id="ah-pack-name" className="cloak-input w-full" value={packForm.name} onChange={(e) => setPackForm((p) => ({ ...p, name: e.target.value }))} placeholder="e.g., Q4 Research" />
            </FormRow>
            <FormRow label="Approved folders (one path per line)" htmlFor="ah-pack-folders">
              <textarea
                id="ah-pack-folders"
                rows={3}
                className="cloak-input w-full font-mono-cloak text-[12px]"
                value={packForm.folders}
                onChange={(e) => setPackForm((p) => ({ ...p, folders: e.target.value }))}
                placeholder={state.platform === "linux" ? "/home/you/Documents/project" : "C:\\Users\\you\\Documents\\project"}
              />
            </FormRow>
            <FormRow label="Output folder (optional)" htmlFor="ah-pack-out">
              <input id="ah-pack-out" className="cloak-input w-full font-mono-cloak text-[12px]" value={packForm.outputFolder} onChange={(e) => setPackForm((p) => ({ ...p, outputFolder: e.target.value }))} />
            </FormRow>
            <FormRow label="Private words to redact (one per line)" htmlFor="ah-pack-terms">
              <textarea id="ah-pack-terms" rows={2} className="cloak-input w-full text-[12px]" value={packForm.privateTerms} onChange={(e) => setPackForm((p) => ({ ...p, privateTerms: e.target.value }))} />
            </FormRow>
          </div>
        </Modal>
      )}

      {denyTarget && (
        <Modal
          open
          title={`Dismiss ${denyTarget.title}?`}
          subtitle="Staged drafts are deleted and nothing is saved or granted."
          editing={Boolean(denyReason.trim())}
          busy={act.isBusy(`deny:${denyTarget.id}`)}
          onClose={() => { setDenyTarget(null); setDenyReason(""); }}
          footer={
            <>
              <button type="button" className="cloak-btn-secondary" onClick={() => { setDenyTarget(null); setDenyReason(""); }}>Cancel</button>
              <button type="button" className="cloak-btn-primary" disabled={act.isBusy(`deny:${denyTarget.id}`)} onClick={handleConfirmDeny}>Confirm Dismiss</button>
            </>
          }
        >
          <FormRow label="Reason (optional)" htmlFor="ah-deny-reason">
            <input id="ah-deny-reason" className="cloak-input w-full" value={denyReason} onChange={(e) => setDenyReason(e.target.value)} placeholder="e.g., Not needed right now" />
          </FormRow>
        </Modal>
      )}

      <ConfirmModal
        open={Boolean(deletePack)}
        title={`Remove "${deletePack?.name ?? "Context Pack"}"?`}
        body={<p className="text-[12.5px] text-sec">This removes the Cloak pack definition only. Your files and folders on disk are untouched.</p>}
        confirmLabel="Remove Pack"
        danger
        busy={act.isBusy("pack-delete")}
        onClose={() => setDeletePack(null)}
        onConfirm={() => {
          if (!deletePack) return;
          const target = deletePack;
          void act.run("pack-delete", async () => {
            try {
              await cloakIpc.agentHomeAction("pack_delete", { projectId: target.projectId });
              setDeletePack(null);
              onAnnounce(`Removed context pack "${target.name}".`);
              await refresh();
            } catch (err) {
              setError(errText(err));
            }
          });
        }}
      />
    </div>
  );
}
