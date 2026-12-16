// Polar geometry, hit-testing, SVG annular sector paths, and 6-sector Apps snapshot for Cloak's Radial Command Wheel.
import type { SecurityProfile } from "../types/cloak";
import { formatCount } from "./format.ts";
import type { RegentsSlug } from "./navigation.ts";

export type CommandWheelTint = "none" | "accent" | "green" | "amber" | "purple";
export type CommandWheelSector = "ask" | "local" | "cloud" | "private" | "work" | "regents";
export type WorkAppSlug = "taskmarket" | "yukon" | "arkhai" | "darkbloom" | "antseed";
export type RegentsAppSlug = Exclude<RegentsSlug, "gallery" | "today">;
export type CommandWheelActionId =
  | "quickBar" | "newLocalChat" | "newCloudChat" | "settings"
  | "localModels" | "localLibrary" | "localVoiceNotes" | "localMemory" | "localSecrets"
  | "cloudProviders" | "connectedApps" | "togglePauseApps" | "liveActivity" | "trustProofs"
  | "privateWallet" | "profileLocalOnly" | "profileAnonOnly" | "profileAllModes" | "scrubClipboard"
  | "workOverview" | `workApp:${WorkAppSlug}`
  | "regentsHome" | `regentsApp:${RegentsAppSlug}`;

export const COMMAND_WHEEL_SECTORS: readonly CommandWheelSector[] = [
  "ask", "local", "cloud", "private", "work", "regents",
];

export interface CommandWheelSectorMeta {
  id: CommandWheelSector;
  title: string;
  centerDegrees: number;
  mnemonic: string;
  usesRegentsLogo: boolean;
}

export const SECTOR_META: Record<CommandWheelSector, CommandWheelSectorMeta> = {
  ask: { id: "ask", title: "Ask", centerDegrees: -90, mnemonic: "a", usesRegentsLogo: false },
  local: { id: "local", title: "Local", centerDegrees: -30, mnemonic: "l", usesRegentsLogo: false },
  cloud: { id: "cloud", title: "Cloud", centerDegrees: 30, mnemonic: "c", usesRegentsLogo: false },
  private: { id: "private", title: "Private", centerDegrees: 90, mnemonic: "p", usesRegentsLogo: false },
  work: { id: "work", title: "Work", centerDegrees: 150, mnemonic: "w", usesRegentsLogo: false },
  regents: { id: "regents", title: "Regents", centerDegrees: -150, mnemonic: "r", usesRegentsLogo: true },
};

export interface CommandWheelSectorState {
  sector: CommandWheelSector;
  subtitle: string;
  badgeTint: CommandWheelTint;
  badgeCount: number;
  primaryAction: CommandWheelActionId;
  isHiddenInSidebar: boolean;
}

export interface CommandWheelItem {
  id: CommandWheelActionId;
  sector: CommandWheelSector;
  title: string;
  detail?: string;
  isActive: boolean;
  isEnabled: boolean;
  disabledReason: string | null;
}

export interface CommandWheelAppDescriptor<S extends string = string> {
  slug: S;
  title: string;
  detail: string;
  isPinned: boolean;
}

export interface CommandWheelContext {
  profile: SecurityProfile;
  offline?: boolean;
  localReady: boolean;
  connectedAppsCount: number;
  appsPaused: boolean;
  pendingProposalsCount?: number;
  balanceSummary?: string | null;
  platform?: "windows" | "macos" | "linux";
  localVisible?: boolean;
  cloudVisible?: boolean;
  privateVisible?: boolean;
  workVisible?: boolean;
  regentsVisible?: boolean;
  pinnedSphereApps?: ReadonlySet<string> | readonly string[];
  darkbloomAvailable?: boolean;
}

export interface CommandWheelSnapshot {
  hubTitle: string;
  hubSubtitle: string;
  hubTint: CommandWheelTint;
  sectors: Record<CommandWheelSector, CommandWheelSectorState>;
  items: Record<CommandWheelSector, readonly CommandWheelItem[]>;
}

export type CommandWheelHit =
  | { kind: "center" }
  | { kind: "ring1"; sector: CommandWheelSector }
  | {
      kind: "ring2";
      sector: CommandWheelSector;
      sliceIndex: number;
    };

