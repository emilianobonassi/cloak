export const tabs = ["Market", "My deals", "Sell", "Agents & activity"] as const;
export const gpus = ["H200", "H100", "B200", "A100"] as const;
export const quoteFormat = "Reference | GPU | Count | Hours | Currency | VM/hour | Total fees | Expiry UTC";
export const DEFAULT_ARKHAI_REGISTRY_URL = "https://registry.arkhai.io";
export const arkhaiNetworks = [
  { id: "ethereumMainnet", chainId: 1, label: "Ethereum Mainnet", liveEscrowSupported: true },
  { id: "baseSepolia", chainId: 84532, label: "Base Sepolia (Testnet)", liveEscrowSupported: true },
  { id: "baseMainnet", chainId: 8453, label: "Base Mainnet (Read-Only)", liveEscrowSupported: false },
] as const;
export type ArkhaiNetworkId = typeof arkhaiNetworks[number]["id"];

export function networkMeta(id?: string | null) {
  return arkhaiNetworks.find((n) => n.id === id) ?? arkhaiNetworks[0];
}

export interface Draft {
  tab: typeof tabs[number];
  gpu: typeof gpus[number];
  count: string;
  hours: string;
  ceiling: string;
  quotes: string;
  review: number | null;
  floor: string;
  sellHours: string;
}

export const initialDraft: Draft = {
  tab: "Market", gpu: "H200", count: "1", hours: "", ceiling: "", quotes: "", review: null, floor: "", sellHours: "",
};

export function readDraft(key: string): Draft {
  const raw = localStorage.getItem(key);
  if (raw === null) return initialDraft;
  const draft: Draft = JSON.parse(raw);
  if (!tabs.includes(draft.tab) || !gpus.includes(draft.gpu) || ![null, 1, 2, 3].includes(draft.review)
    || ![draft.count, draft.hours, draft.ceiling, draft.floor, draft.sellHours].every((v) => typeof v === "string" && new TextEncoder().encode(v).length <= 16)
    || typeof draft.quotes !== "string"
    || new TextEncoder().encode(draft.quotes).length > 4096) throw new Error("Invalid Arkhai draft");
  return draft;
}

const money = new Intl.NumberFormat("en-US", { style: "currency", currency: "USD", currencyDisplay: "code" });
const grouping = new Intl.NumberFormat("en-US");
export const usd = (cents: number) => money.format(cents / 100);
export const grouped = (n: number) => grouping.format(n);
export const plural = (n: number, singular: string, pluralWord = `${singular}s`) => `${grouped(n)} ${n === 1 ? singular : pluralWord}`;
export function cleanDisplay(raw?: string | null): string | null {
  const t = raw?.trim();
  return t ? t : null;
}
export function shortHash(hex: string): string {
  const t = hex.trim();
  return t.length > 20 ? `${t.slice(0, 10)}…${t.slice(-8)}` : t;
}
export function formatBroadcastStatus(status?: string | null): string {
  switch (status) {
    case "stagedLive": return "Ready to lock";
    case "approvePending": return "Approval pending";
    case "approveConfirmed": return "Approval confirmed";
    case "approveReverted": return "Approval reverted";
    case "pendingReceipt": return "Confirming…";
    case "confirmed": return "Confirmed";
    case "reverted": return "Reverted";
    case "reclaimPending": return "Reclaim pending";
    case "reclaimed": return "Reclaimed";
    case "reclaimReverted": return "Reclaim reverted";
    case "simulated": return "Simulated";
    default: return status ?? "";
  }
}
export function formatDealStage(stage: string): string {
  switch (stage) {
    case "demand": return "Demand";
    case "escrowLocked": return "Escrow locked";
    case "arbiterCheck": return "Verifying";
    case "fulfilled": return "Fulfilled";
    case "settled": return "Settled";
    case "reclaimable": return "Reclaimable";
    case "reclaimed": return "Reclaimed";
    case "disputed": return "Disputed";
    default: return stage;
  }
}

export type ArkhaiEpochDomain = "snapshot" | "wallet" | "orderbook" | "route" | "clearSign";

export interface ArkhaiEpochToken {
  generation: number;
  revision: number;
}

