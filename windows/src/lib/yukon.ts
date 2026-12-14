/** Pure Yukon DTOs, offline storage helpers, 5-trial math, and guarded agent command builder for Windows & Linux. */

export interface YukonObjective { name: string; direction: string; }
export interface YukonDetailLine { text: string; mono: boolean; }

export interface YukonTrack {
  id: string;
  name: string;
  status: string;
  challengeId?: string | null;
  page?: string | null;
  pilot?: string | null;
  description?: string | null;
  sourceUrl?: string | null;
  closesAt?: string | null;
  crypto: boolean;
  linuxRequired: boolean;
  canInspect: boolean;
  editablePaths?: string[] | null;
  objectives?: YukonObjective[] | null;
  maxSubmissionBytes?: number | null;
  title: string;
  requirements: string;
  measure: string;
  evalKey: string;
  bestScoreValue?: number | null;
  higherIsBetter?: boolean | null;
  summaryLines: string[];
  ruleLines: YukonDetailLine[];
}

export interface YukonReceipt {
  id: string;
  benchmarkId: string;
  solverAccountId?: string | null;
  createdAt?: string | null;
  promotionStatus?: string | null;
  solver: string;
  decision: string;
  score?: string | null;
  scoreValue?: number | null;
  claimedScoreText?: string | null;
  objectiveValues?: number[];
  isAccepted?: boolean;
  submittedRev?: string | null;
  evaluatedRev?: string | null;
  promotedRev?: string | null;
  details: YukonDetailLine[];
}

export interface YukonFrontierPoint {
  id: string;
  solver: string;
  createdAt?: string | null;
  scoreText: string;
  scoreValue: number;
  isRecord: boolean;
  promoted: boolean;
}

export interface YukonParetoPoint {
  id: string;
  solver: string;
  x: number;
  y: number;
  onFrontier: boolean;
  promoted: boolean;
}

export interface YukonLeaderboard {
  leaderIds: string[];
  unrankedReason?: string | null;
  evalKey: string;
  frontier: YukonFrontierPoint[];
  paretoPoints: YukonParetoPoint[];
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
  inspectedAt: string;
  scopeLabel: string;
  manifestSha256?: string | null;
  manifestVerified: boolean;
  totalBytes: number;
  files: YukonCheckoutEntry[];
  preflightFindings: YukonPreflightFinding[];
}

export type YukonExperimentStatus = "Planned" | "Running" | "Dead end" | "Frontier win" | "Promoted";
export type YukonLens = "profiler" | "transfer" | "systems" | "contrarian";

export interface YukonExperiment {
  id: string;
  createdAt: string;
  lens: YukonLens;
  hypothesis: string;
  targetFile: string;
  baselineMs?: number | null;
  trialsMs: number[];
  status: YukonExperimentStatus;
  notes: string;
}

export interface YukonPinnedReceipt {
  receipt: YukonReceipt;
  savedAt: string;
  lastSeenAt: string;
  missingSince?: string | null;
}

export interface YukonTrackState {
  history?: { submissions: YukonReceipt[]; leaderboard: YukonLeaderboard };
  resultsDate?: string;
  savedReceipt?: YukonPinnedReceipt;
  inspections: YukonCheckoutInspectReply[];
  experiments: YukonExperiment[];
}

export interface YukonCache {
  tracks: YukonTrack[];
  catalogDate?: string;
  selectedId?: string;
  byTrack: Record<string, YukonTrackState>;
}

export const YUKON_LENSES: ReadonlyArray<{ id: YukonLens; label: string }> = [
  { id: "profiler", label: "Lens A · Profiler" },
  { id: "transfer", label: "Lens B · Paper Transfer" },
  { id: "systems", label: "Lens C · Systems Hot Path" },
  { id: "contrarian", label: "Lens D · Contrarian / MTP" },
];