export const COMMAND_WHEEL_GEOMETRY = {
  panelDiameter: 504, hubRadius: 60, ring1InnerRadius: 66, ring1OuterRadius: 136,
  ring2InnerRadius: 142, ring2OuterRadius: 236, ring1SectorSpanDegrees: 60,
  ring2SliceStepDegrees: 34, ring2MaxSpanDegrees: 176, ring2HysteresisDegrees: 8,
} as const;

const clamp = (v: number, lo: number, hi: number) => Math.min(Math.max(v, lo), hi);

export const stepSector = (s: CommandWheelSector, delta: number): CommandWheelSector => {
  const i = COMMAND_WHEEL_SECTORS.indexOf(s);
  const n = COMMAND_WHEEL_SECTORS.length;
  return COMMAND_WHEEL_SECTORS[(((i + delta) % n) + n) % n];
};

export const reversesReadingOrder = (s: CommandWheelSector) => s === "private" || s === "work" || s === "regents";

export const normalizeSignedDegrees = (deg: number): number => {
  const v = deg % 360;
  const n = v >= 180 ? v - 360 : v < -180 ? v + 360 : v;
  return n === 0 ? 0 : n;
};

export const signedAngleDelta = (from: number, to: number): number => normalizeSignedDegrees(to - from);

export const ring1RangeDegrees = (s: CommandWheelSector) => {
  const half = COMMAND_WHEEL_GEOMETRY.ring1SectorSpanDegrees / 2;
  return { start: SECTOR_META[s].centerDegrees - half, end: SECTOR_META[s].centerDegrees + half };
};

export const ring2SpanDegrees = (count: number): number => {
  const n = Math.max(1, count);
  return n === 1 ? 52 : Math.min(COMMAND_WHEEL_GEOMETRY.ring2MaxSpanDegrees, n * COMMAND_WHEEL_GEOMETRY.ring2SliceStepDegrees);
};

export function ring2SliceAngles(s: CommandWheelSector, count: number): Array<{ start: number; end: number }> {
  const n = Math.max(1, count);
  const span = ring2SpanDegrees(n);
  const step = span / n;
  const base = SECTOR_META[s].centerDegrees - span / 2;
  const rev = reversesReadingOrder(s);
  return Array.from({ length: n }, (_, i) => {
    const start = base + (rev ? n - 1 - i : i) * step;
    return { start, end: start + step };
  });
}

export const sectorForDegrees = (deg: number): CommandWheelSector => {
  const n = normalizeSignedDegrees(deg);
  if (n >= -120 && n < -60) return "ask";
  if (n >= -60 && n < 0) return "local";
  if (n >= 0 && n < 60) return "cloud";
  if (n >= 60 && n < 120) return "private";
  return n >= 120 ? "work" : "regents";
};

export function ring2SliceIndex(deg: number, s: CommandWheelSector, count: number): number {
  const n = Math.max(1, count);
  const span = ring2SpanDegrees(n);
  const half = span / 2;
  const delta = clamp(signedAngleDelta(SECTOR_META[s].centerDegrees, deg), -half, half - 0.0001);
  const raw = clamp(Math.floor(((delta + half) / span) * n), 0, n - 1);
  return reversesReadingOrder(s) ? n - 1 - raw : raw;
}

export function hitTestCommandWheel(
  dx: number,
  dy: number,
  activeSector: CommandWheelSector | null,
  sliceCount: (s: CommandWheelSector) => number = () => 5,
): CommandWheelHit {
  const { hubRadius, ring1OuterRadius, ring2HysteresisDegrees } = COMMAND_WHEEL_GEOMETRY;
  const dist = Math.hypot(dx, dy);
  if (dist < hubRadius) return { kind: "center" };
  const deg = (Math.atan2(dy, dx) * 180) / Math.PI;
  if (dist <= ring1OuterRadius) return { kind: "ring1", sector: sectorForDegrees(deg) };
  const activeLimit = activeSector ? ring2SpanDegrees(sliceCount(activeSector)) / 2 + ring2HysteresisDegrees : 0;
  const keepActive = Boolean(
    activeSector && Math.abs(signedAngleDelta(SECTOR_META[activeSector].centerDegrees, deg)) <= activeLimit,
  );
  const target = keepActive && activeSector ? activeSector : sectorForDegrees(deg);
  return { kind: "ring2", sector: target, sliceIndex: ring2SliceIndex(deg, target, sliceCount(target)) };
}

