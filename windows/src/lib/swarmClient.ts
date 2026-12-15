export interface SwarmQuantFileInput {
  path: string;
  size?: number;
}

export interface SwarmGgufShardInfo {
  familyKey: string;
  displayPrefix: string;
  index: number;
  total: number;
}

export interface SwarmQuantOption {
  id: string;
  displayName: string;
  totalBytes: number;
  shardCount: number;
  expectedShardCount: number;
  isComplete: boolean;
  includePatterns: string[];
}

export interface SwarmPostureInput {
  securityProfile: string;
  offlineSessionEnforced: boolean;
  useTorControlPlane: boolean;
  mirrorIsOnion: boolean;
  offlineSnapshotOnly: boolean;
  statusLoaded: boolean;
  statusError: string | null;
  sandboxEnforced: boolean;
  workerBinaryAvailable: boolean;
  sandboxDetail?: string | null;
}

export interface SwarmPostureDecision {
  httpsAllowed: boolean;
  p2pModeAllowed: boolean;
  p2pAllowed: boolean;
  torAllowed: boolean;
  effectiveTor: boolean;
  canQueryControlPlane: boolean;
  canBrowseCatalog: boolean;
  canOfferClearnetOpenFaceSwitch: boolean;
  canOfferLocalSnapshotSwitch: boolean;
  unavailableReason: string | null;
  catalogBlockedReason: string | null;
  httpsBlockedReason: string | null;
  p2pBlockedReason: string | null;
}

export type SwarmDiskCheckResult =
  | { status: "unknown" }
  | { status: "sufficient"; requiredBytes: number; availableBytes: number }
  | { status: "insufficient"; requiredBytes: number; availableBytes: number; shortfallBytes: number; requiresDoubleSpace: boolean };

/** OpenFace v0.4.0+ Day-1 WebSeed clarity: never imply 0 P2P peers means unpullable. */
export function seederClarityLabel(count: number): string {
  if (count <= 0) return "0 P2P · Verified HTTPS WebSeed active";
  return `${count.toLocaleString()} ${count === 1 ? "peer" : "peers"}`;
}

/** Parses `<prefix>-NNNNN-of-MMMMM.gguf` (1..6 digits, total >= 2, 1 <= index <= total). */
export function parseGgufShardFamily(rawPath: string): SwarmGgufShardInfo | null {
  const trimmed = rawPath.trim();
  const lower = trimmed.toLowerCase();
  if (!lower.endsWith(".gguf")) return null;
  const base = (trimmed.split("/").pop() ?? trimmed).toLowerCase();
  if (base.startsWith("mmproj") || base.includes("imatrix")) return null;
  const stem = trimmed.slice(0, -5);
  const m = /^(.+)-(\d{1,6})-of-(\d{1,6})$/i.exec(stem);
  if (!m) return null;
  const prefix = m[1];
  const prefixBase = prefix.split("/").pop() ?? prefix;
  if (!prefixBase) return null;
  const index = Number.parseInt(m[2], 10);
  const total = Number.parseInt(m[3], 10);
  if (!Number.isSafeInteger(index) || !Number.isSafeInteger(total) || total < 2 || index < 1 || index > total) {
    return null;
  }
  return { familyKey: prefix.toLowerCase(), displayPrefix: prefix, index, total };
}