export function createArkhaiEpochGate() {
  let generation = 0;
  const epochs: Record<ArkhaiEpochDomain, number> = {
    snapshot: 0,
    wallet: 0,
    orderbook: 0,
    route: 0,
    clearSign: 0,
  };
  return {
    generation(): number {
      return generation;
    },
    begin(domain: ArkhaiEpochDomain): number {
      epochs[domain] += 1;
      return epochs[domain];
    },
    beginToken(domain: ArkhaiEpochDomain): ArkhaiEpochToken {
      epochs[domain] += 1;
      return { generation, revision: epochs[domain] };
    },
    isCurrent(domain: ArkhaiEpochDomain, token: number): boolean {
      return epochs[domain] === token;
    },
    isCurrentToken(domain: ArkhaiEpochDomain, token: ArkhaiEpochToken): boolean {
      return token.generation === generation && epochs[domain] === token.revision;
    },
    invalidateNetworkBound(): void {
      epochs.wallet += 1;
      epochs.orderbook += 1;
      epochs.route += 1;
      epochs.clearSign += 1;
    },
    invalidateAll(): void {
      generation += 1;
      epochs.snapshot += 1;
      this.invalidateNetworkBound();
    },
  };
}

export type ArkhaiDealFilter = "all" | "active" | "pendingTx" | "reclaimable" | "done";

export const arkhaiDealFilters: ReadonlyArray<{ id: ArkhaiDealFilter; label: string }> = [
  { id: "all", label: "All" },
  { id: "active", label: "Active" },
  { id: "pendingTx", label: "Pending Tx" },
  { id: "reclaimable", label: "Reclaimable" },
  { id: "done", label: "Done" },
];

export function isInFlightBroadcast(d: Pick<AlkahestDealDto, "liveBroadcast" | "broadcastStatus">): boolean {
  return Boolean(d.liveBroadcast && d.broadcastStatus && IN_FLIGHT_STATUSES.has(d.broadcastStatus));
}

export function dealMatchesFilter(
  d: Pick<AlkahestDealDto, "stage" | "liveBroadcast" | "broadcastStatus">,
  filter: ArkhaiDealFilter,
): boolean {
  if (filter === "all") return true;
  if (filter === "active") return ["demand", "escrowLocked", "arbiterCheck", "fulfilled"].includes(d.stage);
  if (filter === "pendingTx") return isInFlightBroadcast(d);
  if (filter === "reclaimable") return d.stage === "reclaimable" || d.stage === "disputed";
  return d.stage === "settled" || d.stage === "reclaimed";
}

export function matchesSearch(query: string, fields: ReadonlyArray<string | null | undefined>): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  return fields.some((f) => Boolean(f && f.toLowerCase().includes(q)));
}

const IN_FLIGHT_STATUSES = new Set([
  "lockSubmitting", "approvePending", "pendingReceipt", "reclaimPending", "reclaimSubmitting",
]);

export function canDismissDeal(
  d: Pick<AlkahestDealDto, "stage" | "approveTxHash" | "escrowTxHash" | "reclaimTxHash" | "escrowUid" | "broadcastStatus">,
): boolean {
  return d.stage === "demand"
    && !d.approveTxHash && !d.escrowTxHash && !d.reclaimTxHash && !d.escrowUid
    && !(d.broadcastStatus && IN_FLIGHT_STATUSES.has(d.broadcastStatus));
}

/** Returns the earliest deadline needing backend journal reconcile (escrowLocked/arbiterCheck only). */
export function nextDealDeadlineMs(
  deals: ReadonlyArray<{ stage: string; liveBroadcast?: boolean; broadcastStatus?: string | null; escrowUid?: string | null; reclaimDeadlineUtc?: string | null }>,
  nowMs: number,
): number | null {
  let nearest: number | null = null;
  for (const d of deals) {
    const serverReconciled = (d.stage === "escrowLocked" || d.stage === "arbiterCheck")
      && (!d.liveBroadcast || d.broadcastStatus === "confirmed" || Boolean(d.escrowUid));
    if (!serverReconciled || !d.reclaimDeadlineUtc) continue;
    const ms = Date.parse(d.reclaimDeadlineUtc);
    if (!Number.isFinite(ms)) continue;
    if (ms <= nowMs) return nowMs;
    if (nearest === null || ms < nearest) nearest = ms;
  }
  return nearest;
}

