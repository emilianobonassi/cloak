export interface GnosisVpnPostureDecisionDto {
  connectAllowed: boolean;
  disconnectAllowed: boolean;
  code: string;
  reason?: string | null;
  securityProfile: string;
  offlineSessionEnforced: boolean;
  cloakTorRunning: boolean;
  requiresTeardown: boolean;
}

export interface GnosisVpnBinaryStatusDto {
  role: "ctl" | "root" | "worker" | string;
  binaryName: string;
  privilegeSummary: string;
  state: "verified" | "notInstalled" | "unpinned" | "hashMismatch" | "unsafePath" | "unreadable" | string;
  resolvedPath?: string | null;
  observedSha256?: string | null;
  pinnedSha256?: string | null;
  detail?: string | null;
}

export interface GnosisVpnInstallStepDto {
  label: string;
  command: string;
}

export interface GnosisVpnInstallGuideDto {
  platform: string;
  nativeDaemonSupported: boolean;
  latestReleaseVersion: string;
  genesisUrl: string;
  releasesUrl: string;
  repoUrl: string;
  gpgKeyId: string;
  gpgFingerprint: string;
  summary: string;
  steps: GnosisVpnInstallStepDto[];
}

export interface GnosisVpnBinaryReportDto {
  ctlVerified: boolean;
  allDiscoveredVerified: boolean;
  socketPath: string;
  socketExists: boolean;
  binaries: GnosisVpnBinaryStatusDto[];
  installGuide: GnosisVpnInstallGuideDto;
}

export interface GnosisVpnConnectionSummaryDto {
  phase: "disconnected" | "connecting" | "reconnecting" | "connected" | "disconnecting" | string;
  destinationId?: string | null;
  sinceUnixMs?: number | null;
  stepLabel?: string | null;
  tunnelPingRttMs?: number | null;
  stalled: boolean;
  pixPhase?: string | null;
  issue?: string | null;
}

export interface GnosisVpnDestinationDto {
  id: string;
  displayName: string;
  description?: string | null;
  country?: string | null;
  address: string;
  hops: number;
  source: string;
  healthState: string;
  readyToConnect: boolean;
  percentOfBest?: number | null;
  quickProbeRttMs?: number | null;
  slotsAvailable?: number | null;
  slotsTotal?: number | null;
  serverVersion?: string | null;
  lastError?: string | null;
  isRecent: boolean;
  isActive: boolean;
}

export interface GnosisVpnFundingSummaryDto {
  readiness: "ready" | "needsFunding" | "deployingSafe" | "warmingUp" | "unavailable" | string;
  chainId: number;
  chainName: string;
  nodeAddress?: string | null;
  safeAddress?: string | null;
  nodeXdaiWei?: string | null;
  nodeXdaiDisplay?: string | null;
  safeWxhoprWei?: string | null;
  safeWxhoprDisplay?: string | null;
  pixPoolWxhoprDisplay?: string | null;
  channelsOutCount: number;
  needsSafeFunding: boolean;
  needsNodeGas: boolean;
  summary: string;
}

export interface GnosisVpnDaemonSnapshotDto {
  reachability: string;
  serviceErrorCode?: string | null;
  message?: string | null;
  runMode?: string | null;
  hoprStatus?: string | null;
  mode: string;
  connection: GnosisVpnConnectionSummaryDto;
  destinations: GnosisVpnDestinationDto[];
  otherVpns: string[];
  funding: GnosisVpnFundingSummaryDto;
}

export interface GnosisVpnProposalDto {
  proposalId: string;
  action: string;
  destinationId?: string | null;
  proposedBy: string;
  rationale: string;
  status: string;
  policyEpoch: number;
  postureHash: string;
  stepADigest: string;
  stepBDigest: string;
  createdAt: string;
  expiresAt: string;
}

export interface TorVsMixnetRowDto {
  dimension: string;
  cloakTor: string;
  gnosisVpnHopr: string;
}

export interface GnosisVpnWorkspaceSnapshotDto {
  revision: number;
  policyEpoch: number;
  posture: GnosisVpnPostureDecisionDto;
  verification: GnosisVpnBinaryReportDto;
  daemon: GnosisVpnDaemonSnapshotDto;
  proposals: GnosisVpnProposalDto[];
  torVsMixnet: TorVsMixnetRowDto[];
  boundaryNotice: string;
}