/** Groups GGUF files into selectable quant options, keeping split shards together and flagging incomplete sets. */
export function groupGgufQuantOptions(files: SwarmQuantFileInput[]): SwarmQuantOption[] {
  const buckets = new Map<string, { displayPrefix: string; total: number; shards: Array<{ index: number; path: string; size: number }> }>();
  const standalones: SwarmQuantOption[] = [];
  const seenPaths = new Set<string>();

  for (const file of files) {
    const trimmedPath = file.path.trim();
    const lower = trimmedPath.toLowerCase();
    const base = lower.split("/").pop() ?? lower;
    if (!lower.endsWith(".gguf") || base.startsWith("mmproj") || base.includes("imatrix")) continue;
    if (seenPaths.has(trimmedPath)) continue;
    seenPaths.add(trimmedPath);
    const size = Math.max(0, Number.isFinite(file.size ?? 0) ? (file.size ?? 0) : 0);
    const shard = parseGgufShardFamily(trimmedPath);
    if (shard) {
      const key = `shard-family:${shard.familyKey}:${shard.total}`;
      const bucket = buckets.get(key) ?? { displayPrefix: shard.displayPrefix, total: shard.total, shards: [] };
      bucket.shards.push({ index: shard.index, path: trimmedPath, size });
      buckets.set(key, bucket);
    } else {
      standalones.push({
        id: trimmedPath,
        displayName: trimmedPath.split("/").pop() ?? trimmedPath,
        totalBytes: size,
        shardCount: 1,
        expectedShardCount: 1,
        isComplete: true,
        includePatterns: [trimmedPath],
      });
    }
  }

  const grouped: SwarmQuantOption[] = [];
  for (const [id, bucket] of buckets.entries()) {
    const sorted = [...bucket.shards].sort((a, b) => (a.index - b.index) || a.path.localeCompare(b.path));
    const uniqueIndices = new Set(sorted.map((s) => s.index));
    let isComplete = true;
    for (let i = 1; i <= bucket.total; i++) {
      if (!uniqueIndices.has(i)) { isComplete = false; break; }
    }
    const totalBytes = sorted.reduce((acc, s) => acc + s.size, 0);
    const label = bucket.displayPrefix.split("/").pop() ?? bucket.displayPrefix;
    const displayName = isComplete
      ? `${label} (${sorted.length} shards)`
      : `${label} (${sorted.length}/${bucket.total} shards · incomplete)`;
    grouped.push({
      id,
      displayName,
      totalBytes,
      shardCount: sorted.length,
      expectedShardCount: bucket.total,
      isComplete,
      includePatterns: sorted.map((s) => s.path),
    });
  }

  return [...grouped, ...standalones].sort((a, b) => (a.totalBytes - b.totalBytes) || a.displayName.localeCompare(b.displayName));
}

export function selectedDownloadBytes(itemTotalBytes: number, selectedOptionId: string, options: SwarmQuantOption[]): number {
  if (selectedOptionId) {
    const found = options.find((o) => o.id === selectedOptionId);
    if (found && found.totalBytes > 0) return found.totalBytes;
  }
  return itemTotalBytes;
}

/** Matches Rust `coordinator.rs` reservation math: `payload * (supportsHardLinks ? 1 : 2) + clamp(payload / 10, 1 MiB, 256 MiB)`. */
export function requiredDownloadBytes(payloadBytes: number, supportsHardLinks: boolean): number {
  const oneMiB = 1_048_576;
  const maxOverhead = 256 * oneMiB;
  const overhead = Math.min(Math.max(Math.floor(payloadBytes / 10), oneMiB), maxOverhead);
  const baseSpace = supportsHardLinks ? payloadBytes : payloadBytes * 2;
  return baseSpace + overhead;
}

export function checkDownloadDiskSpace(payloadBytes: number, availableBytes: number | null, supportsHardLinks: boolean): SwarmDiskCheckResult {
  if (payloadBytes <= 0 || availableBytes === null || !Number.isFinite(availableBytes)) return { status: "unknown" };
  const required = requiredDownloadBytes(payloadBytes, supportsHardLinks);
  if (availableBytes >= required) return { status: "sufficient", requiredBytes: required, availableBytes };
  return { status: "insufficient", requiredBytes: required, availableBytes, shortfallBytes: required - availableBytes, requiresDoubleSpace: !supportsHardLinks };
}

/** Matches Tauri `run_download` & `local_models_studio.rs` 256 MiB reserve for built-in GGUF / HF downloads. */
export function checkSimpleModelDiskSpace(totalBytes: number, downloadedBytes: number, availableBytes: number | null): SwarmDiskCheckResult {
  if (totalBytes <= 0 || availableBytes === null || !Number.isFinite(availableBytes)) return { status: "unknown" };
  const remaining = Math.max(0, totalBytes - Math.max(0, downloadedBytes));
  if (remaining === 0) return { status: "sufficient", requiredBytes: 0, availableBytes };
  const required = remaining + 256 * 1_048_576;
  if (availableBytes >= required) return { status: "sufficient", requiredBytes: required, availableBytes };
  return { status: "insufficient", requiredBytes: required, availableBytes, shortfallBytes: required - availableBytes, requiresDoubleSpace: false };
}

