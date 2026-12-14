import type { Chat } from "./chatHistory";
import type { CloudProviderTab } from "./navigation";
import { platformLabel, type CloakPlatform } from "./platform.ts";

export type CloakShareSphere = "local" | "cloud" | "work" | "connectedApps" | "regents" | "pqai";
export type CloakShareProviderId = Exclude<CloudProviderTab, "wallets">;

export const LOCAL_TOKEN_LEDGER_KEY = "cloak.localCloudTokenLedger.v1";
export const LOCAL_TOKEN_LEDGER_TOOLTIP =
  "Lifetime tokens are counted locally on this device only and never leave your computer unless you choose to share.";

export interface CloudProviderTokenTotals {
  inputTokens: number;
  outputTokens: number;
  requestCount: number;
  lastModel: string | null;
}

export interface CloakShareMetric {
  label: string;
  value: string;
}

export interface CloakShareArtifact {
  id: string;
  sphere: CloakShareSphere;
  platform: CloakPlatform;
  providerId?: CloakShareProviderId;
  accentHex: string;
  eyebrow: string;
  title: string;
  subtitle: string;
  heroValue: string;
  heroLabel: string;
  heroNumericTarget?: number;
  metrics: CloakShareMetric[];
  privacyNote: string;
  shareUrl: string;
  defaultPostText: string;
  fileStem: string;
}

const CROWN_BLOCKS: ReadonlyArray<readonly [number, number]> = [
  [0, 0], [72, 0], [144, 0],
  [0, 36], [36, 36], [72, 36], [108, 36], [144, 36],
  [0, 72], [36, 72], [72, 72], [108, 72], [144, 72],
];

const PROVIDER_ACCENTS: Record<CloakShareProviderId, string> = {
  zkapi: "#60A5FA",
  near: "#34D399",
  phala: "#CDFA50",
  boundless: "#38BDF8",
  venice: "#F97316",
  surplus: "#FBBF24",
  chutes: "#A78BFA",
  orbio: "#2DD4BF",
  opengradient: "#818CF8",
  prime_inference: "#60A5FA",
  openrouter: "#94A3B8",
  engy: "#F5511E",
  deepinfra: "#6F7EFF",
  akashml: "#F87171",
};

const ROUTE_TO_PROVIDER: Record<string, CloakShareProviderId> = {
  zkapi: "zkapi",
  near: "near",
  phala: "phala",
  tempo: "boundless",
  boundless: "boundless",
  venice: "venice",
  surplus: "surplus",
  chutes: "chutes",
  orbio: "orbio",
  orbio_incognito: "orbio",
  orbio_gateway: "orbio",
  opengradient: "opengradient",
  opengradient_private: "opengradient",
  opengradient_verified: "opengradient",
  prime_inference: "prime_inference",
  openrouter: "openrouter",
  engy: "engy",
  deepinfra: "deepinfra",
  akashml: "akashml",
};

