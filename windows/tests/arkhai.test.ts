import test from "node:test";
import assert from "node:assert/strict";
import { arkhaiNetworks, brief, canDismissDeal, cents, cleanDisplay, compare, createArkhaiEpochGate, dealMatchesFilter, DEFAULT_ARKHAI_REGISTRY_URL, formatBroadcastStatus, formatDealStage, getDealActionState, getNextArkhaiAction, grouped, guardedHardwareProbeCommand, initialDraft, isDeadlineExpired, isInFlightBroadcast, matchesSearch, mergeListingQuote, networkMeta, nextClientFlipMs, nextDealDeadlineMs, plural, readDraft, requestIssue, sampleHardwareProbe, sanitizeShellComment, shortHash, usd, type Draft } from "../src/lib/arkhai.ts";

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

test("Arkhai deal action states, next-action graph, proposal/demand deadline scheduling, and dedup quote merge", () => {
  const nowMs = Date.parse("2026-12-15T12:00:00Z");
  const past = "2026-12-15T11:00:00Z";
  const future = "2026-12-15T14:00:00Z";

  assert.equal(isDeadlineExpired(past, nowMs), true);
  assert.equal(isDeadlineExpired(future, nowMs), false);
  assert.equal(getDealActionState({ stage: "demand", liveBroadcast: false, reclaimDeadlineUtc: past }, nowMs).kind, "demandExpired");
  assert.equal(getDealActionState({ stage: "demand", liveBroadcast: true, broadcastStatus: "approvePending", reclaimDeadlineUtc: future }, nowMs).kind, "awaitingApproveTx");
  assert.equal(getDealActionState({ stage: "demand", liveBroadcast: true, broadcastStatus: "approveConfirmed", reclaimDeadlineUtc: future }, nowMs).kind, "resumeLock");
  assert.equal(getDealActionState({ stage: "escrowLocked", liveBroadcast: true, broadcastStatus: "pendingReceipt", escrowUid: null, reclaimDeadlineUtc: future }, nowMs).kind, "awaitingEscrowConfirm");
  assert.equal(getDealActionState({ stage: "fulfilled", liveBroadcast: true, broadcastStatus: "confirmed", escrowUid: "0x1", reclaimDeadlineUtc: future }, nowMs).kind, "fulfilledLive");
  const disputedWait = getDealActionState({ stage: "disputed", liveBroadcast: true, broadcastStatus: "confirmed", escrowUid: "0x1", reclaimDeadlineUtc: future }, nowMs);
  assert.equal(disputedWait.kind, "disputedWaiting");
  assert.match(disputedWait.remaining ?? "", /2h/);
  assert.equal(getDealActionState({ stage: "disputed", liveBroadcast: true, broadcastStatus: "confirmed", escrowUid: "0x1", reclaimDeadlineUtc: past }, nowMs).kind, "readyToReclaim");
  assert.equal(getDealActionState({ stage: "reclaimable", liveBroadcast: true, broadcastStatus: "reclaimPending", escrowUid: "0x1", reclaimDeadlineUtc: past }, nowMs).kind, "awaitingReclaimConfirm");

  // P0-2: nextDealDeadlineMs ONLY watches server-reconciled escrowLocked/arbiterCheck (never spins on expired demand/disputed/proposals).
  assert.equal(nextDealDeadlineMs([
    { stage: "demand", liveBroadcast: false, reclaimDeadlineUtc: past },
    { stage: "disputed", liveBroadcast: true, reclaimDeadlineUtc: past },
  ], nowMs), null);
  assert.equal(nextClientFlipMs(
    [{ stage: "demand", liveBroadcast: false, reclaimDeadlineUtc: past }, { stage: "disputed", liveBroadcast: true, reclaimDeadlineUtc: past }],
    [{ status: "pendingOwnerApproval", reclaimDeadlineUtc: past }],
    nowMs,
  ), null);
  assert.equal(nextClientFlipMs(
    [{ stage: "disputed", liveBroadcast: true, reclaimDeadlineUtc: future }],
    [{ status: "pendingOwnerApproval", reclaimDeadlineUtc: "2026-12-15T12:15:00Z" }],
    nowMs,
  ), Date.parse("2026-12-15T12:15:00Z"));

  // canDismissDeal blocks deals with tx hashes or in-flight broadcast statuses
  assert.equal(canDismissDeal({ stage: "demand", approveTxHash: null, escrowTxHash: null, reclaimTxHash: null, escrowUid: null, broadcastStatus: "simulated" }), true);
  assert.equal(canDismissDeal({ stage: "demand", approveTxHash: "0x1", escrowTxHash: null, reclaimTxHash: null, escrowUid: null, broadcastStatus: "approveConfirmed" }), false);
  assert.equal(canDismissDeal({ stage: "demand", approveTxHash: null, escrowTxHash: null, reclaimTxHash: null, escrowUid: null, broadcastStatus: "lockSubmitting" }), false);

  // Next-action guidance across user onboarding & portfolio states
  assert.equal(getNextArkhaiAction({ liveMode: true, network: "ethereumMainnet", postureAllowed: false, hasWallet: false, walletChecked: false, hasMinGas: false, hasUsdc: false, dealStates: [], pendingLiveProposals: 0, hasQuotes: false })?.kind, "switchSim");
  assert.equal(getNextArkhaiAction({ liveMode: true, network: "baseMainnet", postureAllowed: true, hasWallet: true, walletChecked: true, hasMinGas: true, hasUsdc: true, dealStates: [], pendingLiveProposals: 0, hasQuotes: false })?.kind, "switchMainnet");
  assert.equal(getNextArkhaiAction({ liveMode: true, network: "ethereumMainnet", postureAllowed: true, hasWallet: false, walletChecked: false, hasMinGas: false, hasUsdc: false, dealStates: [], pendingLiveProposals: 0, hasQuotes: false })?.kind, "createWallet");
  assert.equal(getNextArkhaiAction({ liveMode: true, network: "ethereumMainnet", postureAllowed: true, hasWallet: true, walletChecked: false, hasMinGas: false, hasUsdc: false, dealStates: [], pendingLiveProposals: 0, hasQuotes: false })?.kind, "checkBalances");
  assert.equal(getNextArkhaiAction({ liveMode: true, network: "ethereumMainnet", postureAllowed: true, hasWallet: true, walletChecked: true, hasMinGas: false, hasUsdc: false, dealStates: [], pendingLiveProposals: 0, hasQuotes: false })?.kind, "copyAddress");
  assert.equal(getNextArkhaiAction({ liveMode: false, network: "ethereumMainnet", postureAllowed: true, hasWallet: false, walletChecked: false, hasMinGas: false, hasUsdc: false, dealStates: [], pendingLiveProposals: 0, hasQuotes: false })?.cta, "Try Example Offers");
  assert.equal(getNextArkhaiAction({ liveMode: false, network: "ethereumMainnet", postureAllowed: true, hasWallet: false, walletChecked: false, hasMinGas: false, hasUsdc: false, dealStates: [{ kind: "terminal" }], pendingLiveProposals: 0, hasQuotes: false }), null);

  // mergeListingQuote deduplicates canonical NFC references and caps at 3
  const merged = mergeListingQuote(
    "Cafe\u0301 | H200 | 1 | 4 | USD | 3.15 | 0.00 | 2028-01-01T00:00Z\nrack-b | H200 | 1 | 4 | USD | 3.20 | 0.00 | 2028-01-01T00:00Z",
    "Caf\u00E9 | H200 | 1 | 4 | USD | 2.90 | 0.00 | 2028-01-01T00:00Z",
  );
  assert.equal(merged.split("\n").length, 2);
  assert.ok(merged.includes("2.90"));
  assert.ok(!merged.includes("3.15"));

  // 10x upgrade: (generation, revision) EpochToken & inline virtual list filter helpers
  const g2 = createArkhaiEpochGate();
  const csTok = g2.beginToken("clearSign");
  assert.equal(g2.isCurrentToken("clearSign", csTok), true);
  g2.invalidateNetworkBound();
  assert.equal(g2.isCurrentToken("clearSign", csTok), false);
  const sTok = g2.beginToken("snapshot");
  assert.equal(g2.isCurrentToken("snapshot", sTok), true);
  g2.invalidateAll();
  assert.equal(g2.isCurrentToken("snapshot", sTok), false);
  assert.ok(g2.generation() > sTok.generation);

  assert.equal(isInFlightBroadcast({ liveBroadcast: true, broadcastStatus: "pendingReceipt" }), true);
  assert.equal(isInFlightBroadcast({ liveBroadcast: false, broadcastStatus: "pendingReceipt" }), false);
  assert.equal(dealMatchesFilter({ stage: "escrowLocked", liveBroadcast: true, broadcastStatus: "pendingReceipt" }, "pendingTx"), true);
  assert.equal(dealMatchesFilter({ stage: "reclaimable", liveBroadcast: false, broadcastStatus: "simulated" }, "reclaimable"), true);
  assert.equal(dealMatchesFilter({ stage: "reclaimed", liveBroadcast: true, broadcastStatus: "reclaimed" }, "done"), true);
  assert.equal(dealMatchesFilter({ stage: "demand", liveBroadcast: false, broadcastStatus: "simulated" }, "done"), false);
  assert.equal(matchesSearch("h200", ["rack-west", "H200", null]), true);
  assert.equal(matchesSearch("b200", ["rack-west", "H200", null]), false);
  assert.equal(matchesSearch("  ", [null]), true);
});