/** Returns the earliest strictly-future client-side UI flip instant (never returns <= nowMs). */
export function nextClientFlipMs(
  deals: ReadonlyArray<{ stage: string; liveBroadcast?: boolean; reclaimDeadlineUtc?: string | null }>,
  proposals: ReadonlyArray<{ status?: string; reclaimDeadlineUtc?: string | null }>,
  nowMs: number,
): number | null {
  let nearest: number | null = null;
  const trackFuture = (utc?: string | null) => {
    if (!utc) return;
    const ms = Date.parse(utc);
    if (!Number.isFinite(ms) || ms <= nowMs) return;
    if (nearest === null || ms < nearest) nearest = ms;
  };
  for (const d of deals) {
    if (d.stage === "demand" || (Boolean(d.liveBroadcast) && d.stage === "disputed")) {
      trackFuture(d.reclaimDeadlineUtc);
    }
  }
  for (const p of proposals) {
    if (p.status === "pendingOwnerApproval") trackFuture(p.reclaimDeadlineUtc);
  }
  return nearest;
}

export type NextActionKind =
  | "switchMainnet" | "switchSim" | "createWallet" | "checkBalances" | "copyAddress"
  | "openDeals" | "openAgents" | "compareOffers";

export interface NextArkhaiAction {
  kind: NextActionKind;
  headline: string;
  detail: string;
  cta: string;
  tone: "info" | "warn";
}

export function getNextArkhaiAction(opts: {
  liveMode: boolean; network: ArkhaiNetworkId; postureAllowed: boolean; hasWallet: boolean;
  walletChecked: boolean; hasMinGas: boolean; hasUsdc: boolean;
  dealStates: ReadonlyArray<{ kind: DealActionKind }>; pendingLiveProposals: number; hasQuotes: boolean;
}): NextArkhaiAction | null {
  const net = networkMeta(opts.network).label;
  if (opts.liveMode && !opts.postureAllowed) return { kind: "switchSim", headline: "Live mode paused by privacy mode", detail: "Direct HTTPS requires Private Cloud with Offline Session off — or switch to Simulation.", cta: "Switch to Simulation", tone: "warn" };
  if (opts.liveMode && !networkMeta(opts.network).liveEscrowSupported) return { kind: "switchMainnet", headline: "Base Mainnet is read-only", detail: "Alkahest escrow is live on Ethereum Mainnet and Base Sepolia.", cta: "Switch to Ethereum Mainnet", tone: "warn" };
  if (opts.liveMode && !opts.hasWallet) return { kind: "createWallet", headline: "Create your dedicated Arkhai Wallet", detail: "Isolated from Venice/Base wallets and ready for Ethereum Mainnet or Base Sepolia.", cta: "Create Arkhai Wallet", tone: "warn" };
  if (opts.liveMode && !opts.walletChecked) return { kind: "checkBalances", headline: "Check Arkhai Wallet balances", detail: `Verify USDC and ETH gas on ${net} before locking.`, cta: "Refresh Balances", tone: "info" };
  if (opts.liveMode && (!opts.hasMinGas || !opts.hasUsdc)) {
    const need = !opts.hasMinGas && !opts.hasUsdc ? "ETH gas and USDC" : !opts.hasMinGas ? "ETH for gas" : "USDC";
    return { kind: "copyAddress", headline: `Fund Arkhai Wallet with ${need}`, detail: `Copy your Arkhai address to fund on ${net}, or test risk-free in Simulation.`, cta: "Copy Address", tone: "warn" };
  }
  const has = (k: DealActionKind) => opts.dealStates.some((s) => s.kind === k);
  if (has("awaitingApproveTx") || has("awaitingEscrowConfirm") || has("awaitingReclaimConfirm")) return { kind: "openDeals", headline: "On-chain transaction confirming", detail: "Open Deals and select Check Status to capture receipts and Escrow UIDs.", cta: "Open Deals", tone: "info" };
  if (has("readyToReclaim")) return { kind: "openDeals", headline: "Escrow ready to reclaim (100%)", detail: "Open Deals to recover escrowed funds cleanly.", cta: "Open Deals", tone: "warn" };
  if (opts.pendingLiveProposals > 0) return { kind: "openAgents", headline: `${plural(opts.pendingLiveProposals, "agent proposal")} waiting`, detail: "Review and approve or decline coding-agent compute proposals.", cta: "Review Proposals", tone: "warn" };
  if (has("readyToVerify")) return { kind: "openDeals", headline: "Verify delivered GPU hardware", detail: "Open Deals and paste nvidia-smi output before settling.", cta: "Open Deals", tone: "info" };
  if (has("readyToLock") || has("resumeLock")) return { kind: "openDeals", headline: "Staged deal ready to lock", detail: "Confirm compute terms and authorize escrow in Deals.", cta: "Open Deals", tone: "info" };
  if (has("demandExpired")) return { kind: "openDeals", headline: "Staged deal deadline passed", detail: "Open Deals to re-stage fresh terms or dismiss the expired draft.", cta: "Open Deals", tone: "warn" };
  if (opts.dealStates.length === 0) return { kind: "compareOffers", headline: "Start your first Alkahest escrow", detail: opts.hasQuotes ? "Review your compared offers below and select Start Escrow." : "Load example offers or connect a live SCM registry to compare GPU deals.", cta: opts.hasQuotes ? "View Offers" : "Try Example Offers", tone: "info" };
  return null;
}