const SECRET_AND_PATH_PATTERNS: ReadonlyArray<RegExp> = [
  /\b(?:sk|pk|rk)-[A-Za-z0-9_-]{12,}\b/g,
  /\b(?:ghp|gho|github_pat)_[A-Za-z0-9_-]{12,}\b/g,
  /\bxox[baprs]-[A-Za-z0-9_-]{10,}\b/g,
  /\bAKIA[0-9A-Z]{16}\b/g,
  /\bAIza[0-9A-Za-z_-]{20,}\b/g,
  /-----BEGIN [A-Z ]+PRIVATE KEY-----[\s\S]*?-----END [A-Z ]+PRIVATE KEY-----/g,
  /\b0x[a-fA-F0-9]{64}\b/g,
  /(?:\/Users\/|\/home\/|[A-Za-z]:\\Users\\)[^\s"'`]+/g,
];

const PRIVATE_FUNDS_FORBIDDEN = /\b(?:railgun|privacy\s*pools?|shielded\s+balance|zcash\s+balance|seed\s+phrase|mnemonic|0zk[a-z0-9]{10,})\b/gi;

export function canonicalShareProviderId(routeOrId: string): CloakShareProviderId | null {
  return ROUTE_TO_PROVIDER[routeOrId.toLowerCase()] ?? null;
}

export function sanitizeShareText(raw: string): string {
  let out = raw;
  for (const rx of SECRET_AND_PATH_PATTERNS) out = out.replace(rx, "[redacted]");
  out = out.replace(PRIVATE_FUNDS_FORBIDDEN, "[private]");
  return out.replace(/\s+\n/g, "\n").trim();
}

export function cleanShareUrl(raw: string): string {
  try {
    const parsed = new URL(raw);
    if (parsed.protocol !== "https:" || (parsed.hostname !== "regents.sh" && !parsed.hostname.endsWith(".regents.sh"))) {
      return "https://regents.sh/cloak";
    }
    for (const key of [...parsed.searchParams.keys()]) {
      if (/^(?:utm_|fbclid|gclid|ref|mc_)/i.test(key)) parsed.searchParams.delete(key);
    }
    return parsed.toString();
  } catch {
    return "https://regents.sh/cloak";
  }
}

export function buildXIntentUrl(postText: string, shareUrl?: string): string {
  const safeText = sanitizeShareText(postText);
  const url = new URL("https://x.com/intent/tweet");
  url.searchParams.set("text", safeText);
  if (shareUrl) url.searchParams.set("url", cleanShareUrl(shareUrl));
  return url.toString();
}

export function cloakAppPlatformFooter(platform: CloakPlatform): string {
  return `Cloak app on ${platformLabel(platform)}`;
}

export function formatCompactTokens(tokens: number): string {
  const n = Math.max(0, Math.round(tokens));
  if (n >= 1_000_000_000) return `${(n / 1_000_000_000).toFixed(2).replace(/\.00$/, "")}B`;
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1).replace(/\.0$/, "")}M`;
  if (n >= 10_000) return `${(n / 1_000).toFixed(1).replace(/\.0$/, "")}K`;
  return n.toLocaleString("en-US");
}

export function hydrateCloudProviderTokens(
  chats: ReadonlyArray<Chat>,
  stored: Partial<Record<CloakShareProviderId, CloudProviderTokenTotals>> = {},
): Record<CloakShareProviderId, CloudProviderTokenTotals> {
  const live: Partial<Record<CloakShareProviderId, CloudProviderTokenTotals>> = {};
  for (const chat of chats) {
    for (const msg of chat.messages) {
      if (msg.role !== "assistant") continue;
      const pid = canonicalShareProviderId(msg.route);
      if (!pid) continue;
      const prev = live[pid] ?? { inputTokens: 0, outputTokens: 0, requestCount: 0, lastModel: null };
      const inTok = msg.tokens?.input ?? msg.usageReceipt?.promptTokens ?? 0;
      const outTok = msg.tokens?.output ?? Math.max(0, (msg.usageReceipt?.totalTokens ?? 0) - inTok);
      live[pid] = {
        inputTokens: prev.inputTokens + Math.max(0, Math.trunc(inTok)),
        outputTokens: prev.outputTokens + Math.max(0, Math.trunc(outTok)),
        requestCount: prev.requestCount + 1,
        lastModel: msg.model || prev.lastModel,
      };
    }
  }
  const merged = {} as Record<CloakShareProviderId, CloudProviderTokenTotals>;
  for (const pid of Object.keys(PROVIDER_ACCENTS) as CloakShareProviderId[]) {
    const s = stored[pid];
    const l = live[pid];
    merged[pid] = {
      inputTokens: Math.max(s?.inputTokens ?? 0, l?.inputTokens ?? 0),
      outputTokens: Math.max(s?.outputTokens ?? 0, l?.outputTokens ?? 0),
      requestCount: Math.max(s?.requestCount ?? 0, l?.requestCount ?? 0),
      lastModel: l?.lastModel ?? s?.lastModel ?? null,
    };
  }
  return merged;
}

export function loadLocalTokenLedger(): Partial<Record<CloakShareProviderId, CloudProviderTokenTotals>> {
  try {
    if (typeof localStorage === "undefined") return {};
    const raw = localStorage.getItem(LOCAL_TOKEN_LEDGER_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw) as unknown;
    return parsed && typeof parsed === "object" ? (parsed as Partial<Record<CloakShareProviderId, CloudProviderTokenTotals>>) : {};
  } catch {
    return {};
  }
}

export function syncLocalTokenLedger(chats: ReadonlyArray<Chat>): Record<CloakShareProviderId, CloudProviderTokenTotals> {
  const merged = hydrateCloudProviderTokens(chats, loadLocalTokenLedger());
  try {
    if (typeof localStorage !== "undefined") localStorage.setItem(LOCAL_TOKEN_LEDGER_KEY, JSON.stringify(merged));
  } catch {
    // Ignore quota/private-mode storage errors; ledger stays in memory.
  }
  return merged;
}

export function buildCloudProviderShareArtifact(opts: {
  providerId: CloakShareProviderId;
  providerName: string;
  railSummary: string;
  privacyLabels: string[];
  totals: CloudProviderTokenTotals;
  platform: CloakPlatform;
}): CloakShareArtifact {
  const totalTokens = opts.totals.inputTokens + opts.totals.outputTokens;
  const osName = platformLabel(opts.platform);
  const privacyLine = opts.privacyLabels.slice(0, 3).join(" · ") || "Private Cloud";
  const heroValue = totalTokens > 0 ? `${formatCompactTokens(totalTokens)} tokens` : "Configured";
  const postLead = totalTokens > 0
    ? `${formatCompactTokens(totalTokens)} lifetime tokens routed through ${opts.providerName} via Cloak on ${osName}.`
    : `Running ${opts.providerName} through Regents Cloak on ${osName} (${privacyLine}).`;
  return {
    id: `cloud-${opts.providerId}`,
    sphere: "cloud",
    platform: opts.platform,
    providerId: opts.providerId,
    accentHex: PROVIDER_ACCENTS[opts.providerId],
    eyebrow: `CLOUD AI · ${privacyLine.toUpperCase()}`,
    title: opts.providerName,
    subtitle: sanitizeShareText(opts.railSummary),
    heroValue,
    heroLabel: totalTokens > 0 ? "LIFETIME TOKENS (COUNTED LOCALLY ONLY)" : "PRIVATE CLOUD PROVIDER",
    heroNumericTarget: totalTokens > 0 ? totalTokens : undefined,
    metrics: [
      { label: "INPUT", value: formatCompactTokens(opts.totals.inputTokens) },
      { label: "OUTPUT", value: formatCompactTokens(opts.totals.outputTokens) },
      { label: "REQUESTS", value: opts.totals.requestCount.toLocaleString("en-US") },
      { label: "PROTECTION", value: opts.privacyLabels[0] ?? "Local Shield" },
    ],
    privacyNote: LOCAL_TOKEN_LEDGER_TOOLTIP,
    shareUrl: "https://regents.sh/cloak",
    defaultPostText: sanitizeShareText(`${postLead} Local-only token count, zero prompts shared.`),
    fileStem: `cloak-cloud-${opts.providerId}`,
  };
}

export function buildPrivacyShieldShareArtifact(opts: {
  blockedCount: number;
  redactedCount: number;
  totalCount: number;
  platform: CloakPlatform;
}): CloakShareArtifact {
  const osName = platformLabel(opts.platform);
  const protectedTotal = opts.blockedCount + opts.redactedCount;
  return {
    id: "connected-apps-shield",
    sphere: "connectedApps",
    platform: opts.platform,
    accentHex: "#34D399",
    eyebrow: "CONNECTED APPS · PRIVACY SHIELD",
    title: "Local Secret & PII Shield",
    subtitle: "Aggregate counts only — zero prompts, secrets, or paths included.",
    heroValue: `${protectedTotal.toLocaleString("en-US")} protected`,
    heroLabel: "INTERCEPTED BEFORE LEAVING THIS DEVICE",
    heroNumericTarget: protectedTotal > 0 ? protectedTotal : undefined,
    metrics: [
      { label: "BLOCKED", value: opts.blockedCount.toLocaleString("en-US") },
      { label: "REDACTED", value: opts.redactedCount.toLocaleString("en-US") },
      { label: "EVENTS", value: opts.totalCount.toLocaleString("en-US") },
      { label: "MODE", value: "Local First" },
    ],
    privacyNote: "Only aggregate shield counters are shown. Secret values, prompts, and connected app details never leave this device.",
    shareUrl: "https://regents.sh/cloak",
    defaultPostText: sanitizeShareText(
      `Regents Cloak Privacy Shield on ${osName}: ${opts.blockedCount.toLocaleString("en-US")} blocked, ${opts.redactedCount.toLocaleString("en-US")} redacted before leaving my device.`,
    ),
    fileStem: "cloak-privacy-shield",
  };
}

function easeOutCubic(t: number): number {
  const x = Math.max(0, Math.min(1, t));
  return 1 - Math.pow(1 - x, 3);
}

function drawRoundedRect(ctx: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, r: number) {
  ctx.beginPath();
  ctx.roundRect(x, y, w, h, r);
}

export function renderShareCardToCanvas(
  ctx: CanvasRenderingContext2D,
  w: number,
  h: number,
  artifact: CloakShareArtifact,
  progress = 1,
  logoImg?: HTMLImageElement | null,
) {
  const p = easeOutCubic(progress);
  const portrait = h > w;
  const pad = Math.round(w * 0.06);

  // Obsidian matte background
  ctx.fillStyle = "#111110";
  ctx.fillRect(0, 0, w, h);

  // Subtle top-left accent glow
  const glow = ctx.createRadialGradient(pad + 120, pad + 80, 10, pad + 120, pad + 80, w * 0.65);
  glow.addColorStop(0, `${artifact.accentHex}29`);
  glow.addColorStop(1, "rgba(17,17,16,0)");
  ctx.fillStyle = glow;
  ctx.fillRect(0, 0, w, h);

  // Outer hair-border frame
  ctx.strokeStyle = "rgba(245,245,242,0.12)";
  ctx.lineWidth = 2;
  drawRoundedRect(ctx, 20, 20, w - 40, h - 40, 24);
  ctx.stroke();

  // Header: Provider vector logo tile + eyebrow + title
  const headerY = pad + (portrait ? 28 : 10);
  const tileSize = portrait ? 88 : 68;
  ctx.fillStyle = "#181817";
  drawRoundedRect(ctx, pad, headerY, tileSize, tileSize, 18);
  ctx.fill();
  ctx.strokeStyle = `${artifact.accentHex}66`;
  ctx.lineWidth = 2;
  ctx.stroke();

  if (logoImg && logoImg.complete && logoImg.naturalWidth > 0) {
    const inset = Math.round(tileSize * 0.22);
    ctx.drawImage(logoImg, pad + inset, headerY + inset, tileSize - inset * 2, tileSize - inset * 2);
  } else {
    ctx.fillStyle = artifact.accentHex;
    ctx.font = `700 ${Math.round(tileSize * 0.42)}px -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif`;
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    ctx.fillText(artifact.title.slice(0, 2).toUpperCase(), pad + tileSize / 2, headerY + tileSize / 2 + 1);
    ctx.textAlign = "left";
    ctx.textBaseline = "alphabetic";
  }

  const textX = pad + tileSize + 24;
  ctx.fillStyle = artifact.accentHex;
  ctx.font = `600 ${portrait ? 20 : 15}px ui-monospace, SFMono-Regular, Menlo, monospace`;
  ctx.fillText(artifact.eyebrow, textX, headerY + (portrait ? 26 : 20));

  ctx.fillStyle = "#F5F5F2";
  ctx.font = `700 ${portrait ? 48 : 36}px -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif`;
  ctx.fillText(artifact.title, textX, headerY + (portrait ? 78 : 58));

  // Hero stat + subtle animated progress curve
  const heroY = headerY + tileSize + (portrait ? 110 : 62);
  const displayHero = artifact.heroNumericTarget && progress < 0.99
    ? (artifact.sphere === "cloud"
      ? `${formatCompactTokens(Math.round(artifact.heroNumericTarget * p))} tokens`
      : `${Math.round(artifact.heroNumericTarget * p).toLocaleString("en-US")} protected`)
    : artifact.heroValue;

  ctx.fillStyle = "rgba(245,245,242,0.56)";
  ctx.font = `600 ${portrait ? 19 : 14}px ui-monospace, SFMono-Regular, Menlo, monospace`;
  ctx.fillText(artifact.heroLabel, pad, heroY);

  ctx.fillStyle = "#F5F5F2";
  ctx.font = `800 ${portrait ? 94 : 68}px -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif`;
  ctx.fillText(displayHero, pad, heroY + (portrait ? 96 : 70));

  ctx.fillStyle = "rgba(245,245,242,0.68)";
  ctx.font = `400 ${portrait ? 24 : 18}px -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif`;
  ctx.fillText(artifact.subtitle.slice(0, portrait ? 62 : 76), pad, heroY + (portrait ? 138 : 102));

  // Trajectory sparkline (only render growth curve when real activity > 0; calm flat baseline at 0)
  const chartTop = heroY + (portrait ? 190 : 122);
  const chartH = portrait ? 240 : 88;
  const chartW = w - pad * 2;
  ctx.fillStyle = "rgba(255,255,255,0.03)";
  drawRoundedRect(ctx, pad, chartTop, chartW, chartH, 16);
  ctx.fill();
  ctx.strokeStyle = "rgba(245,245,242,0.08)";
  ctx.lineWidth = 1.5;
  ctx.stroke();

  if (artifact.heroNumericTarget && artifact.heroNumericTarget > 0) {
    const pts = 24;
    const drawn = Math.max(2, Math.round(pts * Math.max(0.08, p)));
    ctx.beginPath();
    for (let i = 0; i < drawn; i++) {
      const u = i / (pts - 1);
      const x = pad + 24 + u * (chartW - 48);
      const curve = Math.pow(u, 1.35) + Math.sin(u * Math.PI * 3) * 0.04 * (1 - u);
      const y = chartTop + chartH - 20 - Math.max(0, Math.min(1, curve)) * (chartH - 42);
      if (i === 0) ctx.moveTo(x, y);
      else ctx.lineTo(x, y);
    }
    ctx.strokeStyle = artifact.accentHex;
    ctx.lineWidth = portrait ? 4 : 3;
    ctx.stroke();
  } else {
    const baseY = chartTop + chartH * 0.68;
    ctx.beginPath();
    ctx.moveTo(pad + 24, baseY);
    ctx.lineTo(pad + chartW - 24, baseY);
    ctx.strokeStyle = "rgba(245,245,242,0.22)";
    ctx.lineWidth = 2;
    ctx.stroke();
    ctx.fillStyle = "rgba(245,245,242,0.48)";
    ctx.font = `500 ${portrait ? 18 : 13}px ui-monospace, SFMono-Regular, Menlo, monospace`;
    ctx.fillText("No local activity recorded yet", pad + 24, baseY - 12);
  }

  // Metric strip
  if (artifact.metrics.length > 0) {
    const stripY = chartTop + chartH + (portrait ? 48 : 24);
    const stripH = portrait ? 132 : 84;
    const colGap = 14;
    const colW = (chartW - colGap * (artifact.metrics.length - 1)) / artifact.metrics.length;
    artifact.metrics.forEach((m, idx) => {
      const cx = pad + idx * (colW + colGap);
      ctx.fillStyle = "rgba(255,255,255,0.035)";
      drawRoundedRect(ctx, cx, stripY, colW, stripH, 12);
      ctx.fill();
      ctx.strokeStyle = "rgba(245,245,242,0.08)";
      ctx.lineWidth = 1;
      ctx.stroke();

      ctx.fillStyle = "rgba(245,245,242,0.5)";
      ctx.font = `600 ${portrait ? 16 : 12}px ui-monospace, SFMono-Regular, Menlo, monospace`;
      ctx.fillText(m.label, cx + 16, stripY + (portrait ? 38 : 28));

      ctx.fillStyle = "#F5F5F2";
      ctx.font = `700 ${portrait ? 30 : 22}px -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif`;
      ctx.fillText(m.value, cx + 16, stripY + (portrait ? 86 : 60));
    });
  }

  // Footer brand band: authentic 13-block Regents Crown + "Cloak app on {Windows | Linux}"
  const footerY = h - pad - (portrait ? 54 : 30);
  ctx.strokeStyle = "rgba(245,245,242,0.10)";
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.moveTo(pad, footerY - (portrait ? 28 : 20));
  ctx.lineTo(w - pad, footerY - (portrait ? 28 : 20));
  ctx.stroke();

  const crownW = portrait ? 42 : 30;
  const crownScale = crownW / 178;
  const crownH = 106 * crownScale;
  const crownTop = footerY - crownH + 6;
  ctx.fillStyle = "#F5F5F2";
  for (const [bx, by] of CROWN_BLOCKS) {
    drawRoundedRect(ctx, pad + bx * crownScale, crownTop + by * crownScale, 34 * crownScale, 34 * crownScale, 2);
    ctx.fill();
  }

  ctx.fillStyle = "#F5F5F2";
  ctx.font = `600 ${portrait ? 26 : 19}px -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif`;
  ctx.fillText(cloakAppPlatformFooter(artifact.platform), pad + crownW + 14, footerY + 2);

  ctx.fillStyle = "rgba(245,245,242,0.52)";
  ctx.font = `500 ${portrait ? 22 : 16}px ui-monospace, SFMono-Regular, Menlo, monospace`;
  ctx.textAlign = "right";
  ctx.fillText("regents.sh/cloak", w - pad, footerY + 2);
  ctx.textAlign = "left";
}
