import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import {
  MoneriumAsyncGuard,
  computeVirtualWindow,
  evaluateMoneriumReviewGate,
  formatEurCents,
  formatIbanDisplay,
  parseEurToCents,
  validateAndNormalizeIban,
} from "../src/lib/monerium.ts";

const VIEW_PATH = path.resolve(
  import.meta.dirname,
  "../src/views/MoneriumView.tsx",
);

test("ISO 13616 IBAN MOD-97 validator normalizes valid IBANs and blocks bad checksums", () => {
  assert.equal(
    validateAndNormalizeIban("de89 3704-0044 0532 0130 00"),
    "DE89370400440532013000",
  );
  assert.equal(
    validateAndNormalizeIban("IS14 0159 2600 7654 5510 7303 39"),
    "IS140159260076545510730339",
  );
  assert.equal(validateAndNormalizeIban("DE89370400440532013001"), null);
  assert.equal(validateAndNormalizeIban("DE8937040044"), null);
  assert.equal(validateAndNormalizeIban("12345678901234567"), null);
  assert.equal(
    formatIbanDisplay("DE89370400440532013000"),
    "DE89 3704 0044 0532 0130 00",
  );
});

test("EUR parser handles exact integer cents and rejects floats/overflows/negatives", () => {
  assert.equal(parseEurToCents("125.50"), 12550);
  assert.equal(parseEurToCents("€0.01"), 1);
  assert.equal(parseEurToCents("42.5"), 4250);
  assert.equal(parseEurToCents("1000"), 100000);
  assert.equal(parseEurToCents("0"), null);
  assert.equal(parseEurToCents("0.00"), null);
  assert.equal(parseEurToCents("-5.00"), null);
  assert.equal(parseEurToCents("1.234"), null);
  assert.equal(parseEurToCents("999999999999"), null);
  assert.equal(formatEurCents(250005), "€2,500.05");
  assert.equal(formatEurCents(0), "€0.00");
});

test("ERC-7730 review gate enforces Production opt-in, risk ack, and 65-byte signature", () => {
  const validSig = "0x" + "ab".repeat(65);

  const blockedProd = evaluateMoneriumReviewGate({
    environment: "production",
    productionOptedIn: false,
    requiresRiskAck: true,
    riskAcknowledged: true,
    signatureHex: validSig,
  });
  assert.equal(blockedProd.canAuthorize, false);
  assert.match(blockedProd.blockingReason ?? "", /Production safety opt-in/);

  const blockedRisk = evaluateMoneriumReviewGate({
    environment: "sandbox",
    productionOptedIn: false,
    requiresRiskAck: true,
    riskAcknowledged: false,
    signatureHex: validSig,
  });
  assert.equal(blockedRisk.canAuthorize, false);
  assert.match(blockedRisk.blockingReason ?? "", /risk notices/);

  const blockedSig = evaluateMoneriumReviewGate({
    environment: "sandbox",
    productionOptedIn: false,
    requiresRiskAck: false,
    riskAcknowledged: false,
    signatureHex: "0x1234",
  });
  assert.equal(blockedSig.canAuthorize, false);

  const allowed = evaluateMoneriumReviewGate({
    environment: "production",
    productionOptedIn: true,
    requiresRiskAck: true,
    riskAcknowledged: true,
    signatureHex: validSig,
  });
  assert.equal(allowed.canAuthorize, true);
  assert.equal(allowed.blockingReason, null);
});

test("MoneriumAsyncGuard invalidates stale revisions and prior generations", () => {
  const guard = new MoneriumAsyncGuard();
  const r1 = guard.bumpRevision();
  assert.equal(guard.isExact(r1), true);
  const r2 = guard.bumpRevision();
  assert.equal(guard.isExact(r1), false);
  assert.equal(guard.isSameGeneration(r1), true);
  assert.equal(guard.isExact(r2), true);

  const g2 = guard.bumpGeneration();
  assert.equal(g2.generation, 2);
  assert.equal(g2.revision, 0);
  assert.equal(guard.isSameGeneration(r2), false);
  assert.equal(guard.isExact(g2), true);
});

test("computeVirtualWindow slices 1,200+ orders cleanly without rendering the full list", () => {
  const total = 1200;
  const topWindow = computeVirtualWindow(total, 76, 380, 0, 4);
  assert.equal(topWindow.startIndex, 0);
  assert.ok(topWindow.endIndex <= 15);
  assert.equal(topWindow.topPaddingPx, 0);
  assert.equal(topWindow.totalHeightPx, 1200 * 76);

  const midWindow = computeVirtualWindow(total, 76, 380, 76 * 500, 4);
  assert.equal(midWindow.startIndex, 496);
  assert.equal(midWindow.endIndex, 509);
  assert.equal(midWindow.topPaddingPx, 496 * 76);
  assert.equal(midWindow.bottomPaddingPx, (1200 - 509) * 76);

  const empty = computeVirtualWindow(0, 76, 380, 0, 4);
  assert.equal(empty.startIndex, 0);
  assert.equal(empty.endIndex, 0);
  assert.equal(empty.totalHeightPx, 0);
});

test("MoneriumView honors Calm Editorial, native virtualization, isVisible, and copy rules", () => {
  const src = fs.readFileSync(VIEW_PATH, "utf8");
  assert.doesNotMatch(src, /<StatusPill\b/, "MoneriumView must not consume StatusPill budget");
  assert.doesNotMatch(src, /\bExternalLink\b/, "Use OutsideLink instead of ExternalLink");
  assert.doesNotMatch(src, /ShowMoreFooter|PagedListFooter|PaginatedList|Show \d+ more/);
  assert.doesNotMatch(src, /fail-closed|fail closed|failing closed/i);
  assert.match(src, /isVisible:\s*boolean/);
  assert.match(src, /computeVirtualWindow/);
  assert.match(src, /OutsideLink/);
  assert.match(src, /IntegrationLogo\s+id="monerium"/);
  assert.doesNotMatch(src, /setProductionOptedIn/, "Production opt-in must come from backend");
  assert.match(src, /unlockProduction/);
  assert.match(src, /lockProduction/);
});
