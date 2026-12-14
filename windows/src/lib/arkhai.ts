export const tabs = ["Market", "My deals", "Sell", "Agents & activity"] as const;
export const gpus = ["H200", "H100", "B200", "A100"] as const;
export const quoteFormat = "Reference | GPU | Count | Hours | Currency | VM/hour | Total fees | Expiry UTC";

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
export const usd = (cents: number) => money.format(cents / 100);

// Even the largest full-VM rate × term plus all fees fits in exact integer cents.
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

export interface AlkahestDealDto {
  dealId: string;
  reference: string;
  gpu: string;
  gpuCount: number;
  hours: number;
  totalCents: number;
  capU256Hex: string;
  reclaimDeadlineUtc: string;
  approvalDigestA: string;
  approvalDigestB: string;
  stage: string;
  stepAApprovedAtUtc?: string | null;
  hardwareReport?: HardwareTruthReportDto | null;
  receipt?: DealReceiptDto | null;
}

export interface AgentDealProposalDto {
  proposalId: string;
  callerLabel: string;
  reference: string;
  gpu: string;
  gpuCount: number;
  hours: number;
  totalCents: number;
  rationale: string;
  status: string;
}

export interface ArkhaiSnapshotDto {
  posture: { summary: string };
  deals: AlkahestDealDto[];
  proposals: AgentDealProposalDto[];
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

// Never insert seller names, raw quote text, project metadata or account details into a prompt.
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
