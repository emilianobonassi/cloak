/** Pure Yukon DTOs, offline storage helpers, 5-trial math, and guarded agent command builder for Windows & Linux. */

export interface YukonObjective { name: string; direction: string; }
export interface YukonDetailLine { text: string; mono: boolean; }

export interface YukonTrack {
  id: string; name: string; status: string; title: string; requirements: string; measure: string; evalKey: string;
  challengeId?: string | null; page?: string | null; pilot?: string | null; description?: string | null;
  sourceUrl?: string | null; closesAt?: string | null; crypto: boolean; linuxRequired: boolean; canInspect: boolean;
  editablePaths?: string[] | null; objectives?: YukonObjective[] | null; maxSubmissionBytes?: number | null;
  bestScoreValue?: number | null; higherIsBetter?: boolean | null; summaryLines: string[]; ruleLines: YukonDetailLine[];
}

export interface YukonReceipt {
  id: string; benchmarkId: string; solver: string; decision: string; details: YukonDetailLine[];
  solverAccountId?: string | null; createdAt?: string | null; promotionStatus?: string | null;
  score?: string | null; scoreValue?: number | null; claimedScoreText?: string | null;
  objectiveValues?: number[]; isAccepted?: boolean;
  submittedRev?: string | null; evaluatedRev?: string | null; promotedRev?: string | null;
}

export interface YukonFrontierPoint {
  id: string; solver: string; createdAt?: string | null;
  scoreText: string; scoreValue: number; isRecord: boolean; promoted: boolean;
}

export interface YukonParetoPoint {
  id: string; solver: string; x: number; y: number; onFrontier: boolean; promoted: boolean;
}

export interface YukonLeaderboard {
  leaderIds: string[]; unrankedReason?: string | null; evalKey: string;
  frontier: YukonFrontierPoint[]; paretoPoints: YukonParetoPoint[];
}

export type YukonReply =
  | { kind: "catalog"; tracks: YukonTrack[]; fetchedAt: string }
  | { kind: "history"; trackId: string; submissions: YukonReceipt[]; leaderboard: YukonLeaderboard; fetchedAt: string }
  | { kind: "guidance"; content: string }
  | { kind: "cancelled" }
  | { kind: "rateLimited"; retryAfterSecs: number; message: string };

export interface YukonPreflightFinding { path: string; line: number; kind: string; }
export interface YukonPreflightReply { findings: YukonPreflightFinding[]; scrubbedNotes?: string | null; scrubbedCount: number; }
export interface YukonCheckoutEntry { id: string; digest: string; bytes: number; binary: boolean; executable: boolean | null; }
export interface YukonCheckoutInspectReply {
  inspectedAt: string; scopeLabel: string; manifestSha256?: string | null; manifestVerified: boolean;
  totalBytes: number; files: YukonCheckoutEntry[]; preflightFindings: YukonPreflightFinding[];
}

export interface YukonSubmissionOp {
  opId: string;
  createdAt: string;
  updatedAt: string;
  phase: string;
  proposedBy: string;
  trackId: string;
  trackName: string;
  trackTitle: string;
  scopeLabel: string;
  manifestVerified: boolean;
  totalBytes: number;
  files: YukonCheckoutEntry[];
  model?: string | null;
  harness?: string | null;
  publicNote: string;
  candidateSha256: string;
  approval?: { expiresAtRfc3339: string } | null;
  approvalDigest?: string | null;
  dispatchCount: number;
  remoteSubmissionId?: string | null;
  officialScore?: string | null;
  promotionStatus?: string | null;
  statusNote?: string | null;
  nativeCliSubmitEnabled: boolean;
}

export interface YukonObservedAttribution {
  requestCount: number;
  models: string[];
  routes: string[];
  promptTokens: number;
  completionTokens: number;
  costMicroUsd: number;
  secretsBlocked: number;
}