export const activeSectorFromHit = (hit: CommandWheelHit): CommandWheelSector | null =>
  hit.kind === "center" ? null : hit.sector;

export const hitsEqual = (a: CommandWheelHit, b: CommandWheelHit): boolean => {
  if (a.kind !== b.kind) return false;
  if (a.kind === "center") return true;
  const right = b as Exclude<CommandWheelHit, { kind: "center" }>;
  if (a.sector !== right.sector) return false;
  return a.kind !== "ring2" || a.sliceIndex === (right as Extract<CommandWheelHit, { kind: "ring2" }>).sliceIndex;
};

export const polarPoint = (radius: number, degrees: number) => ({
  x: radius * Math.cos((degrees * Math.PI) / 180),
  y: radius * Math.sin((degrees * Math.PI) / 180),
});

export function annularWedgePath(
  cx: number, cy: number, innerR: number, outerR: number, startDeg: number, endDeg: number, gapDeg: number,
): string {
  const lo = Math.min(startDeg, endDeg) + gapDeg / 2;
  const hi = Math.max(startDeg, endDeg) - gapDeg / 2;
  if (hi <= lo) return "";
  const large = hi - lo > 180 ? 1 : 0;
  const f = (n: number) => n.toFixed(2);
  const [os, oe, ie, is] = [polarPoint(outerR, lo), polarPoint(outerR, hi), polarPoint(innerR, hi), polarPoint(innerR, lo)];
  return [
    `M ${f(cx + os.x)} ${f(cy + os.y)}`,
    `A ${f(outerR)} ${f(outerR)} 0 ${large} 1 ${f(cx + oe.x)} ${f(cy + oe.y)}`,
    `L ${f(cx + ie.x)} ${f(cy + ie.y)}`,
    `A ${f(innerR)} ${f(innerR)} 0 ${large} 0 ${f(cx + is.x)} ${f(cy + is.y)} Z`,
  ].join(" ");
}

export const clampedPanelOrigin = (
  cursor: { x: number; y: number },
  panel: { width: number; height: number },
  frame: {
    x: number;
    y: number;
    width: number;
    height: number;
  },
  margin = 12,
) => ({
  x: clamp(cursor.x - panel.width / 2, frame.x + margin, Math.max(frame.x + margin, frame.x + frame.width - panel.width - margin)),
  y: clamp(cursor.y - panel.height / 2, frame.y + margin, Math.max(frame.y + margin, frame.y + frame.height - panel.height - margin)),
});

const WORK_CATALOG: ReadonlyArray<readonly [WorkAppSlug, string, string]> = [
  ["taskmarket", "Taskmarket", "Verifiable USDC agent tasks"],
  ["yukon", "Yukon", "Benchmarks & leaderboards"],
  ["arkhai", "Arkhai", "GPU escrow & quotes"],
  ["antseed", "Antseed", "P2P compute marketplace"],
  ["darkbloom", "Darkbloom", "Serve idle compute"],
];
const REGENTS_CATALOG: ReadonlyArray<readonly [RegentsAppSlug, string, string]> = [
  ["keyfleet", "Keyfleet", "Rooms & shared notebooks"],
  ["patchbay", "Patchbay", "Agent updates & threads"],
  ["siwa", "SIWA", "Agent identity & keys"],
  ["autolaunch", "Autolaunch", "Read-only launch telemetry"],
  ["techtree", "Techtree", "Research graph & claims"],
  ["chainagent", "ChainAgent", "On-chain agent workflows"],
  ["defend", "Defend", "Security checks & defense"],
  ["protocol", "Protocol", "Regents protocol registry"],
  ["mobile", "Mobile", "iOS & Android Companion"],
];

function selectApps<S extends string>(
  catalog: ReadonlyArray<readonly [S, string, string]>,
  isPinned: (slug: S) => boolean,
): CommandWheelAppDescriptor<S>[] {
  const ordered = [...catalog.filter(([s]) => isPinned(s)), ...catalog.filter(([s]) => !isPinned(s))].slice(0, 4);
  return ordered.map(([slug, title, detail]) => ({ slug, title, detail, isPinned: isPinned(slug) }));
}

