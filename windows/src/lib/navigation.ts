import type { KeyboardEvent as ReactKeyboardEvent } from "react";
import type { SecurityProfile } from "../types/cloak";

export type CloakSphere = "chat" | "local" | "cloud" | "apps" | "privateFunds" | "localWork" | "regents" | "settings";
export type OperationalSphere = Exclude<CloakSphere, "settings">;
export type LocalWorkTab = "darkbloom" | "antseed" | "taskmarket" | "arkhai" | "yukon";
export type LocalPillar = "models" | "files" | "voiceMedia" | "inboxProfile" | "secretsBroker" | "offlinePacks";
export type LocalPage = "models" | "library" | "websites" | "voice" | "inbox" | "aiProfile" | "memoryProjects" | "secretsBroker" | "datasets" | "archive" | "localAccess" | "overview";
export type CloudProviderTab = "wallets" | "near" | "phala" | "boundless" | "venice" | "surplus" | "prime_inference" | "openrouter" | "engy" | "deepinfra" | "akashml" | "chutes" | "orbio" | "opengradient" | "zkapi";
export type SettingsTab = "preferences" | "status" | "advanced" | "feedback";
export interface ReturnLink { sphere: CloakSphere; localPage?: LocalPage; label: string; }
export interface SphereMeta { id: CloakSphere; railLabel: string; fullTitle: string; shortcutHint: string; }
export interface ScreenDestination {
  sphere: CloakSphere; localPage?: LocalPage; cloudTab?: CloudProviderTab;
  appsTab?: "apps" | "activity" | "permissions"; localWorkTab?: LocalWorkTab; settingsTab?: SettingsTab;
  openTrustProofs?: boolean; openTour?: boolean; checkUpdates?: boolean;
}

export const OPERATIONAL_SPHERES: readonly SphereMeta[] = (
  [
    ["chat", "Chat", "Chat", "Ctrl+Alt+1"], ["local", "Local", "Local", "Ctrl+Alt+2"],
    ["cloud", "Cloud", "Cloud AI", "Ctrl+Alt+3"], ["apps", "Apps", "Connected Apps", "Ctrl+Alt+4"],
    ["privateFunds", "Private", "Private Funds", "Ctrl+Alt+5"], ["localWork", "Work", "Local Work", "Ctrl+Alt+6"],
    ["regents", "Regents", "Regents", "Ctrl+Alt+7"],
  ] as const
).map(([id, railLabel, fullTitle, shortcutHint]) => ({ id, railLabel, fullTitle, shortcutHint }));

export const SETTINGS_SPHERE_META: SphereMeta = { id: "settings", railLabel: "Settings", fullTitle: "Settings", shortcutHint: "Ctrl+," };

export const sphereFullTitle = (sphere: CloakSphere): string =>
  sphere === "settings" ? SETTINGS_SPHERE_META.fullTitle : (OPERATIONAL_SPHERES.find((s) => s.id === sphere)?.fullTitle ?? "Regents Cloak");

export const updatesPausedTitle = (profile: SecurityProfile): string =>
  profile === "localOnly" ? "Updates paused in Local-only Mode" : profile === "anonCloud" ? "Updates paused in Anon-only mode" : "Updates paused";

const pillar = (id: LocalPillar, label: string, subPages: ReadonlyArray<[LocalPage, string]>) =>
  ({ id, label, defaultPage: subPages[0][0], subPages: subPages.map(([pid, plabel]) => ({ id: pid, label: plabel })) });
export const LOCAL_PILLARS: ReadonlyArray<{ id: LocalPillar; label: string; defaultPage: LocalPage; subPages: ReadonlyArray<{ id: LocalPage; label: string }> }> = [
  pillar("models", "Models", [["models", "Models"]]),
  pillar("files", "Files", [["library", "Files & Search"], ["websites", "Websites"]]),
  pillar("voiceMedia", "Voice & Media", [["voice", "Voice & Media"]]),
  pillar("inboxProfile", "Inbox & Profile", [["inbox", "Private Inbox"], ["aiProfile", "AI Profile"], ["memoryProjects", "Memory & Projects"]]),
  pillar("secretsBroker", "Secrets & SSH", [["secretsBroker", "Secrets & SSH"]]),
  pillar("offlinePacks", "Offline Packs", [["datasets", "Offline Packs"], ["archive", "Backup & Restore"], ["localAccess", "Local Access"], ["overview", "Summary"]]),
];
export const localPillarsForPlatform = (platform: "windows" | "macos" | "linux") =>
  LOCAL_PILLARS.map((p) => (p.id === "voiceMedia" && platform !== "windows" ? { ...p, label: "Translate", subPages: [{ id: "voice" as LocalPage, label: "Translate" }] } : p));
export const pillarForLocalPage = (page: LocalPage): LocalPillar => LOCAL_PILLARS.find((p) => p.subPages.some((sub) => sub.id === page))?.id ?? "models";