export function summarizeDoorAttribution(
  entries: ReadonlyArray<{ appName: string; route: string; model: string; promptTokens?: number; completionTokens?: number; costMicroUsd?: number; secretsBlocked?: number }>,
  agentCli: string,
): YukonObservedAttribution {
  const needle = agentCli.trim().toLowerCase();
  const matched = needle
    ? entries.filter((e) => e.appName.toLowerCase().includes(needle))
    : [];
  const models = Array.from(new Set(matched.map((e) => e.model.trim()).filter(Boolean)));
  const routes = Array.from(new Set(matched.map((e) => e.route.trim()).filter(Boolean)));
  let promptTokens = 0, completionTokens = 0, costMicroUsd = 0, secretsBlocked = 0;
  for (const e of matched) {
    promptTokens += Math.max(0, Math.trunc(e.promptTokens ?? 0));
    completionTokens += Math.max(0, Math.trunc(e.completionTokens ?? 0));
    costMicroUsd += Math.max(0, Math.trunc(e.costMicroUsd ?? 0));
    secretsBlocked += Math.max(0, Math.trunc(e.secretsBlocked ?? 0));
  }
  return { requestCount: matched.length, models, routes, promptTokens, completionTokens, costMicroUsd, secretsBlocked };
}

export type YukonExperimentStatus = "Planned" | "Running" | "Dead end" | "Frontier win" | "Promoted";
export type YukonLens = "profiler" | "transfer" | "systems" | "contrarian";

export interface YukonExperiment {
  id: string; createdAt: string; lens: YukonLens; hypothesis: string; targetFile: string;
  baselineMs?: number | null; trialsMs: number[]; status: YukonExperimentStatus; notes: string;
}

export interface YukonPinnedReceipt { receipt: YukonReceipt; savedAt: string; lastSeenAt: string; missingSince?: string | null; }
export interface YukonTrackState {
  history?: { submissions: YukonReceipt[]; leaderboard: YukonLeaderboard };
  resultsDate?: string; savedReceipt?: YukonPinnedReceipt;
  inspections: YukonCheckoutInspectReply[]; experiments: YukonExperiment[];
}
export interface YukonCache { tracks: YukonTrack[]; catalogDate?: string; selectedId?: string; byTrack: Record<string, YukonTrackState>; }

export const YUKON_LENSES: ReadonlyArray<{ id: YukonLens; label: string }> = [
  { id: "profiler", label: "Lens A · Profiler" }, { id: "transfer", label: "Lens B · Paper Transfer" },
  { id: "systems", label: "Lens C · Systems Hot Path" }, { id: "contrarian", label: "Lens D · Contrarian / MTP" },
];
export const YUKON_STATUSES: readonly YukonExperimentStatus[] = ["Planned", "Running", "Dead end", "Frontier win", "Promoted"];
export const YUKON_CACHE_KEY = "cloak.yukon.v1";
export const emptyCache = (): YukonCache => ({ tracks: [], byTrack: {} });
export const emptyTrackState = (): YukonTrackState => ({ inspections: [], experiments: [] });

export function readYukonCache(): YukonCache {
  try {
    const raw = localStorage.getItem(YUKON_CACHE_KEY);
    if (!raw) return emptyCache();
    const p = JSON.parse(raw) as Partial<YukonCache>;
    return {
      tracks: Array.isArray(p.tracks) ? p.tracks : [], catalogDate: typeof p.catalogDate === "string" ? p.catalogDate : undefined,
      selectedId: typeof p.selectedId === "string" ? p.selectedId : undefined, byTrack: p.byTrack && typeof p.byTrack === "object" ? p.byTrack : {},
    };
  } catch { return emptyCache(); }
}
export function writeYukonCache(cache: YukonCache): boolean { try { localStorage.setItem(YUKON_CACHE_KEY, JSON.stringify(cache)); return true; } catch { return false; } }
export const validTrials = (samples: number[]): number[] => samples.filter((n) => Number.isFinite(n) && n > 0).sort((a, b) => a - b);
export function medianMs(samples: number[]): number | null {
  const sorted = validTrials(samples), mid = Math.floor(sorted.length / 2);
  return !sorted.length ? null : sorted.length % 2 === 0 ? (sorted[mid - 1] + sorted[mid]) / 2 : sorted[mid];
}

