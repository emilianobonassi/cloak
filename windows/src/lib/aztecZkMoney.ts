export const ZKMONEY_PROFILE = {
  profileId: "prod-v6",
  ensDomain: "zk.money",
  rollupVersion: 2_070_860_440,
  earlyLaunchCapUsd: 2_500,
  publicTxLimitUsd: 5_000,
  daiPortalAddress: "0xCB99C58Fe81Ae6b2cB4835e46F7b703745879042",
  teeRegistry: "0x8b705c3519169f29850d156574ec377b686bd9cd",
  expectedPcr0Hex:
    "4d28e5b10f51d67b1383f1cf738b567fe9e19efa6043d8470a5dad299d2e30c9e76e7493c0df7bb5e9c2cc2156348b73",
} as const;

export type AztecWireNetwork = "aztec-sandbox" | "aztec-testnet";
export type AztecFiatCurrency = "EUR" | "GBP" | "USD";
export type AztecTargetAsset = "OXDAI" | "DAI" | "USDC";
export type AztecZkTlsScheme =
  | "peer_tee_nitro_v3"
  | "zktls_tlsnotary_v1"
  | "zktls_primus_v1"
  | "zkemail_dkim_v1";
export type AztecZkTlsStatus =
  | "intent_ready"
  | "payment_initiated"
  | "proof_verified_locally"
  | "awaiting_desktop_approval"
  | "proving_aztec_note"
  | "approved_preview_stub"
  | "settled_shielded"
  | "rejected"
  | "expired";

export interface AztecZkTlsHandoffPointer {
  v: 1;
  sessionId: string;
  action: "fund" | "claim" | "status";
  network: AztecWireNetwork;
  fp: string;
  expiresAt: string;
}

export interface AztecPreviewHandoffSession {
  sessionId: string;
  status: AztecZkTlsStatus;
  action: "fund" | "claim";
  network: AztecWireNetwork;
  fiatCurrency: AztecFiatCurrency;
  fiatAmountMinor: number;
  expectedAmountDisplay: string;
  targetAsset: AztecTargetAsset;
  zkTlsScheme: AztecZkTlsScheme;
  revolutRevtag: string | null;
  memoTag: string | null;
  qrUrl: string;
  revision: number;
  createdAt: string;
  expiresAt: string;
}

const UUID_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const FP_RE = /^[0-9a-f]{16}$/;
const ZERO_FP = "0000000000000000";
const SHA256_PREFIX_RE = /^sha256:[0-9a-f]{64}$/;
const REVTAG_RE = /^[a-z0-9_.-]{3,32}$/;
const IBAN_RE = /\b[A-Z]{2}\d{2}[A-Z0-9]{11,30}\b/;
const PAN_RE = /\b(?:\d[ -]?){16}\b/;
const PRIVKEY_RE = /0x[0-9a-fA-F]{64}/;
const BANK_SENSITIVE = [
  "cookie:",
  "set-cookie:",
  "authorization:",
  "bearer ",
  "<!doctype",
  "<html",
  "<script",
  "revolut_session",
  "x-device-id",
  "iban",
  "cvv",
  "sort_code",
  "file://",
  "/users/",
  "c:/users/",
  "private_key",
  "seed_phrase",
  "mnemonic",
];

export function isValidSha256Digest(raw: string): boolean {
  return SHA256_PREFIX_RE.test(raw);
}

export function normalizeZkMoneyTag(input: string): string | null {
  let tag = input.trim().toLowerCase();
  if (tag.startsWith("@")) tag = tag.slice(1);
  for (const suffix of [".zk.money", ".oxidestaging.eth"]) {
    if (tag.endsWith(suffix)) {
      tag = tag.slice(0, -suffix.length);
      break;
    }
  }
  if (!tag || tag.length > 31 || tag.startsWith("-") || tag.endsWith("-")) return null;
  if (tag.length >= 4 && tag[2] === "-" && tag[3] === "-") return null;
  let seenNonUnderscore = false;
  for (const ch of tag) {
    const ok = (ch >= "a" && ch <= "z") || (ch >= "0" && ch <= "9") || ch === "_" || ch === "-";
    if (!ok) return null;
    if (ch === "_" && seenNonUnderscore) return null;
    if (ch !== "_") seenNonUnderscore = true;
  }
  return tag;
}