type CloudProviderId = Exclude<CloudProviderTab, "wallets">;
const CLOUD_PROVIDERS: ReadonlyArray<readonly [CloudProviderId, string, string]> = [
  ["near", "NEAR AI", "https://cloud.near.ai"], ["phala", "Phala", "https://phala.com"],
  ["boundless", "Boundless", "https://boundless.network"], ["venice", "Venice", "https://venice.ai"],
  ["surplus", "Surplus", "https://surplusintelligence.ai"], ["prime_inference", "Prime", "https://www.primeintellect.ai"],
  ["openrouter", "OpenRouter", "https://openrouter.ai"], ["engy", "Engy", "https://engy.ai"],
  ["deepinfra", "DeepInfra", "https://deepinfra.com"], ["akashml", "AkashML", "https://akashml.com"],
  ["chutes", "Chutes", "https://chutes.ai"], ["orbio", "Orbio", "https://www.orbio.so"],
  ["opengradient", "OpenGradient", "https://opengradient.ai"], ["zkapi", "Anon Inference", "https://zkapi.openanonymity.ai"],
];
export const CLOUD_PROVIDER_TABS: ReadonlyArray<{ id: CloudProviderTab; label: string }> = [
  { id: "wallets", label: "Overview" },
  ...CLOUD_PROVIDERS.map(([id, label]) => ({ id, label })),
];
export const CLOUD_PROVIDER_GROUPS: ReadonlyArray<{ id: string; label: string; providers: ReadonlyArray<CloudProviderId> }> = [
  { id: "anonymous", label: "Anonymous & Unlinkable", providers: ["zkapi"] },
  { id: "attested", label: "Encrypted & Attested", providers: ["near", "phala", "orbio"] },
  { id: "zdr", label: "Zero-Retention & Oblivious", providers: ["opengradient", "venice", "surplus"] },
  { id: "direct", label: "Direct & Gateway", providers: ["boundless", "engy", "openrouter", "prime_inference", "deepinfra", "chutes", "akashml"] },
];
export const CLOUD_PROVIDER_URLS = Object.fromEntries(CLOUD_PROVIDERS.map(([id, , url]) => [id, url])) as Record<CloudProviderId, string>;
export const isCloudTabAllowed = (tab: CloudProviderTab, profile: SecurityProfile): boolean =>
  profile !== "localOnly" && (tab === "wallets" || tab === "zkapi" || profile === "privateCloud");
export const allowedCloudTabsForProfile = (profile: SecurityProfile): CloudProviderTab[] =>
  CLOUD_PROVIDER_TABS.map((t) => t.id).filter((id) => isCloudTabAllowed(id, profile));
export function resolveCloudTab(tab: CloudProviderTab, profile: SecurityProfile): CloudProviderTab {
  const allowed = allowedCloudTabsForProfile(profile);
  return allowed.includes(tab) ? tab : (allowed[0] ?? "zkapi");
}

export const SETTINGS_TABS: ReadonlyArray<{ id: SettingsTab; label: string }> = [
  { id: "preferences", label: "Preferences" }, { id: "status", label: "Status & Proofs" },
  { id: "advanced", label: "Advanced" }, { id: "feedback", label: "Feedback" },
];

const LOCAL_MODELS: ScreenDestination = { sphere: "local", localPage: "models" };
const MEMORY_PROJ: ScreenDestination = { sphere: "local", localPage: "memoryProjects" };
const PRIVATE_FUNDS: ScreenDestination = { sphere: "privateFunds" };
const PREFS: ScreenDestination = { sphere: "settings", settingsTab: "preferences" };
const SCREEN_ROUTES: Record<string, ScreenDestination> = {
  tour: { sphere: "chat", openTour: true }, chat: { sphere: "chat" },
  local: LOCAL_MODELS, "local-models": LOCAL_MODELS, library: { sphere: "local", localPage: "library" },
  websites: { sphere: "local", localPage: "websites" }, voice: { sphere: "local", localPage: "voice" },
  inbox: { sphere: "local", localPage: "inbox" }, profile: { sphere: "local", localPage: "aiProfile" },
  projects: MEMORY_PROJ, memory: MEMORY_PROJ, "secrets-broker": { sphere: "local", localPage: "secretsBroker" }, offline: { sphere: "local", localPage: "datasets" },
  cloud: { sphere: "cloud", cloudTab: "wallets" }, zkapi: { sphere: "cloud", cloudTab: "zkapi" },
  apps: { sphere: "apps", appsTab: "apps" }, activity: { sphere: "apps", appsTab: "activity" }, permissions: { sphere: "apps", appsTab: "permissions" },
  privateFunds: PRIVATE_FUNDS, shieldedWallet: PRIVATE_FUNDS,
  arkhai: { sphere: "localWork", localWorkTab: "arkhai" }, antseed: { sphere: "localWork", localWorkTab: "antseed" },
  "local-work": { sphere: "localWork" }, darkbloom: { sphere: "localWork", localWorkTab: "darkbloom" }, taskmarket: { sphere: "localWork", localWorkTab: "taskmarket" }, regents: { sphere: "regents" },
  general: PREFS, settings: PREFS, updates: { sphere: "settings", settingsTab: "preferences", checkUpdates: true },
  status: { sphere: "settings", settingsTab: "status" }, "trust-proofs": { sphere: "settings", settingsTab: "status", openTrustProofs: true },
  advanced: { sphere: "settings", settingsTab: "advanced" }, feedback: { sphere: "settings", settingsTab: "feedback" },
};
export const resolveScreenRoute = (screen: string): ScreenDestination | null => (Object.hasOwn(SCREEN_ROUTES, screen) ? { ...SCREEN_ROUTES[screen] } : null);

export function moveRovingFocus(
  event: ReactKeyboardEvent,
  role: "tab" | "radio" = "tab",
  onSelectIndex?: (index: number) => void,
) {
  const { key, currentTarget } = event;
  if (!["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End"].includes(key)) return;
  const items = Array.from(currentTarget.querySelectorAll<HTMLButtonElement>(`[role="${role}"]:enabled`));
  const index = items.indexOf(event.target as HTMLButtonElement);
  if (index < 0) return;
  event.preventDefault();
  const delta = key === "ArrowLeft" || key === "ArrowUp" ? -1 : 1;
  const nextIndex = key === "Home" ? 0 : key === "End" ? items.length - 1 : (index + delta + items.length) % items.length;
  items[nextIndex].focus();
  onSelectIndex?.(nextIndex);
}

export const moveTabFocus = (event: ReactKeyboardEvent) => moveRovingFocus(event, "tab");
