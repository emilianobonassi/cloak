import test from "node:test";
import assert from "node:assert/strict";
import {
  brief, cents, compare, guardedHardwareProbeCommand, initialDraft, readDraft, requestIssue,
  sampleHardwareProbe, usd, type Draft,
} from "../src/lib/arkhai.ts";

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

test("Arkhai Phase 2D helpers sanitize shell probe comments, cap sample probes, and expose staging quote fields", () => {
  const cmd = guardedHardwareProbeCommand("rack-1\nrm -rf /\r\u202Eevil", "deal-9\t\u2028bad");
  const lines = cmd.split("\n");
  assert.equal(lines.length, 2);
  assert.ok(lines[0].startsWith("# Arkhai SCM hardware probe"));
  assert.ok(!lines[0].includes("\r") && !lines[0].includes("\u202E") && !lines[0].includes("\u2028"));
  assert.equal(lines[1], "nvidia-smi --query-gpu=name,memory.total,ecc.mode.current --format=csv,noheader");

  const small = sampleHardwareProbe("H200", 3);
  assert.equal(small.truncated, false);
  assert.equal(small.text.split("\n").length, 3);

  const huge = sampleHardwareProbe("B200", 99);
  assert.equal(huge.truncated, true);
  assert.equal(huge.text.split("\n").length, 16);

  const base: Draft = { ...initialDraft, gpu: "H200", count: "2", hours: "4", ceiling: "60.00" };
  const [q] = compare({ ...base, quotes: "rack-a | H200 | 2 | 4 | USD | 10.50 | 3.00 | 2027-01-01T00:00Z" }, NOW);
  assert.equal(q.reason, null);
  assert.equal(q.rateCents, 1050);
  assert.equal(q.feeCents, 300);
  assert.equal(q.termHours, 4);
  assert.equal(q.gpuCount, 2);
  assert.equal(q.gpuModel, "H200");
});