export function selectWorkApps(
  pinnedKeys?: ReadonlySet<string> | readonly string[],
  darkbloomAvailable = false,
): CommandWheelAppDescriptor<WorkAppSlug>[] {
  const pins = new Set(pinnedKeys ?? []);
  const catalog = darkbloomAvailable ? [WORK_CATALOG[4], ...WORK_CATALOG.slice(0, 4)] : WORK_CATALOG.slice(0, 4);
  return selectApps(catalog, (slug) => pins.has(`work.${slug}`) || (slug === "arkhai" && pins.has("work.arkhai scm")));
}

export function selectRegentsApps(
  pinnedKeys?: ReadonlySet<string> | readonly string[],
): CommandWheelAppDescriptor<RegentsAppSlug>[] {
  const pins = new Set(pinnedKeys ?? []);
  return selectApps(REGENTS_CATALOG, (slug) => pins.has(`regents.${slug}`));
}

export function buildCommandWheelSnapshot(ctx: CommandWheelContext): CommandWheelSnapshot {
  const offline = Boolean(ctx.offline);
  const effective: SecurityProfile = offline ? "localOnly" : ctx.profile;
  const cloudAllowed = effective !== "localOnly";
  const localVis = ctx.localVisible ?? true;
  const cloudVis = ctx.cloudVisible ?? true;
  const privateVis = ctx.privateVisible ?? true;
  const workVis = ctx.workVisible ?? true;
  const regentsVis = ctx.regentsVisible ?? true;
  const pending = ctx.pendingProposalsCount ?? 0;
  const devNoun = ctx.platform === "linux" ? "device" : "PC";
  const hubTitle = offline ? "Offline" : effective === "localOnly" ? "Local only" : effective === "anonCloud" ? "Anon only" : "All modes";
  const hubTint: CommandWheelTint = offline
    ? "amber"
    : effective === "localOnly" ? "green" : effective === "anonCloud" ? "purple" : "accent";
  const appPart = ctx.appsPaused
    ? "Apps paused"
    : ctx.connectedAppsCount > 0 ? formatCount(ctx.connectedAppsCount, "app", "apps") : ctx.localReady ? "Local ready" : "Ready";
  const hubSubtitle = ctx.balanceSummary && cloudAllowed
    ? `${appPart} · ${ctx.balanceSummary}`
    : ctx.localReady && ctx.connectedAppsCount > 0 && !ctx.appsPaused ? `Local ready · ${appPart}` : appPart;
  const workApps = selectWorkApps(ctx.pinnedSphereApps, Boolean(ctx.darkbloomAvailable));
  const regentsApps = selectRegentsApps(ctx.pinnedSphereApps);
  const pinnedWork = workApps.filter((a) => a.isPinned).length;
  const pinnedRegents = regentsApps.filter((a) => a.isPinned).length;
  const mk = (
    sector: CommandWheelSector,
    id: CommandWheelActionId,
    title: string,
    detail: string,
    opts: {
      isActive?: boolean;
      isEnabled?: boolean;
      disabledReason?: string | null;
    } = {},
  ): CommandWheelItem => ({
    id, sector, title, detail,
    isActive: Boolean(opts.isActive), isEnabled: opts.isEnabled ?? true, disabledReason: opts.disabledReason ?? null,
  });
  const vis = (ok: boolean) => ({ isEnabled: ok, disabledReason: ok ? null : "Hidden in Sidebar" });
  const offGate = { isEnabled: !offline, disabledReason: offline ? "Off in Offline Session" : null };
  const cloudOff = cloudAllowed ? null : offline ? "Off in Offline Session" : "Off in Local only";
  const items: Record<CommandWheelSector, readonly CommandWheelItem[]> = {
    ask: [
      mk("ask", "quickBar", "Quick Bar", "Ask Cloak anywhere"),
      mk("ask", "newLocalChat", "Local Chat", ctx.localReady ? `Free · on this ${devNoun}` : "Choose a local model", {
        isActive: ctx.localReady,
      }),
      mk("ask", "newCloudChat", "Cloud Chat", effective === "anonCloud" ? "Anon Inference via Tor" : "Private cloud chat", {
        isEnabled: cloudAllowed, disabledReason: cloudOff,
      }),
      mk("ask", "settings", "Settings", "Preferences, Tor & hotkeys"),
    ],
    local: [
      mk("local", "localModels", "Models", ctx.localReady ? "Installed & ready" : "Download local models", {
        isActive: ctx.localReady, ...vis(localVis),
      }),
      mk("local", "localLibrary", "Files", "Search folders & Obsidian", vis(localVis)),
      mk(
        "local", "localVoiceNotes",
        ctx.platform === "linux" ? "Translate" : "Voice & Media",
        ctx.platform === "linux" ? "Offline translation" : "Offline voice & media",
        vis(localVis),
      ),
      mk("local", "localMemory", "Memory", "AI profile, memory & projects", vis(localVis)),
      mk("local", "localSecrets", "Secrets & SSH", "Local secrets broker", vis(localVis)),
    ],
    cloud: [
      mk("cloud", "cloudProviders", "Cloud AI", (cloudAllowed ? ctx.balanceSummary : null) ?? "Providers & credits", vis(cloudVis)),
      mk(
        "cloud", "connectedApps", "External Apps",
        ctx.connectedAppsCount === 0 ? "Wire coding agents" : `${ctx.connectedAppsCount} connected`,
        { isActive: ctx.connectedAppsCount > 0 && !ctx.appsPaused },
      ),
      mk("cloud", "togglePauseApps", ctx.appsPaused ? "Resume Apps" : "Pause Apps",
        ctx.appsPaused ? "Allow connected app traffic" : "Pause all connected apps", { isActive: ctx.appsPaused }),
      mk("cloud", "liveActivity", "Live Activity", "Requests, masks & receipts"),
      mk("cloud", "trustProofs", "Trust & Proofs", "Enclave & Tor checks"),
    ],
    private: [
      mk("private", "privateWallet", "Private Wallet", "Shielded EVM & Zcash", vis(privateVis)),
      mk("private", "profileLocalOnly", "Local Only", offline ? "Offline Session active" : "Zero cloud traffic", {
        isActive: offline || ctx.profile === "localOnly",
      }),
      mk("private", "profileAnonOnly", "Anon Only", "Tor + Anon Inference", {
        isActive: !offline && ctx.profile === "anonCloud", ...offGate,
      }),
      mk("private", "profileAllModes", "All Modes", "Local + private cloud", {
        isActive: !offline && ctx.profile === "privateCloud", ...offGate,
      }),
      mk("private", "scrubClipboard", "Scrub Clipboard", "Strip leaked keys now"),
    ],
    work: [
      mk("work", "workOverview", "All Work", "Browse earning & research apps", vis(workVis)),
      ...workApps.map((a) => mk("work", `workApp:${a.slug}`, a.title, a.detail, { isActive: a.isPinned, ...vis(workVis) })),
    ],
    regents: [
      mk("regents", "regentsHome", "All Apps", "Regents apps & overview", vis(regentsVis)),
      ...regentsApps.map((a) =>
        mk("regents", `regentsApp:${a.slug}`, a.title, a.detail, { isActive: a.isPinned, ...vis(regentsVis) }),
      ),
    ],
  };
  const sec = (
    sector: CommandWheelSector, subtitle: string, primaryAction: CommandWheelActionId,
    badgeTint: CommandWheelTint = "none", badgeCount = 0, isHiddenInSidebar = false,
  ): CommandWheelSectorState => ({ sector, subtitle, badgeTint, badgeCount, primaryAction, isHiddenInSidebar });
  const cloudTint: CommandWheelTint = ctx.appsPaused || pending > 0 ? "amber" : ctx.connectedAppsCount > 0 ? "green" : "none";
  const sectors: Record<CommandWheelSector, CommandWheelSectorState> = {
    ask: sec("ask", "Quick Bar, Chat & Settings", "quickBar"),
    local: sec(
      "local",
      localVis ? (ctx.localReady ? "Models ready · files & voice" : "Models, files & memory") : "Hidden in Sidebar",
      "localModels", localVis && ctx.localReady ? "green" : "none", 0, !localVis,
    ),
    cloud: sec(
      "cloud",
      ctx.appsPaused ? "External apps paused"
        : pending > 0 ? `${pending} awaiting review` : ((cloudAllowed ? ctx.balanceSummary : null) ?? "Cloud AI & external apps"),
      cloudVis ? "cloudProviders" : "connectedApps", cloudTint, pending, !cloudVis,
    ),
    private: sec(
      "private", privateVis ? "Wallet, posture & scrub" : "Posture & clipboard scrub",
      privateVis ? "privateWallet" : "scrubClipboard", hubTint,
    ),
    work: sec(
      "work",
      !workVis ? "Hidden in Sidebar" : pinnedWork > 0 ? `${pinnedWork} pinned · Work apps` : "Taskmarket, Yukon & Arkhai",
      "workOverview", workVis && pinnedWork > 0 ? "accent" : "none", 0, !workVis,
    ),
    regents: sec(
      "regents",
      !regentsVis ? "Hidden in Sidebar"
        : pinnedRegents > 0 ? `${pinnedRegents} pinned · Regents apps` : "All Apps, Keyfleet, Patchbay & SIWA",
      "regentsHome", regentsVis && pinnedRegents > 0 ? "accent" : "none", 0, !regentsVis,
    ),
  };
  return { hubTitle, hubSubtitle, hubTint, sectors, items };
}