export const YUKON_STATUSES: readonly YukonExperimentStatus[] = ["Planned", "Running", "Dead end", "Frontier win", "Promoted"];
export const YUKON_CACHE_KEY = "cloak.yukon.v1";

export const emptyCache = (): YukonCache => ({ tracks: [], byTrack: {} });
export const emptyTrackState = (): YukonTrackState => ({ inspections: [], experiments: [] });

export function readYukonCache(): YukonCache {
  try {
    const raw = localStorage.getItem(YUKON_CACHE_KEY);
    if (!raw) return emptyCache();
    const parsed = JSON.parse(raw) as Partial<YukonCache>;
    return {
      tracks: Array.isArray(parsed.tracks) ? parsed.tracks : [],
      catalogDate: typeof parsed.catalogDate === "string" ? parsed.catalogDate : undefined,
      selectedId: typeof parsed.selectedId === "string" ? parsed.selectedId : undefined,
      byTrack: parsed.byTrack && typeof parsed.byTrack === "object" ? parsed.byTrack : {},
    };
  } catch {
    return emptyCache();
  }
}

export function writeYukonCache(cache: YukonCache): boolean {
  try {
    localStorage.setItem(YUKON_CACHE_KEY, JSON.stringify(cache));
    return true;
  } catch {
    return false;
  }
}

export function validTrials(samples: number[]): number[] {
  return samples.filter((n) => Number.isFinite(n) && n > 0).sort((a, b) => a - b);
}

export function medianMs(samples: number[]): number | null {
  const sorted = validTrials(samples);
  if (sorted.length === 0) return null;
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 0 ? (sorted[mid - 1] + sorted[mid]) / 2 : sorted[mid];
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
      const u = new URL(q);
      const segs = u.pathname.split("/").filter(Boolean);
      return u.protocol === "https:" && (u.hostname === "yukon.org" || u.hostname === "www.yukon.org")
        && segs.length === 1 && track.page === segs[0].toLowerCase() && !u.search && !u.hash;
    } catch {
      return false;
    }
  }
  return q.includes("/") ? track.name === q : track.title.toLowerCase().includes(low) || track.name.toLowerCase().includes(low);
}

export function receiptMatches(receipt: YukonReceipt, rawQuery: string): boolean {
  const q = rawQuery.trim().toLowerCase();
  if (!q) return true;
  return receipt.id.toLowerCase().includes(q)
    || receipt.solver.toLowerCase().includes(q)
    || receipt.solverAccountId?.toLowerCase() === q;
}

export function diffInspections(curr: YukonCheckoutInspectReply, prev: YukonCheckoutInspectReply) {
  const old = new Map(prev.files.map((f) => [f.id, f]));
  let added = 0;
  let changed = 0;
  for (const f of curr.files) {
    const p = old.get(f.id);
    if (!p) added += 1;
    else if (p.digest !== f.digest || p.bytes !== f.bytes || p.binary !== f.binary || p.executable !== f.executable) changed += 1;
  }
  const currIds = new Set(curr.files.map((f) => f.id));
  let removed = 0;
  for (const k of old.keys()) if (!currIds.has(k)) removed += 1;
  return { added, changed, removed, byteDelta: curr.totalBytes - prev.totalBytes };
}

export function safeShellLine(raw: string, limit = 120): string {
  return raw.replace(/[\x00-\x1f\x7f]/g, " ").trim().slice(0, limit);
}

function shSingleQuote(raw: string): string {
  return `'${raw.replace(/'/g, `'"'"'`)}'`;
}

function psDoubleQuote(raw: string): string {
  return `"${raw.replace(/[`"$]/g, "`$&")}"`;
}