export type DealActionKind =
  | "demandExpired" | "awaitingApproveTx" | "readyToLock" | "resumeLock" | "awaitingEscrowConfirm"
  | "readyToVerify" | "fulfilledSim" | "fulfilledLive" | "disputedWaiting" | "readyToReclaim" | "awaitingReclaimConfirm" | "terminal";

export function isDeadlineExpired(utc: string | null | undefined, nowMs: number): boolean {
  if (!utc) return false;
  const ms = Date.parse(utc);
  return Number.isFinite(ms) && nowMs >= ms;
}

export function getDealActionState(
  d: Pick<AlkahestDealDto, "stage" | "liveBroadcast" | "broadcastStatus" | "escrowUid" | "reclaimDeadlineUtc">,
  nowMs: number,
): { kind: DealActionKind; remaining?: string } {
  const live = Boolean(d.liveBroadcast);
  const expired = isDeadlineExpired(d.reclaimDeadlineUtc, nowMs);
  if (live && (d.broadcastStatus === "reclaimPending" || d.broadcastStatus === "reclaimSubmitting")) return { kind: "awaitingReclaimConfirm" };
  if (d.stage === "demand") {
    if (live && (d.broadcastStatus === "approvePending" || d.broadcastStatus === "lockSubmitting")) return { kind: "awaitingApproveTx" };
    if (expired) return { kind: "demandExpired" };
    return { kind: live && d.broadcastStatus === "approveConfirmed" ? "resumeLock" : "readyToLock" };
  }
  if (d.stage === "escrowLocked" || d.stage === "arbiterCheck") {
    return live && d.broadcastStatus !== "confirmed" && !d.escrowUid ? { kind: "awaitingEscrowConfirm" } : { kind: "readyToVerify" };
  }
  if (d.stage === "fulfilled") return { kind: live ? "fulfilledLive" : "fulfilledSim" };
  if (d.stage === "disputed") {
    if (live && !expired && d.reclaimDeadlineUtc) {
      const mins = Math.max(1, Math.ceil((Date.parse(d.reclaimDeadlineUtc) - nowMs) / 60_000));
      const remaining = mins >= 1440 ? `in ${Math.floor(mins / 1440)}d` : mins >= 60 ? `in ${Math.floor(mins / 60)}h ${mins % 60}m` : `in ${mins}m`;
      return { kind: "disputedWaiting", remaining };
    }
    return { kind: "readyToReclaim" };
  }
  if (d.stage === "reclaimable") return { kind: "readyToReclaim" };
  return { kind: "terminal" };
}

export function mergeListingQuote(existing: string, newLine: string): string {
  const refOf = (line: string) => line.split("|", 1)[0]?.trim().normalize().toLowerCase() ?? "";
  const target = refOf(newLine);
  const kept = existing.split(/\r?\n/).filter((l) => l.trim() && (!target || refOf(l) !== target));
  return [...kept.slice(0, 2), newLine].join("\n");
}

