import type { SecurityProfile } from "../types/cloak";

export type TacitAsset = "ETH" | "TAC" | "DAI" | "wstETH";
export type VanitySchemeKind = "tacit_create3" | "createx_create2" | "eip1014_create2";
export type StarfishOpKind =
  | "starfishDeposit"
  | "starfishPrivateSend"
  | "starfishExit"
  | "starfishSuccessorMigration"
  | "erc8810BackupRegister"
  | "proverLocalLaunch"
  | "proverPoolMiningLaunch";
export type StarfishOpPhase =
  | "staged"
  | "awaitingExecution"
  | "submitted"
  | "executed"
  | "confirmed"
  | "cancelled"
  | "failed"
  | "stalePosture";

export interface TacitContractEntryDto {
  label: string;
  address: string;
  category: string;
  note: string;
}

export interface TacitActionGraphStepDto {
  action: string;
  tab: string;
  preconditions: string[];
  unblockHint: string;
}

export interface TacitRegistrySnapshotDto {
  quantumStatusNotice: string;
  ceremonyTransportDisclosure: string;
  contracts: TacitContractEntryDto[];
  actionGraph: TacitActionGraphStepDto[];
}

export interface StarfishLivePoolDto {
  symbol: string;
  poolUnits: number;
  sharesUnits: number;
  capUnits: number | null;
  poolFormatted: string;
  capFormatted: string;
  utilizationBps: number | null;
  sharePriceE6: number;
  sharePriceFormatted: string;
  yieldFormatted: string;
}

export interface StarfishLiveSnapshotDto {
  fetchedAtUnix: number;
  rpcHost: string;
  height: number;
  lastLandedUnix: number;
  lastBlockTimeUnix: number;
  queued: number;
  queueDone: number;
  pendingQueue: number;
  zirenActive: boolean;
  sp1Active: boolean;
  droppingVerifier: number | null;
  dropAtUnix: number;
  retired: boolean;
  successor: string | null;
  frozen: boolean;
  stuck: boolean;
  backlogged: boolean;
  seatsEpoch: number;
  stakedSeats: number;
  totalDrawSeats: number;
  houseRetired: boolean;
  currentLeader: string;
  pools: StarfishLivePoolDto[];
}

export interface StarfishMoveDto {
  block: number;
  position: number;
  bookmark: string;
  destination: string;
  item: string;
  totals: Record<string, string>;
}

export interface StarfishArchiveReportDto {
  example: boolean;
  chainId: number;
  blockCount: number;
  moves: StarfishMoveDto[];
}

export interface StarfishRecoveredNoteDto {
  bookmark: string;
  item: string;
  block: number;
  position: number;
  destination: string;
  example: boolean;
  chainId: number;
  totals: Record<string, string>;
  discoveredAt: string;
}

export interface StarfishNoteValuationDto {
  asset: string;
  sharesUnits: string;
  liveSharePriceFormatted: string;
  liveYieldFormatted: string;
  estimatedAssetFormatted: string;
}

export interface StarfishRecoveryAdvisoryDto {
  severity: "ok" | "warn" | "critical";
  headline: string;
  nextStep: string;
  readyForExodus: boolean;
  successorMigrationAvailable: boolean;
  successorAddress?: string | null;
  poolFrozen: boolean;
  droppingVerifier?: number | null;
}

export interface ApprovalBindingV3Dto {
  schemaVersion: number;
  approvalId: string;
  operationKind: string;
  stage: string;
  destination: string;
  artifactOrArgsSha256: string;
  expiresAtRfc3339: string;
  policyEpoch: number;
  postureHash: string;
}

export interface StarfishOpRecordDto {
  opId: string;
  kind: StarfishOpKind;
  phase: StarfishOpPhase;
  asset: string;
  amountHuman: string;
  destination: string;
  memo: string;
  binarySha256?: string | null;
  approvalBinding: ApprovalBindingV3Dto;
  approvalBindingDigest: string;
  needsReconcileOnReopen: boolean;
  txHash?: string | null;
  note?: string | null;
  errorMessage?: string | null;
  createdAt: string;
  updatedAt: string;
}

