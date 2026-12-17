import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const creditCardSrc = readFileSync(
  fileURLToPath(new URL("../src/components/VeniceAccountCreditSection.tsx", import.meta.url)),
  "utf8",
);
const privateCloudSrc = readFileSync(
  fileURLToPath(new URL("../src/views/PrivateCloudView.tsx", import.meta.url)),
  "utf8",
);

test("VeniceAccountCreditSection removes ShowMoreFooter and provides inline filter + native scroll", () => {
  assert.doesNotMatch(creditCardSrc, /\bShowMoreFooter\b/);
  assert.match(creditCardSrc, /\brateLimitsFilter\b/);
  assert.match(creditCardSrc, /aria-label="Filter Venice model rate limits"/);
  assert.match(creditCardSrc, /max-h-56 overflow-auto/);
});

test("VeniceAccountCreditSection gates polling on isVisible and guards on-chain holdings with monotonic generation + offline teardown", () => {
  assert.match(creditCardSrc, /isVisible\s*=\s*true/);
  assert.match(creditCardSrc, /usePolling\(\s*isVisible\s*&&\s*hasVeniceKey\s*,/);
  assert.match(creditCardSrc, /holdingsGenRef/);
  assert.match(creditCardSrc, /if\s*\(!canReachCloud\)/);
  assert.match(creditCardSrc, /setHoldings\(null\)/);
  assert.match(creditCardSrc, /clearHoldingsError\(\)/);
  assert.doesNotMatch(creditCardSrc, /fail[- ]?closed/i);
});

test("PrivateCloudView plumbs explicit isVisible lifecycle into both VeniceAccountCreditSection mount sites", () => {
  assert.match(privateCloudSrc, /VeniceAccountCreditSection[\s\S]*?canReachCloud=\{!offlineSession\}[\s\S]*?isVisible=\{activeTab === "wallets"\}/);
  assert.match(
    privateCloudSrc,
    /VeniceAccountCreditSection[\s\S]*?canReachCloud=\{profile === "privateCloud" && !offlineSession\}[\s\S]*?isVisible=\{activeTab === "venice"\}/,
  );
});