export function buildGuardedAgentCommand(opts: {
  track: YukonTrack;
  agent: string;
  lens: YukonLens;
  doorPort: number;
  platform: "windows" | "macos" | "linux";
  apiKey?: string;
}): string {
  const safeAgent = ["claude", "codex", "opencode", "pi"].includes(opts.agent) ? opts.agent : "claude";
  const bench = safeShellLine(opts.track.name, 120);
  const title = safeShellLine(opts.track.title, 120);
  const key = safeShellLine(opts.apiKey || "<cloak-app-key>", 200) || "<cloak-app-key>";
  const header = [
    "# Copy-only guarded Cloak Incognito research command (never auto-run by Cloak)",
    `# Track: ${title} (${opts.track.id.toLowerCase()}) · Lens: ${opts.lens} · trace_capture=off`,
  ].join("\n");
  if (opts.platform === "windows") {
    const psKey = psDoubleQuote(key);
    return [
      header,
      `$env:ANTHROPIC_BASE_URL="http://127.0.0.1:${opts.doorPort}"`,
      `$env:OPENAI_BASE_URL="http://127.0.0.1:${opts.doorPort}/v1"`,
      `$env:ANTHROPIC_API_KEY=${psKey}; $env:OPENAI_API_KEY=${psKey}`,
      `$env:CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1"`,
      `# Review editablePaths and Daily Spend Cap in Cloak before running ${safeAgent} against ${bench}`,
    ].join("\n");
  }
  const shKey = shSingleQuote(key);
  return [
    header,
    `ANTHROPIC_BASE_URL=http://127.0.0.1:${opts.doorPort} OPENAI_BASE_URL=http://127.0.0.1:${opts.doorPort}/v1 ANTHROPIC_API_KEY=${shKey} OPENAI_API_KEY=${shKey} CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1 ${shSingleQuote(safeAgent)} # benchmark=${shSingleQuote(bench)}`,
  ].join("\n");
}

export function buildDraftText(opts: {
  kind: "Submission note" | "GitHub Discussion draft" | "Track research brief";
  track: YukonTrack;
  experiment?: YukonExperiment;
  receipt?: YukonReceipt;
  deadEnds: YukonExperiment[];
}): string {
  const unit = opts.track.pilot === "arm" || opts.track.pilot === "x86" ? " ms" : "";
  const lines = [
    `## Yukon ${opts.kind} — ${opts.track.title}`,
    `- Benchmark: \`${opts.track.name}\` (\`${opts.track.id.toLowerCase()}\`)`,
    `- Metric: ${opts.track.measure}`,
  ];
  if (opts.experiment) {
    lines.push(`- Lens: ${opts.experiment.lens} · Status: ${opts.experiment.status}`);
    lines.push(`- Hypothesis: ${opts.experiment.hypothesis}`);
    if (opts.experiment.targetFile) lines.push(`- Target path: \`${opts.experiment.targetFile}\``);
    const med = medianMs(opts.experiment.trialsMs);
    if (med !== null) {
      lines.push(`- Local dev estimate (UNVERIFIED, ${validTrials(opts.experiment.trialsMs).length} trials): ${med.toFixed(3)}${unit} p50`);
    }
    if (opts.experiment.notes) lines.push(`- Notes: ${opts.experiment.notes}`);
  }
  if (opts.receipt) {
    lines.push(`- Receipt: \`${opts.receipt.id.toLowerCase()}\` · Decision: ${opts.receipt.decision} · Official score: ${opts.receipt.score ?? "Unavailable"}`);
    if (opts.receipt.claimedScoreText) lines.push(`- Claimed score: ${opts.receipt.claimedScoreText}`);
    const rev = opts.receipt.evaluatedRev ?? opts.receipt.submittedRev;
    if (rev) lines.push(`- Revision: \`${rev}\``);
  }
  if (opts.deadEnds.length > 0) {
    lines.push("- Dead ends falsified:");
    for (const dead of opts.deadEnds.slice(0, 5)) lines.push(`  - [${dead.lens}] ${dead.hypothesis}`);
  }
  lines.push("- Actual solver model: Unknown (unverified outside active Cloak Incognito session)");
  lines.push("- Trace capture: Unknown (Cloak does not invoke the Yukon CLI)");
  return lines.join("\n");
}