export interface StarfishJournalViewDto {
  journal: {
    schemaVersion: number;
    notes: StarfishRecoveredNoteDto[];
    operations: StarfishOpRecordDto[];
    lastLiveSnapshot?: StarfishLiveSnapshotDto | null;
  };
  valuationsByBookmark: Record<string, StarfishNoteValuationDto[]>;
  recoveryAdvisory?: StarfishRecoveryAdvisoryDto | null;
  needsReconcileCount: number;
  activeOpCount: number;
  livePolicyEpoch?: number | null;
}

export interface PqChainStatusDto {
  chainId: number;
  chainName: string;
  rpcHost: string;
  status: string;
  registered: boolean;
  permanent: boolean;
  contested: boolean;
  keyAuthorized: boolean;
  accountKind: string;
  algorithm: string;
  commitment: string | null;
  rotationHash: string | null;
  registeredAtUnix: number;
  updatedAtUnix: number;
  contestedAtUnix: number;
  nonce: number;
  error: string | null;
}

export interface PqCoverageReportDto {
  account: string;
  registry: string;
  fetchedAtUnix: number;
  protectedCount: number;
  totalChains: number;
  contestedCount: number;
  chains: PqChainStatusDto[];
}

export interface VanityBatchResultDto {
  scheme: VanitySchemeKind;
  salt: string;
  predictedAddress: string;
  leadingZeroBits: number;
  leadingZeroBytes: number;
  totalZeroBytes: number;
  calldataGasSaved: number;
  iterationsRun: number;
  nextNonce: number;
  elapsedMs: number;
}

export interface TacitProverStatusDto {
  running: boolean;
  pid?: number | null;
  poolMining: boolean;
  sandboxSummary: string;
  binarySha256?: string | null;
  startedAt?: string | null;
  lastExitCode?: number | null;
  lastError?: string | null;
  logs: string[];
}

export interface TacitHostStatusDto {
  securityProfile: SecurityProfile;
  offlineSessionEnforced: boolean;
  torRunning: boolean;
  platform: string;
  livePolicyEpoch?: number | null;
  proverStatus: TacitProverStatusDto;
  journalView: StarfishJournalViewDto;
}

export const TACIT_ASSETS: readonly TacitAsset[] = ["ETH", "TAC", "DAI", "wstETH"];

export const VANITY_SCHEMES: ReadonlyArray<{
  id: VanitySchemeKind;
  label: string;
  plainSummary: string;
  needsCodeHash: boolean;
  needsDeployer: boolean;
}> = [
  {
    id: "tacit_create3",
    label: "Tacit Standard (Zero-Gas Address)",
    plainSummary: "Finds a leading-zero contract address for Tacit without needing bytecode.",
    needsCodeHash: false,
    needsDeployer: false,
  },
  {
    id: "createx_create2",
    label: "CreateX Custom Contract",
    plainSummary: "Cross-chain deterministic address using your contract code hash.",
    needsCodeHash: true,
    needsDeployer: false,
  },
  {
    id: "eip1014_create2",
    label: "Direct Ethereum Deployer",
    plainSummary: "Standard deterministic address tied to a specific deployer wallet and code hash.",
    needsCodeHash: true,
    needsDeployer: true,
  },
];

export const OP_KIND_LABELS: Record<StarfishOpKind, string> = {
  starfishDeposit: "STARFISH Deposit",
  starfishPrivateSend: "STARFISH Private Send",
  starfishExit: "STARFISH Pool Exit",
  starfishSuccessorMigration: "Successor Pool Migration",
  erc8810BackupRegister: "Post-Quantum Backup Registration",
  proverLocalLaunch: "Local Prover Launch",
  proverPoolMiningLaunch: "Remote Proof-Pool Launch",
};

export function shortHex(raw: string, lead = 8, tail = 6): string {
  return raw.length > lead + tail + 1 ? `${raw.slice(0, lead)}…${raw.slice(-tail)}` : raw;
}

export function isNonZeroAddressHex(raw: string): boolean {
  const s = raw.trim();
  if (!/^0x[0-9a-fA-F]{40}$/.test(s)) {
    return false;
  }
  return /[1-9a-fA-F]/.test(s.slice(2));
}