export function cents(text: string): number | null {
  if (!/^[0-9]{1,8}(\.[0-9]{1,2})?$/.test(text)) return null;
  const [dollars, fraction = ""] = text.split(".");
  return Number(dollars) * 100 + Number(fraction.padEnd(2, "0"));
}

export const validHours = (value: string) => /^[1-9][0-9]{0,3}$/.test(value);
const validCount = (value: string) => /^[1-9][0-9]{0,2}$/.test(value);

export function requestIssue(draft: Draft) {
  if (!validCount(draft.count)) return "Enter 1–999 GPUs.";
  if (!validHours(draft.hours)) return "Enter 1–9,999 whole hours.";
  if (!cents(draft.ceiling)) return "Enter a total from 0.01 to 99,999,999.99 USD.";
  return null;
}

export interface Quote {
  id: number;
  reference: string;
  reason: string | null;
  total?: number;
  detail?: string;
  expiry?: number;
  rateCents?: number;
  feeCents?: number;
  termHours?: number;
  gpuCount?: number;
  gpuModel?: typeof gpus[number];
}

export interface HardwareTruthReportDto {
  passed: boolean;
  deliveredGpu: string;
  deliveredCount: number;
  deliveredVramGb: number;
  failureReasons: string[];
}

export interface DealReceiptDto {
  receiptSha256: string;
  shareableMarkdown: string;
}

export interface ArkhaiUserConfigDto {
  network: ArkhaiNetworkId;
  liveMode: boolean;
  registryUrl?: string | null;
  customRpcUrl?: string | null;
}

export interface ArkhaiWalletStatusDto {
  hasWallet: boolean;
  balanceChecked?: boolean;
  message?: string;
  walletLabel?: string;
  walletAddress?: string;
  network?: ArkhaiNetworkId;
  chainId?: number;
  ethBalanceDisplay?: string;
  usdcBalanceMicro?: number;
  usdcBalanceDisplay?: string;
  usdcAllowanceDisplay?: string;
  hasMinimumGas?: boolean;
  liveEscrowSupported?: boolean;
}

export interface LiveOrderbookListingDto {
  listingId: string;
  reference: string;
  storefrontUrl?: string | null;
  gpu: string;
  gpuCount: number;
  hourlyVmCents: number;
  feesCents: number;
  maxHours: number;
  settlementChains: number[];
  alkahestSupported: boolean;
  canonicalQuoteLine: string;
  warnings: string[];
}

export interface LiveOrderbookSnapshotDto {
  registryUrl: string;
  fetchedAtUtc: string;
  fromCache: boolean;
  descriptor?: { registryUrl: string; name?: string | null; domains: string[]; admission?: string | null; verifiedDescriptor: boolean } | null;
  listings: LiveOrderbookListingDto[];
  droppedInjectionCount: number;
  scrubbedSecretCount: number;
}

export interface ArkhaiDealTerms {
  reference: string;
  gpu: string;
  gpuCount: number;
  hours: number;
  totalCents: number;
}

export interface AlkahestDealDto extends ArkhaiDealTerms {
  dealId: string;
  hourlyVmCents?: number;
  feesCents?: number;
  capU256Hex: string;
  reclaimDeadlineUtc: string;
  approvalDigestA: string;
  approvalDigestB: string;
  stage: string;
  stepAApprovedAtUtc?: string | null;
  hardwareReport?: HardwareTruthReportDto | null;
  receipt?: DealReceiptDto | null;
  network?: ArkhaiNetworkId;
  liveBroadcast?: boolean;
  escrowContract?: string | null;
  tokenAddress?: string | null;
  escrowUid?: string | null;
  approveTxHash?: string | null;
  escrowTxHash?: string | null;
  reclaimTxHash?: string | null;
  broadcastStatus?: string | null;
  lastReconciledAtUtc?: string | null;
}

export interface AgentDealProposalDto extends ArkhaiDealTerms {
  proposalId: string;
  callerLabel: string;
  reclaimDeadlineUtc?: string | null;
  rationale: string;
  status: string;
  approvalBindingSha256?: string | null;
}

