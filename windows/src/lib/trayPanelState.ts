export type TrayTone = "ready" | "attention" | "working" | "off";

export interface IncognitoHeroState {
  isOn: boolean;
  statusLabel: string;
  tone: TrayTone;
  hostDisplay: string;
}

export type TrayModelSlot =
  | { kind: "loading"; name: string }
  | { kind: "loaded"; name: string; detail: string }
  | { kind: "emptyNeedsFirstModel" }
  | { kind: "idleHidden" };

export interface TrayNavPill {
  text: string;
  tone: "green";
}

export function resolveIncognitoHero(input: {
  doorPaused: boolean;
  doorState: "open" | "closed" | "refused" | undefined;
  port: number;
  torRunning: boolean;
  torStarting: boolean;
  needsAttention: boolean;
}): IncognitoHeroState {
  const hostDisplay = `localhost:${input.port}`;
  if (input.doorPaused) {
    return { isOn: false, statusLabel: "Paused", tone: "attention", hostDisplay };
  }
  if (input.doorState === "refused") {
    return { isOn: true, statusLabel: `Port ${input.port} in use`, tone: "attention", hostDisplay };
  }
  if (input.needsAttention) {
    return { isOn: true, statusLabel: "Needs attention", tone: "attention", hostDisplay };
  }
  if (input.torStarting) {
    return { isOn: true, statusLabel: "Starting Tor…", tone: "working", hostDisplay };
  }
  if (input.doorState === "open") {
    return { isOn: true, statusLabel: input.torRunning ? "On · Tor" : "On", tone: "ready", hostDisplay };
  }
  return { isOn: true, statusLabel: "Off", tone: "off", hostDisplay };
}

export function resolveTrayModelSlot(input: {
  loadingModelName?: string | null;
  running: boolean;
  runningModelName?: string | null;
  workingMemoryGb?: number | null;
  catalogLoaded: boolean;
  installedModelCount: number;
  hasActiveDownload: boolean;
  hasExternalLocalServer: boolean;
  hasModelStop: boolean;
}): TrayModelSlot {
  const loading = input.loadingModelName?.trim();
  if (loading) return { kind: "loading", name: loading };
  if (input.running) {
    const name = input.runningModelName?.trim() || "Local model";
    const detail = input.workingMemoryGb != null && Number.isFinite(input.workingMemoryGb)
      ? `~${input.workingMemoryGb.toFixed(1)} GB in memory`
      : "Loaded in memory";
    return { kind: "loaded", name, detail };
  }
  if (
    input.catalogLoaded &&
    input.installedModelCount === 0 &&
    !input.hasActiveDownload &&
    !input.hasExternalLocalServer &&
    !input.hasModelStop
  ) {
    return { kind: "emptyNeedsFirstModel" };
  }
  return { kind: "idleHidden" };
}

/** Never emits a duplicate "Paused" pill on Connected Apps; only surfaces active grants when running. */
export function resolveConnectedAppsPill(doorPaused: boolean, liveGrantCount: number): TrayNavPill | null {
  if (doorPaused || liveGrantCount <= 0) return null;
  return { text: `${liveGrantCount} ${liveGrantCount === 1 ? "grant" : "grants"}`, tone: "green" };
}
