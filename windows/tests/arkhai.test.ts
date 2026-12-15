import test from "node:test";
import assert from "node:assert/strict";
import { arkhaiNetworks, brief, cents, cleanDisplay, compare, createArkhaiEpochGate, DEFAULT_ARKHAI_REGISTRY_URL, formatBroadcastStatus, formatDealStage, grouped, guardedHardwareProbeCommand, initialDraft, networkMeta, nextDealDeadlineMs, plural, readDraft, requestIssue, sampleHardwareProbe, sanitizeShellComment, shortHash, usd, type Draft } from "../src/lib/arkhai.ts";

const NOW = Date.parse("2026-12-13T12:00:00Z");

test("Arkhai compare excludes malformed, expired, duplicate, bidi, non-USD, mismatched, and over-budget quotes", () => {
  const base: Draft = { ...initialDraft, gpu: "H200", count: "2", hours: "4", ceiling: "50.00" };
  assert.equal(requestIssue(base), null);
  assert.equal(cents("0.01"), 1);
  assert.equal(cents("99999999.99"), 9_999_999_999);
  assert.equal(cents("-5.00"), null);
  assert.equal(cents("1.234"), null);

  // >3 rows rejected as a whole without comparing any row
  const four = Array.from({ length: 4 }, (_, i) => `V${i} | H200 | 2 | 4 | USD | 5 | 0 | 2027-01-01T00:00Z`).join("\n");
  const res4 = compare({ ...base, quotes: four }, NOW);
  assert.equal(res4.length, 1);
  assert.match(res4[0].reason ?? "", /up to three/);

  // Bidi control char, invalid calendar date (Feb 30), and expired quote
  const badRows = [
    "Bad\u202ERef | H200 | 2 | 4 | USD | 5 | 0 | 2027-01-01T00:00Z",
    "Feb30 | H200 | 2 | 4 | USD | 5 | 0 | 2026-02-30T00:00Z",
    "Expired | H200 | 2 | 4 | USD | 5 | 0 | 2026-12-13T12:00Z",
  ].join("\n");
  const resBad = compare({ ...base, quotes: badRows }, NOW);
  assert.equal(resBad.every((q) => q.reason !== null), true);
  assert.match(resBad[0].reason ?? "", /control characters/);
  assert.match(resBad[1].reason ?? "", /UTC expiry/);
  assert.match(resBad[2].reason ?? "", /Expired/);

  // Canonical NFC duplicate reference detection + over-budget exclusion + sorting cheapest first
  const mixed = [
    "Cafe\u0301 | H200 | 2 | 4 | USD | 10 | 0 | 2027-01-01T00:00Z",
    "Caf\u00E9 | H200 | 2 | 4 | USD | 8 | 0 | 2027-01-01T00:00Z",
    "SecretVendorName | H200 | 2 | 4 | USD | 10.00 | 5.00 | 2027-01-01T00:00Z",
  ].join("\n");
  const resMixed = compare({ ...base, quotes: mixed }, NOW);
  assert.equal(resMixed[0].reference, "SecretVendorName");
  assert.equal(resMixed[0].total, 4500);
  assert.equal(resMixed[0].reason, null);
  assert.equal(resMixed[1].reason, "Duplicate reference.");
  assert.equal(resMixed[2].reason, "Duplicate reference.");

  // Brief MUST NEVER include seller references or excluded rows
  const out = brief({ ...base, quotes: mixed, review: 3 }, resMixed);
  assert.ok(out.includes(`Row 3 (under review) · ${usd(4500)} total`));
  assert.ok(!out.includes("SecretVendorName"), "seller reference must never enter Chat brief");
});

test("Arkhai readDraft fails closed on corrupted, oversized, or out-of-range storage payloads", () => {
  const store = new Map<string, string>();
  (globalThis as unknown as { localStorage: Storage }).localStorage = {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => { store.set(k, v); },
    removeItem: (k: string) => { store.delete(k); },
    clear: () => { store.clear(); },
    key: () => null,
    length: 0,
  };
  assert.deepEqual(readDraft("missing"), initialDraft);
  for (const raw of [
    "{not json",
    "null",
    JSON.stringify({ ...initialDraft, review: 4 }),
    JSON.stringify({ ...initialDraft, count: "1".repeat(17) }),
    JSON.stringify({ ...initialDraft, quotes: "x".repeat(4097) }),
    JSON.stringify({ ...initialDraft, gpu: "RTX9999" }),
  ]) {
    store.set("bad", raw);
    assert.throws(() => readDraft("bad"));
  }
});

