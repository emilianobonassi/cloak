import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import {
  CLOUD_PROVIDER_GROUPS,
  CLOUD_PROVIDER_TABS,
  CLOUD_PROVIDER_URLS,
  allowedCloudTabsForProfile,
  resolveCloudTab,
  resolveScreenRoute,
} from "../src/lib/navigation.ts";
import { CLOUD_PROVIDERS, cloudTabForRoute, evaluateCloudProviderState } from "../src/lib/cloudPickerState.ts";
import { DOOR_ROUTE_META, routeAllowedInProfile } from "../src/types/cloak.ts";

test("Arcium Blackthorn Windows/Linux navigation, route gating, and cloud picker parity", () => {
  assert.equal(DOOR_ROUTE_META.blackthorn.shortLabel, "Blackthorn");
  assert.equal(routeAllowedInProfile("blackthorn", "localOnly"), false);
  assert.equal(routeAllowedInProfile("blackthorn", "anonCloud"), false);
  assert.equal(routeAllowedInProfile("blackthorn", "privateCloud"), true);

  assert.ok(CLOUD_PROVIDER_TABS.some((t) => t.id === "blackthorn" && t.label === "Blackthorn"));
  assert.equal(CLOUD_PROVIDER_URLS.blackthorn, "https://www.arcium.com/blackthorn");
  const attestedGroup = CLOUD_PROVIDER_GROUPS.find((g) => g.id === "attested");
  assert.ok(attestedGroup?.providers.includes("blackthorn"));

  assert.equal(resolveCloudTab("blackthorn", "anonCloud"), "wallets");
  assert.equal(resolveCloudTab("blackthorn", "privateCloud"), "blackthorn");
  assert.ok(allowedCloudTabsForProfile("privateCloud").includes("blackthorn"));
  assert.deepEqual(resolveScreenRoute("blackthorn"), { sphere: "cloud", cloudTab: "blackthorn" });

  assert.ok(CLOUD_PROVIDERS.some((p) => p.route === "blackthorn" && p.tab === "blackthorn"));
  assert.equal(cloudTabForRoute("blackthorn"), "blackthorn");

  const missingKey = evaluateCloudProviderState("blackthorn", {
    state: { platform: "linux", venicePays: "key" },
    credentialsStatus: {
      hasNearKey: false,
      hasVeniceKey: false,
      hasSurplusKey: false,
      configuredProviders: [],
      providerKeyMeta: {},
      nearSidecarAvailable: false,
      nearSidecarPath: null,
      senderSidecarAvailable: false,
      torSocksAvailable: false,
      torSocksAddr: null,
      activeLocalServerUrl: null,
    },
    phase3Status: null,
    balances: null,
    veniceCredit: null,
    orbio: null,
    og: null,
    ogOpg: null,
  });
  assert.equal(missingKey.isReady, false);
  assert.equal(missingKey.actionLabel, "Add key");

  const withKey = evaluateCloudProviderState("blackthorn", {
    state: { platform: "windows", venicePays: "key" },
    credentialsStatus: {
      hasNearKey: false,
      hasVeniceKey: false,
      hasSurplusKey: false,
      configuredProviders: ["blackthorn"],
      providerKeyMeta: {},
      nearSidecarAvailable: false,
      nearSidecarPath: null,
      senderSidecarAvailable: false,
      torSocksAvailable: false,
      torSocksAddr: null,
      activeLocalServerUrl: null,
    },
    phase3Status: null,
    balances: null,
    veniceCredit: null,
    orbio: null,
    og: null,
    ogOpg: null,
  });
  assert.equal(withKey.isReady, true);
  assert.equal(withKey.creditsText, "GPU-CC + MPC");
});

test("Blackthorn Tauri backend & UI uphold main-window, generation tokens, and zero pagination/jargon guards", () => {
  const winRoot = path.resolve(import.meta.dirname, "..");
  const btRs = fs.readFileSync(path.join(winRoot, "src-tauri/src/blackthorn.rs"), "utf8");
  const panel = fs.readFileSync(path.join(winRoot, "src/components/BlackthornCloudPanel.tsx"), "utf8");

  const parityRs = fs.readFileSync(path.join(winRoot, "src-tauri/src/parity_070.rs"), "utf8");
  assert.match(btRs, /window:\s*WebviewWindow/);
  assert.match(btRs, /window\.label\(\)\s*!=\s*"main"/);
  assert.match(btRs, /unix_socks_path\.is_some\(\)/);
  assert.match(btRs, /platform_io::resolve_via_tor/);
  assert.match(btRs, /parse_optional_port/);
  assert.match(btRs, /parse_optional_u64_field/);
  assert.match(btRs, /clear_blackthorn_receipts_preserving_spend/);
  assert.match(parityRs, /fn blackthorn_has_api_key/);

  assert.match(panel, /verifyGenRef\.current/);
  assert.match(panel, /probeGenRef\.current/);
  assert.match(panel, /saveGenRef\.current/);
  assert.match(panel, /invalidatePending/);
  assert.match(panel, /parseStrictPort/);
  assert.match(panel, /parseStrictUsdToMicro/);
  assert.match(panel, /Confirm Clear/);
  assert.match(panel, /overflow-y-auto/);
  assert.doesNotMatch(panel, /ShowMoreFooter|PagedListFooter/);
  assert.doesNotMatch(panel, /fail[- ]?closed/i);
});