export interface GnosisVpnApprovalBindingDto {
  schemaVersion: number;
  approvalId: string;
  operationKind: string;
  stage: string;
  destination: string;
  artifactOrArgsSha256: string;
  maxCostMicroUsd: number;
  currency: string;
  expiresAtRfc3339: string;
  policyEpoch: number;
  postureHash: string;
  challengeNonce: string;
  approvingPrincipalId: string;
  approvingDeviceId: string;
}

export interface GnosisVpnApprovalReviewDto {
  binding: GnosisVpnApprovalBindingDto;
  bindingSha256: string;
  summary: string;
  privilegeNotice: string;
  keepAlive: string;
}

export interface GnosisVpnActionOutcomeDto {
  revision: number;
  message: string;
  snapshot: GnosisVpnWorkspaceSnapshotDto;
}

export interface GnosisVpnTeardownOutcomeDto {
  disconnected: boolean;
  note: string;
  revision: number;
}

export function filterGnosisVpnDestinations(
  destinations: readonly GnosisVpnDestinationDto[],
  query: string,
  readyOnly: boolean,
): GnosisVpnDestinationDto[] {
  const needle = query.trim().toLowerCase();
  return destinations.filter((dest) => {
    if (readyOnly && !dest.readyToConnect) {
      return false;
    }
    if (!needle) {
      return true;
    }
    return (
      dest.id.toLowerCase().includes(needle) ||
      dest.displayName.toLowerCase().includes(needle) ||
      dest.address.toLowerCase().includes(needle) ||
      Boolean(dest.country && dest.country.toLowerCase().includes(needle)) ||
      dest.healthState.toLowerCase().includes(needle)
    );
  });
}

export function createRevisionGuard() {
  let generation = 0;
  let lastRevision = 0;
  return {
    currentGeneration: () => generation,
    invalidate: () => {
      generation += 1;
      return generation;
    },
    isCurrent: (token: number) => token === generation,
    accept: (token: number, revision: number) => {
      if (token !== generation || revision < lastRevision) {
        return false;
      }
      lastRevision = revision;
      return true;
    },
  };
}

export function shortMiddleAddress(raw: string, head = 8, tail = 6): string {
  const trimmed = raw.trim();
  if (trimmed.length <= head + tail + 2) {
    return trimmed;
  }
  return `${trimmed.slice(0, head)}…${trimmed.slice(-tail)}`;
}

export function binaryStateLabel(state: string): string {
  switch (state) {
    case "verified":
      return "Verified";
    case "notInstalled":
      return "Not installed";
    case "unpinned":
      return "Pin required";
    case "hashMismatch":
      return "Checksum mismatch";
    case "unsafePath":
      return "Unsafe path";
    default:
      return "Unreadable";
  }
}

export function gnosisVpnStatusHeadline(snap: GnosisVpnWorkspaceSnapshotDto): string {
  switch (snap.daemon.reachability) {
    case "notInstalled":
      return "Gnosis VPN not installed";
    case "unverifiedBinary":
      return "Verify gnosis_vpn-ctl checksum";
    case "inUseByOtherUser":
      return "In use by another local user";
    case "rootCannotOwnWorker":
      return "Run as standard user account";
    case "protocolMismatch":
      return "Client and daemon version mismatch";
    case "daemonStopped":
      return "Gnosis VPN service stopped";
    case "workerOffline":
      return "Worker idle — ready to start";
    case "workerRestarting":
      return "Worker restarting…";
    case "ready": {
      const conn = snap.daemon.connection;
      if (conn.phase === "connected") {
        const dest = conn.destinationId ?? "HOPR exit";
        return conn.stalled ? `Tunnel stalled (${dest})` : `Connected to ${dest}`;
      }
      if (conn.phase === "connecting") {
        return conn.stepLabel ?? "Connecting through HOPR mixnet…";
      }
      if (conn.phase === "reconnecting") {
        return "Reconnecting through HOPR mixnet…";
      }
      if (conn.phase === "disconnecting") {
        return "Disconnecting tunnel…";
      }
      return "Worker ready — disconnected";
    }
    default:
      return "Daemon status unavailable";
  }
}