test("Arkhai network metadata, probe sanitization, and bounded sample hardware probe", () => {
  assert.equal(DEFAULT_ARKHAI_REGISTRY_URL, "https://registry.arkhai.io");
  assert.equal(arkhaiNetworks.length, 3);
  assert.equal(networkMeta(undefined).id, "ethereumMainnet");
  assert.equal(networkMeta("ethereumMainnet").chainId, 1);
  assert.equal(networkMeta("ethereumMainnet").liveEscrowSupported, true);
  assert.equal(networkMeta("baseSepolia").chainId, 84532);
  assert.equal(networkMeta("baseSepolia").liveEscrowSupported, true);
  assert.equal(networkMeta("baseMainnet").liveEscrowSupported, false);

  const cmd = guardedHardwareProbeCommand("rack-1\nrm -rf /\u202Eevil", "ark-123");
  assert.equal(cmd.split("\n").length, 2);
  assert.ok(!cmd.includes("\u202E"));
  assert.equal(sanitizeShellComment("a\nb\rc"), "a b c");

  const sample = sampleHardwareProbe("H200", 64);
  assert.equal(sample.truncated, true);
  assert.equal(sample.text.split("\n").length, 16);

  assert.equal(plural(0, "listing"), "0 listings");
  assert.equal(plural(1, "listing"), "1 listing");
  assert.equal(plural(1284, "listing"), "1,284 listings");
  assert.equal(grouped(9999), "9,999");
  assert.equal(cleanDisplay("   "), null);
  assert.equal(cleanDisplay(" rack-1 "), "rack-1");
  assert.equal(shortHash("0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), "0xaaaaaaaa…aaaaaaaa");
  assert.equal(formatBroadcastStatus("approvePending"), "Approval pending");
  assert.equal(formatBroadcastStatus("approveConfirmed"), "Approval confirmed");
  assert.equal(formatBroadcastStatus("pendingReceipt"), "Confirming…");
  assert.equal(formatDealStage("escrowLocked"), "Escrow locked");

  // P1 #5, #8, #9: Monotonic epoch gate discards stale post-await writes & deal deadline scheduler filters unconfirmed live escrows
  const gate = createArkhaiEpochGate();
  const w1 = gate.begin("wallet");
  const s1 = gate.begin("snapshot");
  assert.equal(gate.isCurrent("wallet", w1), true);
  const w2 = gate.begin("wallet");
  assert.equal(gate.isCurrent("wallet", w1), false);
  assert.equal(gate.isCurrent("wallet", w2), true);
  gate.invalidateNetworkBound();
  assert.equal(gate.isCurrent("wallet", w2), false);
  assert.equal(gate.isCurrent("snapshot", s1), true);
  gate.invalidateAll();
  assert.equal(gate.isCurrent("snapshot", s1), false);

  const nowMs = Date.parse("2026-12-15T12:00:00Z");
  const nextMs = nextDealDeadlineMs([
    { stage: "escrowLocked", liveBroadcast: true, broadcastStatus: "pendingReceipt", escrowUid: null, reclaimDeadlineUtc: "2026-12-15T12:05:00Z" },
    { stage: "escrowLocked", liveBroadcast: true, broadcastStatus: "confirmed", escrowUid: "0x11", reclaimDeadlineUtc: "2026-12-15T13:00:00Z" },
    { stage: "escrowLocked", liveBroadcast: false, reclaimDeadlineUtc: "2026-12-15T12:30:00Z" },
  ], nowMs);
  assert.equal(nextMs, Date.parse("2026-12-15T12:30:00Z"));
  assert.equal(nextDealDeadlineMs([
    { stage: "escrowLocked", liveBroadcast: false, reclaimDeadlineUtc: "2026-12-15T11:00:00Z" },
  ], nowMs), nowMs);
});