export interface SmokeRunSummaryInput {
  suiteVersion: string;
  ttftMs: number | null;
  tokPerSec: number | null;
  measurementVersion?: "monotonicStreamingV2" | "legacyWallClockNonStreaming" | null;
  firstGenTokenMs?: number | null;
  firstVisibleTokenMs?: number | null;
  decodeMsExclPrefill?: number | null;
  checks: ReadonlyArray<{ outcome: string }>;
}

export interface SmokeRunSummary {
  suiteLabel: string;
  isLegacyV1: boolean;
  passedCount: number;
  failedCount: number;
  inconclusiveCount: number;
  tone: "ok" | "warn";
  metricsLine: string | null;
}

/** Formats streaming `smoke-v2` telemetry (matching macOS `LocalModelStudioSection.swift`) while flagging legacy v1 or `503 warming` inconclusive runs. */
export function formatSmokeRunSummary(run: SmokeRunSummaryInput): SmokeRunSummary {
  const passedCount = run.checks.filter((c) => c.outcome === "passed").length;
  const failedCount = run.checks.filter((c) => c.outcome === "failed").length;
  const inconclusiveCount = run.checks.filter((c) => c.outcome === "inconclusive").length;
  const isLegacyV1 =
    run.measurementVersion === "legacyWallClockNonStreaming" ||
    (!run.measurementVersion && run.suiteVersion.endsWith("-v1"));
  const suiteLabel = run.suiteVersion || (isLegacyV1 ? "smoke-v1" : "smoke-v2");
  let metricsLine: string | null = null;
  if (isLegacyV1) {
    const rate = run.tokPerSec != null && Number.isFinite(run.tokPerSec) ? ` · ${run.tokPerSec.toFixed(1)} tok/s` : "";
    metricsLine = `Legacy v1 wall-clock estimate (includes prefill & non-streaming)${rate}`;
  } else {
    const parts: string[] = [];
    const ttft = run.firstGenTokenMs ?? run.ttftMs;
    if (ttft != null && Number.isFinite(ttft)) parts.push(`TTFT ${Math.round(ttft)} ms`);
    if (run.firstVisibleTokenMs != null && Number.isFinite(run.firstVisibleTokenMs) && run.firstVisibleTokenMs !== ttft) {
      parts.push(`First visible ${Math.round(run.firstVisibleTokenMs)} ms`);
    }
    if (run.decodeMsExclPrefill != null && Number.isFinite(run.decodeMsExclPrefill)) {
      parts.push(`Decode ${Math.round(run.decodeMsExclPrefill)} ms`);
    }
    if (run.tokPerSec != null && Number.isFinite(run.tokPerSec)) {
      parts.push(`${run.tokPerSec.toFixed(1)} tok/s (decode)`);
    }
    if (parts.length > 0) metricsLine = parts.join(" · ");
  }
  return {
    suiteLabel,
    isLegacyV1,
    passedCount,
    failedCount,
    inconclusiveCount,
    tone: failedCount > 0 || inconclusiveCount > 0 ? "warn" : "ok",
    metricsLine,
  };
}