export function isNonZeroBytes32Hex(raw: string): boolean {
  const s = raw.trim();
  if (!/^0x[0-9a-fA-F]{64}$/.test(s)) {
    return false;
  }
  return /[1-9a-fA-F]/.test(s.slice(2));
}

export function normalizeSha256Hex(raw: string): string {
  const s = raw.trim();
  const body = s.startsWith("sha256:") ? s.slice(7) : s;
  return body.toLowerCase();
}

export function isValidSha256Hex(raw: string): boolean {
  return /^[0-9a-f]{64}$/.test(normalizeSha256Hex(raw));
}

export function isValidProverBasename(rawPath: string): boolean {
  const trimmed = rawPath.trim();
  if (!trimmed) {
    return false;
  }
  const parts = trimmed.split(/[/\\]/);
  const base = parts[parts.length - 1] ?? "";
  return base === "tacit-prover" || base === "tacit-prover.exe";
}

export function computeProverBlockers(opts: {
  binaryPath: string;
  expectedSha256: string;
  networkBlocked: boolean;
  clearnetAllowed: boolean;
  poolMiningOptIn: boolean;
  payoutAddress: string;
  hasApprovalOp: boolean;
}): string[] {
  const out: string[] = [];
  if (!opts.binaryPath.trim()) {
    out.push("Choose your local tacit-prover binary to verify its SHA-256 hash.");
  } else if (!isValidProverBasename(opts.binaryPath)) {
    out.push("Binary filename must be exactly tacit-prover or tacit-prover.exe.");
  }
  if (!isValidSha256Hex(opts.expectedSha256)) {
    out.push("Enter the required 64-hex expected SHA-256 checksum for this binary.");
  }
  if (opts.networkBlocked) {
    out.push("Switch out of Local only / Offline mode to start managed proving.");
  } else if (!opts.clearnetAllowed) {
    out.push(
      "Switch to All modes — Anon only blocks managed proving on Windows/Linux until "
      + "loopback-only network isolation is available.",
    );
  }
  if (opts.poolMiningOptIn && !isNonZeroAddressHex(opts.payoutAddress)) {
    out.push("Enter a valid non-zero 0x Ethereum payout address for remote pool mining.");
  } else if (!opts.hasApprovalOp) {
    const label = opts.poolMiningOptIn ? "Remote Proof-Pool Launch" : "Local Prover Launch";
    out.push(
      `Stage a matching ${label} approval (bound to this SHA-256) in PQ Backup & Journal first.`,
    );
  }
  return out;
}

export function computePqAuditBlockers(opts: {
  networkBlocked: boolean;
  torRunning: boolean;
  address: string;
}): string[] {
  const out: string[] = [];
  if (opts.networkBlocked) {
    out.push("Switch out of Local only / Offline mode to check Ethereum, Base, Arbitrum, and OP.");
  } else if (!opts.torRunning) {
    out.push("Start Tor first — post-quantum backup checks never connect over clearnet.");
  }
  const trimmed = opts.address.trim();
  if (!trimmed) {
    out.push("Paste any 0x Ethereum wallet address to check its post-quantum backup.");
  } else if (!isNonZeroAddressHex(trimmed)) {
    out.push("Enter a valid non-zero 42-character 0x Ethereum address.");
  }
  return out;
}

export function filterRecoveredNotes(
  notes: readonly StarfishRecoveredNoteDto[],
  query: string,
): StarfishRecoveredNoteDto[] {
  const needle = query.trim().toLowerCase();
  if (!needle) {
    return [...notes];
  }
  return notes.filter((n) => {
    const assets = Object.keys(n.totals).join(" ").toLowerCase();
    return (
      n.bookmark.toLowerCase().includes(needle) ||
      n.destination.toLowerCase().includes(needle) ||
      n.item.toLowerCase().includes(needle) ||
      assets.includes(needle)
    );
  });
}

export function isNetworkBlockedForTacit(
  profile: SecurityProfile,
  offline: boolean,
): boolean {
  return offline || profile === "localOnly";
}