export interface ArkhaiClearSignFieldDto {
  label: string;
  value: string;
}

export interface ArkhaiClearSignStepDto {
  stepLabel: string;
  contractName: string;
  contractAddress: string;
  methodSignature: string;
  selectorHex: string;
  calldataSha256: string;
  estimatedGasLimit: number;
  fields: ArkhaiClearSignFieldDto[];
}

export interface ArkhaiClearSignPreviewDto {
  dealId: string;
  actionKind: "lock" | "reclaim";
  liveBroadcast: boolean;
  walletBound: boolean;
  network: ArkhaiNetworkId;
  chainId: number;
  escrowContract?: string | null;
  tokenContract?: string | null;
  arbiterContract?: string | null;
  exactUsdcDisplay: string;
  maxCostMicroUsd: number;
  reclaimDeadlineUtc: string;
  steps: ArkhaiClearSignStepDto[];
  clearSigningDigestHex: string;
  approvalBindingV3: Record<string, unknown>;
  approvalBindingSha256: string;
  warnings: string[];
}

export interface ArkhaiBatchReconcileDto {
  checked: number;
  confirmed: number;
  reverted: number;
  stillPending: number;
  failed: number;
  deadlineTransitioned: number;
}

export interface ArkhaiActionBlockerDto { code: string; summary: string; humanAction: string; }
export interface ArkhaiActionGraphDto {
  stage: string; headline: string; nextStep: string;
  blockers: ArkhaiActionBlockerDto[];
  availableAgentTools: string[];
  blockedAgentTools: ArkhaiActionBlockerDto[];
}

export interface ArkhaiLocalWalletDto {
  hasWallet: boolean;
  walletLabel?: string | null;
  walletAddress?: string | null;
}

export interface ArkhaiSnapshotDto {
  honestyNotice?: string;
  posture: { allowed?: boolean; summary: string };
  config?: ArkhaiUserConfigDto;
  localWallet?: ArkhaiLocalWalletDto | null;
  deals: AlkahestDealDto[];
  proposals: AgentDealProposalDto[];
  actionGraph?: ArkhaiActionGraphDto | null;
}

export interface QuoteExtractionResultDto {
  canonicalQuotesText: string;
  disclosureBlocked: boolean;
  disclosureFindings: string[];
  injectionFlagged: boolean;
  injectionReasons: string[];
}

export interface ComputeRouteRecommendationDto {
  headline: string;
  rationale: string;
  rails: Array<{
    rail: string;
    title: string;
    eligible?: boolean;
    recommended?: boolean;
    estimatedTotalCents: number;
    privacyPosture: string;
    summary: string;
    blockReason?: string | null;
  }>;
}

export interface EphemeralNodeSpecDto {
  engine: string;
  transport: string;
  leaseExpiresUtc: string;
  blockReason?: string | null;
  launchCommand: string;
}

export interface ShieldedFundingPlanDto {
  exactU256Hex: string;
  privacyRail: string;
  ephemeralBuyerNote: string;
}

export interface BountyMarginReportDto {
  withinSafeMargin: boolean;
  rationale: string;
}

export function sanitizeShellComment(raw: string, maxChars = 96): string {
  return raw
    .replace(/[\p{Cc}\p{Bidi_Control}\u2028\u2029]/gu, " ")
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, Math.max(0, maxChars));
}

export function guardedHardwareProbeCommand(reference: string | null | undefined, dealId: string): string {
  const parts = [sanitizeShellComment(dealId, 64), reference ? sanitizeShellComment(reference, 96) : ""].filter(Boolean);
  const header = parts.length > 0
    ? `# Arkhai SCM hardware probe · ${parts.join(" · ")}`
    : "# Arkhai SCM hardware probe (copy-only; paste output into Cloak Hardware Truth Verifier)";
  return `${header}\nnvidia-smi --query-gpu=name,memory.total,ecc.mode.current --format=csv,noheader`;
}