export function isValidNonZeroFingerprint(raw: string | null | undefined): boolean {
  if (!raw) return false;
  return FP_RE.test(raw) && raw !== ZERO_FP;
}

export function normalizeRevolutRevtag(raw: string | null | undefined): string | null {
  const cleaned = (raw ?? "").trim().toLowerCase().replace(/^@/, "");
  if (!REVTAG_RE.test(cleaned)) return null;
  if (cleaned.startsWith(".") || cleaned.endsWith(".") || cleaned.includes("..")) return null;
  return cleaned;
}

export function containsAztecSensitiveBankOrSecretLeak(raw: string): boolean {
  const norm = raw.toLowerCase().replace(/\\/g, "/");
  if (BANK_SENSITIVE.some((token) => norm.includes(token))) return true;
  return IBAN_RE.test(raw) || PAN_RE.test(raw) || PRIVKEY_RE.test(raw);
}

export function parseDecimalToMinorUnits(raw: string, decimals = 2): bigint | null {
  const cleaned = raw.trim().replace(/,/g, "");
  if (!/^\d+(?:\.\d+)?$/.test(cleaned)) return null;
  const [whole, frac = ""] = cleaned.split(".");
  if (frac.length > decimals) return null;
  const padded = frac.padEnd(decimals, "0");
  const units = BigInt(`${whole}${padded}`);
  return units > 0n ? units : null;
}

export function evaluateZkMoneyFundingQuote(asset: "DAI" | "USDC" | "USDT", amountDecimal: string) {
  const decimals = asset === "DAI" ? 18 : 6;
  const atomic = parseDecimalToMinorUnits(amountDecimal, decimals);
  if (atomic === null) return null;
  const scale = 10n ** BigInt(decimals);
  const withinEarlyLaunchCap = atomic < BigInt(ZKMONEY_PROFILE.earlyLaunchCapUsd) * scale;
  const withinPolicyLimit = atomic <= BigInt(ZKMONEY_PROFILE.publicTxLimitUsd) * scale;
  return {
    asset,
    amountAtomic: atomic.toString(),
    withinEarlyLaunchCap,
    withinPolicyLimit,
    swapsToDai: asset !== "DAI",
  };
}

export function formatFiatMinor(currency: AztecFiatCurrency, minorUnits: number): string {
  const major = Math.floor(minorUnits / 100).toLocaleString("en-US");
  const minor = String(Math.abs(minorUnits % 100)).padStart(2, "0");
  return `${currency} ${major}.${minor}`;
}

export function buildAztecHandoffQrUrl(ptr: AztecZkTlsHandoffPointer): string | null {
  if (!UUID_RE.test(ptr.sessionId) || !isValidNonZeroFingerprint(ptr.fp)) return null;
  if (Number.isNaN(Date.parse(ptr.expiresAt))) return null;
  const qs = new URLSearchParams({
    v: "1",
    sessionId: ptr.sessionId.toLowerCase(),
    action: ptr.action,
    network: ptr.network,
    fp: ptr.fp,
    expiresAt: ptr.expiresAt,
  });
  return `regentsmobile://aztec-handoff?${qs.toString()}`;
}

