import test from "node:test";
import assert from "node:assert/strict";
import {
  ANTSEED_OS_CAPABILITY_MATRIX,
  buildWashFlaggedSet,
  estimateOfferJobUsd,
  filterAndSortAntscanOffers,
  formatOfferPrice,
  hasSpareCapacity,
  isFreeOffer,
  isOfferWashFlagged,
  routeForOffer,
  validateAntseedRoute,
  type AntscanOfferDto,
} from "../src/lib/antseed.ts";

const OFFERS: AntscanOfferDto[] = [
  {
    id: "exp", peerId: "peerA", sellerName: "Alpha", provider: "local-llm", service: "qwen3.5-27b",
    inputUsdPerMillion: 2.0, outputUsdPerMillion: 6.0, currentLoad: 1, maxConcurrency: 4,
    sellerOnChainReputationScore: 96.5, lastSeenAtMs: 2_000,
  },
  {
    id: "free", peerId: "peerB", sellerName: "Beta", provider: "colony", service: "qwen3.5-9b",
    inputUsdPerMillion: 0, outputUsdPerMillion: 0, currentLoad: 0, maxConcurrency: 2,
    sellerOnChainReputationScore: 72.0, lastSeenAtMs: 1_000,
  },
  {
    id: "full", peerId: "peerC", sellerName: "Gamma", provider: "colony", service: "qwen3.5-9b",
    inputUsdPerMillion: 0.2, outputUsdPerMillion: 0.4, currentLoad: 2, maxConcurrency: 2,
    sellerOnChainReputationScore: 99.0, lastSeenAtMs: 3_000,
  },
];

test("antseed route formatting and validation matches Door peerId@service rules", () => {
  assert.equal(routeForOffer(OFFERS[0]), "peerA@qwen3.5-27b");
  assert.equal(validateAntseedRoute("peerA@qwen3.5-27b"), null);
  assert.equal(validateAntseedRoute("qwen3.5-9b"), null);
  assert.notEqual(validateAntseedRoute(""), null);
  assert.notEqual(validateAntseedRoute("@qwen3.5-9b"), null);
  assert.notEqual(validateAntseedRoute("peerA@"), null);
  assert.notEqual(validateAntseedRoute("a@b@c"), null);
  assert.notEqual(validateAntseedRoute("peer A@qwen"), null);
});

test("antseed offer filtering, capacity checks, job cost estimation, and sorting (no 60-item cap)", () => {
  assert.equal(isFreeOffer(OFFERS[1]), true);
  assert.equal(isFreeOffer(OFFERS[0]), false);
  assert.equal(hasSpareCapacity(OFFERS[0]), true);
  assert.equal(hasSpareCapacity(OFFERS[2]), false);
  assert.equal(formatOfferPrice(OFFERS[1]), "Free");

  const est = estimateOfferJobUsd(OFFERS[0], "review");
  assert.ok(est !== null && Math.abs(est - 0.26) < 1e-9);

  const byCost = filterAndSortAntscanOffers(OFFERS, { query: "", freeOnly: false, spareOnly: true, sortBy: "cost", workload: "review" });
  assert.deepEqual(byCost.map((o) => o.id), ["free", "exp"]);

  const byRep = filterAndSortAntscanOffers(OFFERS, { query: "", freeOnly: false, spareOnly: false, sortBy: "reputation", workload: "review" });
  assert.deepEqual(byRep.map((o) => o.id), ["full", "exp", "free"]);

  const byRecent = filterAndSortAntscanOffers(OFFERS, { query: "qwen3.5-9b", freeOnly: false, spareOnly: false, sortBy: "recent", workload: "review" });
  assert.deepEqual(byRecent.map((o) => o.id), ["full", "free"]);

  const many = Array.from({ length: 120 }, (_, i) => ({ ...OFFERS[1], id: `o-${i}` }));
  assert.equal(filterAndSortAntscanOffers(many, { query: "", freeOnly: true, spareOnly: false, sortBy: "cost", workload: "quick" }).length, 120);
});

test("antseed 3-OS capability matrix honestly distinguishes macOS native Colony from Windows/Linux", () => {
  assert.equal(ANTSEED_OS_CAPABILITY_MATRIX.length, 3);
  const mac = ANTSEED_OS_CAPABILITY_MATRIX.find((r) => r.os.includes("macOS"));
  const win = ANTSEED_OS_CAPABILITY_MATRIX.find((r) => r.os.includes("Windows"));
  const lin = ANTSEED_OS_CAPABILITY_MATRIX.find((r) => r.os.includes("Linux"));
  assert.ok(mac && mac.colony.includes("Built-in"));
  assert.ok(win && win.colony.includes("Gated"));
  assert.ok(lin && lin.colony.includes("Gated"));
});

test("antseed wash-flag matching ignores malformed sellers and non-string sellerAddress without throwing", () => {
  for (const bad of [undefined, null, {}, "nope", 42, true]) {
    assert.equal(buildWashFlaggedSet(bad).size, 0);
  }
  const washSet = buildWashFlaggedSet([
    null,
    undefined,
    "0x1111",
    99,
    { trust: { washFlagged: true } },
    { address: 12345, trust: { washFlagged: true } },
    { address: null, trust: { washFlagged: true } },
    { address: "0x1111", trust: "bad" },
    { address: "0x2222", trust: null },
    { address: "0x3333", trust: { washFlagged: false } },
    { address: "0xAaBbCc", trust: { washFlagged: true } },
  ]);
  assert.deepEqual([...washSet], ["0xaabbcc"]);
  assert.equal(isOfferWashFlagged({ sellerAddress: "0xAABBCC" }, washSet), true);
  assert.equal(isOfferWashFlagged({ sellerAddress: "0x3333" }, washSet), false);
  for (const badAddr of [undefined, null, 123, {}, [], true]) {
    assert.equal(isOfferWashFlagged({ sellerAddress: badAddr }, washSet), false);
  }
});