export function sampleHardwareProbe(gpu: string, count: number, maxLines = 16): { text: string; truncated: boolean } {
  const vram = gpu === "B200" ? 192 : gpu === "H200" ? 141 : 80;
  const requested = Math.max(1, Math.floor(count));
  const cap = Math.max(1, maxLines);
  const line = `NVIDIA ${gpu}, ${vram} GiB, ECC On, NVLink 900 GB/s, 989 TFLOPS`;
  return { text: Array.from({ length: Math.min(requested, cap) }, () => line).join("\n"), truncated: requested > cap };
}

export function compare(draft: Draft, now: number): Quote[] {
  const rows = draft.quotes.split(/[\r\n\v\f\u0085\u2028\u2029]/).filter((line) => line.trim())
    .map((line) => line.split("|").map((field) => field.trim()));
  if (rows.length > 3) return [{ id: 0, reference: "", reason: "Keep up to three quotes. No rows were compared." }];
  const references = rows.map(([ref]) => ref.normalize().toLowerCase());
  const limit = cents(draft.ceiling);
  const results = rows.map((fields, index): Quote => {
    const [reference, gpu, count, hours, currency, hourly, fee, utc] = fields;
    const id = index + 1;
    if (fields.length !== 8) return { id, reference: "", reason: "Use all eight columns, separated by |." };
    if (!reference || reference === "?" || [...reference].length > 80 || /[\p{Cc}\p{Bidi_Control}]/u.test(reference))
      return { id, reference: "", reason: "Use a public reference of 1–80 characters without control characters." };
    const exclude = (reason: string) => ({ id, reference, reason });
    if (references.indexOf(references[index]) !== references.lastIndexOf(references[index])) return exclude("Duplicate reference.");
    if (!gpus.some((model) => model === gpu.toUpperCase()) || !validCount(count) || !validHours(hours))
      return exclude("Unknown GPU, count or fixed term.");
    if (currency.toUpperCase() !== "USD") return exclude("Only USD quotes can be compared.");
    const rate = cents(hourly), fees = cents(fee);
    if (!rate) return exclude("Enter a positive hourly VM price with up to two decimals.");
    if (fees === null) return exclude("Confirm total fees. Enter 0 only if there are none.");
    const expiry = Date.parse(utc);
    if (!/^\d{4}-\d\d-\d\dT\d\d:\d\dZ$/.test(utc) || !Number.isFinite(expiry)
      || new Date(expiry).toISOString() !== utc.slice(0, -1) + ":00.000Z")
      return exclude("Use a valid UTC expiry, YYYY-MM-DDTHH:mmZ.");
    if (expiry <= now) return exclude("Expired. Get a fresh quote.");
    if (!limit || requestIssue(draft)) return exclude("Complete the request first.");
    if (gpu.toUpperCase() !== draft.gpu || count !== draft.count || hours !== draft.hours)
      return exclude("GPU, count or duration differs from your request.");
    const total = rate * Number(hours) + fees;
    const detail = usd(rate) + "/h × " + hours + " h + " + usd(fees) + " fees · expires " + utc;
    const gpuModel = gpu.toUpperCase() as typeof gpus[number];
    return {
      id, reference, total, detail, expiry, reason: total > limit ? "Over budget." : null,
      rateCents: rate, feeCents: fees, termHours: Number(hours), gpuCount: Number(count), gpuModel,
    };
  });
  const rank = (q: Quote) => q.reason ? Infinity : q.total!;
  return results.sort((a, b) => rank(a) - rank(b) || a.id - b.id);
}

export function brief(draft: Draft, quotes: Quote[]) {
  if (requestIssue(draft)) return "";
  return [
    "Review only. One fixed-term Arkhai SCM VM, " + draft.count + " × " + draft.gpu + ", " + draft.hours
      + " h, no renewal. Limit " + usd(cents(draft.ceiling)!) + " including fees.",
    ...quotes.filter((q) => !q.reason).map((q) => "Row " + q.id + (q.id === draft.review ? " (under review)" : "")
      + " · " + usd(q.total!) + " total · " + q.detail),
    "Check the math and flag missing evidence for fees, delivery, preemption and settlement. Use only supplied public data. Do not contact anyone, agree, pay or request access.",
    "Return up to three quotes, one per line. Use ? for unknowns, USD per whole VM and YYYY-MM-DDTHH:mmZ for expiry. Never invent quotes.",
    quoteFormat,
  ].join("\n");
}