export function trackStateLabel(track: YukonTrack, nowMs: number): string {
  const closes = track.closesAt ? Date.parse(track.closesAt) : NaN;
  if (track.status === "closed" || (Number.isFinite(closes) && closes > 0 && closes <= nowMs)) return "Closed";
  if (track.status === "open" && (!track.closesAt || (Number.isFinite(closes) && closes > 0))) return "Open";
  if (track.status === "paused" || track.status === "failed") return track.status[0].toUpperCase() + track.status.slice(1);
  const cleaned = track.status.replace(/\s+/g, " ").trim();
  return cleaned ? `Unknown · ${cleaned}` : "Unknown";
}

export function trackMatches(track: YukonTrack, rawQuery: string): boolean {
  const q = rawQuery.trim();
  if (!q) return true;
  const low = q.toLowerCase();
  if (track.id.toLowerCase() === low || track.challengeId?.toLowerCase() === low) return true;
  if (/^https?:\/\//i.test(q)) {
    try {
      const u = new URL(q), segs = u.pathname.split("/").filter(Boolean);
      return u.protocol === "https:" && (u.hostname === "yukon.org" || u.hostname === "www.yukon.org")
        && segs.length === 1 && track.page === segs[0].toLowerCase() && !u.search && !u.hash;
    } catch { return false; }
  }
  return q.includes("/") ? track.name === q : track.title.toLowerCase().includes(low) || track.name.toLowerCase().includes(low);
}

export function receiptMatches(receipt: YukonReceipt, rawQuery: string): boolean {
  const q = rawQuery.trim().toLowerCase();
  return !q || receipt.id.toLowerCase().includes(q) || receipt.solver.toLowerCase().includes(q) || receipt.solverAccountId?.toLowerCase() === q;
}

export function diffInspections(curr: YukonCheckoutInspectReply, prev: YukonCheckoutInspectReply) {
  const old = new Map(prev.files.map((f) => [f.id, f]));
  let added = 0, changed = 0, removed = 0;
  for (const f of curr.files) {
    const p = old.get(f.id);
    if (!p) added += 1;
    else if (p.digest !== f.digest || p.bytes !== f.bytes || p.binary !== f.binary || p.executable !== f.executable) changed += 1;
  }
  const currIds = new Set(curr.files.map((f) => f.id));
  for (const k of old.keys()) if (!currIds.has(k)) removed += 1;
  return { added, changed, removed, byteDelta: curr.totalBytes - prev.totalBytes };
}

export const safeShellLine = (raw: string, limit = 120): string => raw.replace(/[\x00-\x1f\x7f]/g, " ").trim().slice(0, limit);
const shSingleQuote = (raw: string): string => `'${raw.replace(/'/g, `'"'"'`)}'`;
const psDoubleQuote = (raw: string): string => `"${raw.replace(/[`"$]/g, "`$&")}"`;

