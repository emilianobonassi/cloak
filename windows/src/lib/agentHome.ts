import type {
  AgentHomeDurableJobDto,
  AgentHomePolicySnapshotDto,
  AgentHomeProposalDto,
  SecurityProfile,
  SiwaGrantProposalDto,
} from "../types/cloak";

export const AGENT_HOME_PROFILE_LABELS: Record<SecurityProfile, string> = {
  localOnly: "Local only",
  anonCloud: "Anon only",
  privateCloud: "All modes",
};

const JOB_STATE_LABELS: Record<string, string> = {
  drafted: "Drafted",
  rehearsing: "Preparing",
  awaitingApproval: "Waiting for approval",
  queued: "Queued",
  running: "Running",
  stopRequested: "Stopping…",
  stopped: "Stopped",
  stopUnconfirmed: "Stop needs confirmation",
  suspendedOnSleep: "Paused on sleep",
  reconciling: "Needs recovery",
  completed: "Completed",
  partialCompleted: "Partially completed",
  failed: "Failed",
  cancelled: "Cancelled",
};

const PROPOSAL_STATUS_LABELS: Record<string, string> = {
  pending: "Waiting for approval",
  approved: "Approved",
  rejected: "Dismissed",
  denied: "Denied",
  expired: "Expired",
  stale: "Out of date",
};

export function formatAgentHomeProfile(policy: AgentHomePolicySnapshotDto | null): string {
  if (!policy) return "Loading…";
  const base = AGENT_HOME_PROFILE_LABELS[policy.securityProfile] ?? policy.securityProfile;
  return policy.offlineSessionEnforced ? `${base} · Offline` : base;
}

export function formatJobState(state: string): string {
  return JOB_STATE_LABELS[state] ?? state.replace(/([A-Z])/g, " $1").trim();
}

export function formatProposalStatus(status: string): string {
  return PROPOSAL_STATUS_LABELS[status] ?? status;
}

export function formatSiwaActionName(code: string): string {
  return code
    .replace(/^regents_/, "")
    .replace(/_/g, " ")
    .replace(/\b\w/g, (c) => c.toUpperCase());
}

export function isLegacyPreV3Handoff(proposal: AgentHomeProposalDto): boolean {
  return proposal.status === "pending"
    && proposal.opId.trim().toLowerCase() === "cloak_pack_save_handoff"
    && !proposal.approvalBindingV3;
}

export function canRecoverHandoffJob(job: AgentHomeDurableJobDto): boolean {
  return (job.state === "reconciling" || job.state === "partialCompleted")
    && job.opId === "cloak_pack_save_handoff"
    && Boolean(job.proposalId);
}

export function isHandoffProposalStale(
  proposal: AgentHomeProposalDto,
  livePolicy: AgentHomePolicySnapshotDto | null,
  nowMs: number = Date.now(),
): string | null {
  if (proposal.status !== "pending") return null;
  if (isLegacyPreV3Handoff(proposal)) {
    return "This draft predates exact-effect ApprovalBindingV3. Re-rehearse it under your current privacy settings before approving.";
  }
  const expiresMs = Date.parse(proposal.expiresAt);
  if (Number.isFinite(expiresMs) && nowMs >= expiresMs) {
    return "This draft expired before approval. Ask the agent to prepare it again.";
  }
  if (livePolicy && (livePolicy.policyEpoch !== proposal.policyEpoch || livePolicy.postureHash !== proposal.postureHash)) {
    return `Privacy settings changed since Epoch #${proposal.policyEpoch} (now #${livePolicy.policyEpoch}). Re-stage before approving.`;
  }
  return null;
}

export function isSiwaProposalStale(
  proposal: SiwaGrantProposalDto,
  livePolicy: AgentHomePolicySnapshotDto | null,
): string | null {
  if (proposal.status !== "pending") return null;
  if (!proposal.policyEpoch || proposal.policyEpoch <= 0) {
    return "This grant request is missing a valid PolicyEpoch. Run cloak siwa grant again.";
  }
  if (livePolicy && livePolicy.policyEpoch !== proposal.policyEpoch) {
    return `Privacy settings changed since Epoch #${proposal.policyEpoch} (now #${livePolicy.policyEpoch}). Run cloak siwa propose-grant again.`;
  }
  return null;
}

export function jobActionKind(job: AgentHomeDurableJobDto): "stop" | "confirmStop" | null {
  if (job.state === "stopRequested" || job.state === "stopUnconfirmed") return "confirmStop";
  if (job.state === "running" || job.state === "queued" || job.state === "reconciling" || job.state === "suspendedOnSleep") return "stop";
  return null;
}

export function ownerAuthLabel(platform: "windows" | "macos" | "linux"): string {
  if (platform === "windows") return "Windows Hello";
  if (platform === "linux") return "Linux system password (Polkit)";
  return "Touch ID";
}

export function parseMultilineList(raw: string): string[] {
  return raw
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0);
}