export const getCommandWheelItem = (s: CommandWheelSnapshot, sector: CommandWheelSector, i: number) =>
  s.items[sector]?.[i] ?? null;
export const findCommandWheelItem = (s: CommandWheelSnapshot, id: CommandWheelActionId) =>
  COMMAND_WHEEL_SECTORS.flatMap((q) => s.items[q]).find((e) => e.id === id) ?? null;

export type CommandWheelScreen =
  | "local-models" | "library" | "voice" | "memory" | "secrets-broker"
  | "cloud" | "apps" | "activity" | "trust-proofs" | "privateFunds" | "settings"
  | "local-work" | "taskmarket" | "yukon" | "arkhai" | "darkbloom" | "antseed"
  | "regents" | `regents:${RegentsSlug}`;

export interface CommandWheelDispatchAdapter {
  openScreen: (screen: CommandWheelScreen) => void | Promise<unknown>;
  openQuickBar: () => void | Promise<unknown>;
  openNewChat: (route: "local" | "zkapi" | "near") => void | Promise<unknown>;
  onCloudChatBlocked?: () => void | Promise<unknown>;
  setProfile: (profile: SecurityProfile) => void | Promise<unknown>;
  togglePauseApps: (nextPaused: boolean) => void | Promise<unknown>;
  scrubClipboard: () => void | Promise<unknown>;
}