export function buildGuardedAgentCommand(opts: { track: YukonTrack; agent: string; lens: YukonLens; doorPort: number; platform: "windows" | "macos" | "linux"; apiKey?: string }): string {
  const safeAgent = ["claude", "codex", "opencode", "pi"].includes(opts.agent) ? opts.agent : "claude";
  const bench = safeShellLine(opts.track.name, 120), title = safeShellLine(opts.track.title, 120), key = safeShellLine(opts.apiKey || "<cloak-app-key>", 200) || "<cloak-app-key>";
  const header = `# Copy-only guarded Cloak Incognito research command (never auto-run by Cloak)\n# Track: ${title} (${opts.track.id.toLowerCase()}) · Lens: ${opts.lens} · trace_capture=off`;
  if (opts.platform === "windows") {
    const psKey = psDoubleQuote(key);
    return [header, `$env:ANTHROPIC_BASE_URL="http://127.0.0.1:${opts.doorPort}"`, `$env:OPENAI_BASE_URL="http://127.0.0.1:${opts.doorPort}/v1"`, `$env:ANTHROPIC_API_KEY=${psKey}; $env:OPENAI_API_KEY=${psKey}`, `$env:CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1"`, `# Review editablePaths and Daily Spend Cap in Cloak before running ${safeAgent} against ${bench}`].join("\n");
  }
  const shKey = shSingleQuote(key);
  return `${header}\nANTHROPIC_BASE_URL=http://127.0.0.1:${opts.doorPort} OPENAI_BASE_URL=http://127.0.0.1:${opts.doorPort}/v1 ANTHROPIC_API_KEY=${shKey} OPENAI_API_KEY=${shKey} CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1 ${shSingleQuote(safeAgent)} # benchmark=${shSingleQuote(bench)}`;
}

export function buildDraftText(opts: {
  kind: "Submission note" | "GitHub Discussion draft" | "Track research brief";
  track: YukonTrack;
  experiment?: YukonExperiment;
  receipt?: YukonReceipt;
  deadEnds: YukonExperiment[];
  attribution?: YukonObservedAttribution;
}): string {
  const unit = opts.track.pilot === "arm" || opts.track.pilot === "x86" ? " ms" : "";
  const lines = [`## Yukon ${opts.kind} — ${opts.track.title}`, `- Benchmark: \`${opts.track.name}\` (\`${opts.track.id.toLowerCase()}\`)`, `- Metric: ${opts.track.measure}`];
  if (opts.experiment) {
    const { lens, status, hypothesis, targetFile, trialsMs, notes } = opts.experiment, med = medianMs(trialsMs);
    lines.push(`- Lens: ${lens} · Status: ${status}`, `- Hypothesis: ${hypothesis}`);
    if (targetFile) lines.push(`- Target path: \`${targetFile}\``);
    if (med !== null) lines.push(`- Local dev estimate (UNVERIFIED, ${validTrials(trialsMs).length} trials): ${med.toFixed(3)}${unit} p50`);
    if (notes) lines.push(`- Notes: ${notes}`);
  }
  if (opts.receipt) {
    const { id, decision, score, claimedScoreText, evaluatedRev, submittedRev } = opts.receipt;
    lines.push(`- Receipt: \`${id.toLowerCase()}\` · Decision: ${decision} · Official score: ${score ?? "Unavailable"}`);
    if (claimedScoreText) lines.push(`- Claimed score: ${claimedScoreText}`);
    if (evaluatedRev ?? submittedRev) lines.push(`- Revision: \`${evaluatedRev ?? submittedRev}\``);
  }
  if (opts.deadEnds.length > 0) lines.push("- Dead ends falsified:", ...opts.deadEnds.slice(0, 5).map((d) => `  - [${d.lens}] ${d.hypothesis}`));
  if (opts.attribution && opts.attribution.requestCount > 0) {
    const usd = (opts.attribution.costMicroUsd / 1_000_000).toFixed(4);
    const modelStr = opts.attribution.models.length > 0 ? opts.attribution.models.join(", ") : "Unknown";
    const routeStr = opts.attribution.routes.length > 0 ? opts.attribution.routes.join(", ") : "Unobserved";
    lines.push(`- Observed via Cloak Incognito (this session): model=${modelStr}; route=${routeStr}; requests=${opts.attribution.requestCount}; tokens=${opts.attribution.promptTokens + opts.attribution.completionTokens}; spend=$${usd}; secretsBlocked=${opts.attribution.secretsBlocked}`);
  } else {
    lines.push("- Actual solver model: Unknown (no Cloak Incognito traffic observed this session)");
  }
  lines.push("- Trace capture: Unknown (Cloak does not invoke the Yukon CLI)");
  return lines.join("\n");
}