/** Evaluates canonical Cloak privacy-mode posture ("Local only", "Anon only", "All modes") and fails closed on unknown inputs. */
export function evaluateSwarmPosture(input: SwarmPostureInput): SwarmPostureDecision {
  const isLocalOnly = input.securityProfile === "localOnly";
  const isAnonOnly = input.securityProfile === "anonCloud";
  const isAllModes = input.securityProfile === "privateCloud";
  const knownProfile = isLocalOnly || isAnonOnly || isAllModes;

  const httpsAllowed = !input.offlineSessionEnforced && isAllModes;
  const p2pModeAllowed = !input.offlineSessionEnforced && isAllModes;
  const torAllowed = !input.offlineSessionEnforced && (isAnonOnly || isAllModes);
  const effectiveTor = input.useTorControlPlane || input.mirrorIsOnion || isAnonOnly;
  const canQueryControlPlane = !input.offlineSessionEnforced && knownProfile && (effectiveTor ? torAllowed : httpsAllowed);
  const canBrowseCatalog = input.offlineSnapshotOnly || canQueryControlPlane;

  const unavailableReason = input.offlineSessionEnforced
    ? "Peer sharing is paused while Offline Session is on."
    : !isAllModes
      ? "Peer sharing requires All modes."
      : !input.statusLoaded || input.statusError
        ? null
        : !input.sandboxEnforced
          ? (input.sandboxDetail || "Peer sharing needs a supported OS sandbox.")
          : !input.workerBinaryAvailable
            ? "The sharing helper is missing. Reinstall Cloak to use peer sharing."
            : null;
  const p2pAllowed = Boolean(p2pModeAllowed && input.statusLoaded && !input.statusError && !unavailableReason);

  const catalogBlockedReason = canBrowseCatalog
    ? null
    : input.offlineSessionEnforced
      ? "Offline Session is active. Switch to Local Snapshot to search your cached Ed25519-verified catalog with zero network egress."
      : isLocalOnly
        ? "External catalog lookups are off in Local only mode (zero external egress). Switch to All modes (or Anon only for Tor), or use Local Snapshot."
        : "Browsing requires All modes (or Anon only with Tor) and Offline Session off, or Local Snapshot.";

  const httpsBlockedReason = httpsAllowed
    ? null
    : input.offlineSessionEnforced
      ? "Downloads are paused while Offline Session is on."
      : isLocalOnly
        ? "Direct HTTPS downloads are off in Local only mode (zero external egress). Switch to All modes to download, or use Local Snapshot."
        : isAnonOnly
          ? "Direct HTTPS downloads are off in Anon only mode. Switch to All modes to download."
          : "Direct HTTPS downloads are disabled in the active privacy mode.";

  const p2pBlockedReason = p2pAllowed
    ? null
    : input.offlineSessionEnforced
      ? "Peer download is paused while Offline Session is on."
      : !isAllModes
        ? "Peer download requires All modes."
        : unavailableReason ?? "Peer download requires All modes and a confined transfer helper.";

  return {
    httpsAllowed,
    p2pModeAllowed,
    p2pAllowed,
    torAllowed,
    effectiveTor,
    canQueryControlPlane,
    canBrowseCatalog,
    canOfferClearnetOpenFaceSwitch: false,
    canOfferLocalSnapshotSwitch: !input.offlineSnapshotOnly && !canBrowseCatalog,
    unavailableReason,
    catalogBlockedReason,
    httpsBlockedReason,
    p2pBlockedReason,
  };
}

/** Translates low-level Rust FFI errors into calm, actionable user copy without hiding failures. */
export function friendlySwarmError(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return "Operation failed. Try again.";
  const lower = trimmed.toLowerCase();
  const rules: Array<[string[], string]> = [
    [["symlink", "eloop", "clone_nofollow", "non-regular"],
      "Cloak blocked a symbolic link or non-regular file for safety. Choose a folder with real model files instead of symlinks."],
    [["ed25519", "witness verification", "invalid attestation", "signature_v2", "infohash_v1", "infohash_v2", "piece_length", "hashmismatch", "size mismatch", "failed verification"],
      "Verification blocked this model because its Ed25519 signature or SHA-256 manifest did not match. Refresh the catalog or try another mirror."],
    [["corrupt gzip", "safety cap", "-byte cap", "invalid openface payload"],
      "The catalog response was malformed or exceeded Cloak's safety limit. Retry or switch to another OpenFace mirror."],
    [["insufficientspace", "no space left", "enospc"],
      "Not enough free disk space for this model and its temporary verification headroom. Free space or pick a smaller quant."],
    [["no cached openface snapshot"],
      "No local OpenFace snapshot is cached yet. Click Sync Snapshot once while online or over Tor for offline search and cross-seeding."],
    [["permissive spdx", "rightsdenied"],
      "Seeding is unavailable because this model's license is missing or outside Cloak's permissive open-weight SPDX allowlist."],
    [["tor socks", "socks5h", "tor is not running", "tor routing"],
      "Tor connection failed or is disabled in the current privacy mode. Start Tor in Anon only or All modes, or switch to openface.co or Local Snapshot."],
    [["sandboxunavailable", "confined transfer helper"],
      "The confined P2P transfer helper is unavailable. Use verified HTTPS download instead."],
  ];
  for (const [needles, message] of rules) {
    if (needles.some((needle) => lower.includes(needle))) return message;
  }
  return trimmed;
}