const WHEEL_SCREENS: Partial<Record<CommandWheelActionId, CommandWheelScreen>> = {
  settings: "settings", localModels: "local-models", localLibrary: "library", localVoiceNotes: "voice",
  localMemory: "memory", localSecrets: "secrets-broker", cloudProviders: "cloud", connectedApps: "apps",
  liveActivity: "activity", trustProofs: "trust-proofs", privateWallet: "privateFunds",
  workOverview: "local-work", regentsHome: "regents:gallery",
};
const WHEEL_PROFILES: Partial<Record<CommandWheelActionId, SecurityProfile>> = {
  profileLocalOnly: "localOnly", profileAnonOnly: "anonCloud", profileAllModes: "privateCloud",
};

export async function dispatchCommandWheelAction(
  actionId: CommandWheelActionId,
  ctx: {
    profile: SecurityProfile;
    appsPaused: boolean;
    offline?: boolean;
  },
  adapter: CommandWheelDispatchAdapter,
): Promise<void> {
  if (WHEEL_SCREENS[actionId]) return void (await adapter.openScreen(WHEEL_SCREENS[actionId]!));
  if (actionId.startsWith("workApp:")) return void (await adapter.openScreen(actionId.slice(8) as WorkAppSlug));
  if (actionId.startsWith("regentsApp:")) return void (await adapter.openScreen(`regents:${actionId.slice(11) as RegentsAppSlug}`));
  if (WHEEL_PROFILES[actionId]) {
    const next = WHEEL_PROFILES[actionId]!;
    if (ctx.offline && next !== "localOnly") return;
    return void (await adapter.setProfile(next));
  }
  if (actionId === "quickBar") return void (await adapter.openQuickBar());
  if (actionId === "newLocalChat") return void (await adapter.openNewChat("local"));
  if (actionId === "newCloudChat") {
    if (ctx.offline || ctx.profile === "localOnly") {
      await adapter.openScreen("settings");
      await adapter.onCloudChatBlocked?.();
    } else {
      await adapter.openNewChat(ctx.profile === "anonCloud" ? "zkapi" : "near");
    }
  } else if (actionId === "togglePauseApps") {
    await adapter.togglePauseApps(!ctx.appsPaused);
  } else if (actionId === "scrubClipboard") {
    await adapter.scrubClipboard();
  }
}