export function parseAztecHandoffQr(raw: string): AztecZkTlsHandoffPointer | null {
  const trimmed = raw.trim();
  if (!trimmed || trimmed.length > 1024) return null;
  if (trimmed.startsWith("{")) {
    try {
      const obj = JSON.parse(trimmed) as Record<string, unknown>;
      const typ = obj.type;
      if (obj.v !== 1 || (typ !== "aztec_handoff" && typ !== "aztec-handoff")) return null;
      return validatePointerFields(
        String(obj.sessionId ?? ""),
        String(obj.action ?? ""),
        String(obj.network ?? ""),
        String(obj.fp ?? ""),
        String(obj.expiresAt ?? ""),
      );
    } catch {
      return null;
    }
  }
  try {
    const u = new URL(trimmed);
    if (u.username || u.password || u.port || u.hash) return null;
    const custom = (u.protocol === "regentsmobile:" || u.protocol === "cloak:") && u.hostname === "aztec-handoff";
    const universal = u.protocol === "https:" && u.hostname === "regents.sh" && u.pathname === "/mobile/aztec-handoff";
    if (!custom && !universal) return null;
    if (u.searchParams.get("v") !== "1") return null;
    return validatePointerFields(
      u.searchParams.get("sessionId") ?? "",
      u.searchParams.get("action") ?? "",
      u.searchParams.get("network") ?? "",
      u.searchParams.get("fp") ?? "",
      u.searchParams.get("expiresAt") ?? "",
    );
  } catch {
    return null;
  }
}

function validatePointerFields(
  sessionId: string,
  action: string,
  network: string,
  fp: string,
  expiresAt: string,
): AztecZkTlsHandoffPointer | null {
  const lowerId = sessionId.toLowerCase();
  if (!UUID_RE.test(lowerId) || !isValidNonZeroFingerprint(fp)) return null;
  if (action !== "fund" && action !== "claim" && action !== "status") return null;
  if (network !== "aztec-sandbox" && network !== "aztec-testnet") return null;
  if (Number.isNaN(Date.parse(expiresAt))) return null;
  return { v: 1, sessionId: lowerId, action, network, fp, expiresAt };
}

export function createPreviewRevolutHandoff(params: {
  sessionId: string;
  network: AztecWireNetwork;
  fiatCurrency: AztecFiatCurrency;
  amountDecimal: string;
  targetAsset: AztecTargetAsset;
  zkTlsScheme: AztecZkTlsScheme;
  fingerprint: string;
  revolutRevtag?: string;
  memoTag?: string;
  nowMs?: number;
}): { ok: true; session: AztecPreviewHandoffSession } | { ok: false; error: string } {
  const minorBig = parseDecimalToMinorUnits(params.amountDecimal, 2);
  if (minorBig === null || minorBig < 100n || minorBig > 500_000n) {
    return { ok: false, error: "Amount must be between 1.00 and 5,000.00." };
  }
  const memo = (params.memoTag ?? "").trim().slice(0, 64) || null;
  if (memo && containsAztecSensitiveBankOrSecretLeak(memo)) {
    return { ok: false, error: "Label contains restricted banking or secret data." };
  }
  let revtag: string | null = null;
  if ((params.revolutRevtag ?? "").trim()) {
    revtag = normalizeRevolutRevtag(params.revolutRevtag);
    if (!revtag) return { ok: false, error: "Revtag must be 3-32 chars (a-z, 0-9, ., _, -)." };
  }
  const now = params.nowMs ?? Date.now();
  const createdAt = new Date(now).toISOString();
  const expiresAt = new Date(now + 15 * 60_000).toISOString();
  if (!isValidNonZeroFingerprint(params.fingerprint)) {
    return { ok: false, error: "Pair Regents Mobile in Settings before creating a handoff QR." };
  }
  const fp = params.fingerprint;
  const qrUrl = buildAztecHandoffQrUrl({
    v: 1,
    sessionId: params.sessionId,
    action: "fund",
    network: params.network,
    fp,
    expiresAt,
  });
  if (!qrUrl) return { ok: false, error: "Could not encode mobile handoff QR pointer." };
  const minor = Number(minorBig);
  return {
    ok: true,
    session: {
      sessionId: params.sessionId.toLowerCase(),
      status: "intent_ready",
      action: "fund",
      network: params.network,
      fiatCurrency: params.fiatCurrency,
      fiatAmountMinor: minor,
      expectedAmountDisplay: formatFiatMinor(params.fiatCurrency, minor),
      targetAsset: params.targetAsset,
      zkTlsScheme: params.zkTlsScheme,
      revolutRevtag: revtag,
      memoTag: memo,
      qrUrl,
      revision: 1,
      createdAt,
      expiresAt,
    },
  };
}