/** Provides clear rescue guidance for endangered (<3 seeders) models without auto-enabling seeding. */
export function endangeredRescueHint(health: string, seederCount: number, seedingEligible: boolean): string | null {
  const isEndangered = health.trim().toLowerCase() === "endangered" || seederCount < 3;
  if (!isEndangered) return null;
  if (!seedingEligible) {
    return "Low peer count (<3), download-only because the license is missing or non-permissive.";
  }
  if (seederCount <= 0) {
    return "Low availability (0 P2P · WebSeed active). Download over HTTPS, then opt in to Share (1 MiB/s) in Verified Local Bundles to preserve this swarm.";
  }
  return "Low availability (<3 peers). Download and verify, then opt in to Share in Verified Local Bundles to help keep this swarm alive.";
}

export type HardwareFitTone = "ok" | "warn" | "err" | "muted";
export interface HardwareFitVerdict { status: "comfortable" | "tight" | "tooLarge" | "unknown"; label: string; tone: HardwareFitTone; }

export function hardwareFitVerdict(sizeBytes: number, hostRamBytes: number): HardwareFitVerdict {
  if (!Number.isFinite(sizeBytes) || sizeBytes <= 0 || !Number.isFinite(hostRamBytes) || hostRamBytes <= 0) {
    return { status: "unknown", label: "Size unknown", tone: "muted" };
  }
  const ramGb = Math.max(1, Math.round(hostRamBytes / 1_073_741_824));
  const ratio = sizeBytes / hostRamBytes;
  if (ratio <= 0.55) return { status: "comfortable", label: `Fits ${ramGb} GB RAM`, tone: "ok" };
  if (ratio <= 0.78) return { status: "tight", label: `Tight on ${ramGb} GB`, tone: "warn" };
  return { status: "tooLarge", label: `Exceeds ${ramGb} GB RAM`, tone: "err" };
}

export function recommendedQuantId(options: SwarmQuantOption[], hostRamBytes: number): string | null {
  const complete = options.filter((o) => o.isComplete);
  if (complete.length === 0) return null;
  if (!Number.isFinite(hostRamBytes) || hostRamBytes <= 0) return complete[0].id;
  const budget = hostRamBytes * 0.6;
  const fitting = complete.filter((o) => o.totalBytes > 0 && o.totalBytes <= budget);
  if (fitting.length > 0) {
    for (const tag of ["q4_k_m", "q5_k_m", "q6_k", "q8_0", "iq4_xs", "q4_k_s"]) {
      const hit = fitting.find((o) => o.displayName.toLowerCase().includes(tag));
      if (hit) return hit.id;
    }
    return fitting.reduce((a, b) => (b.totalBytes > a.totalBytes ? b : a)).id;
  }
  return complete.reduce((a, b) => (b.totalBytes < a.totalBytes ? b : a)).id;
}

export function formatSpeedBps(bps: number): string {
  if (!Number.isFinite(bps) || bps <= 0) return "—";
  if (bps >= 1_000_000) return `${(bps / 1_000_000).toFixed(1)} MB/s`;
  if (bps >= 1_000) return `${Math.round(bps / 1_000)} KB/s`;
  return `${Math.round(bps)} B/s`;
}

export function isPreviewableTextPath(relPath: string): boolean {
  const trimmed = relPath.trim();
  if (!trimmed || trimmed.includes("..")) return false;
  const base = (trimmed.split("/").pop() ?? trimmed).toLowerCase();
  if (["readme", "license", "notice", ".gitattributes"].includes(base)) return true;
  const dot = base.lastIndexOf(".");
  if (dot < 0) return false;
  return ["md", "txt", "json", "py", "yaml", "yml", "jinja", "cfg", "toml", "ini", "sh", "rst", "csv"].includes(base.slice(dot + 1));
}
