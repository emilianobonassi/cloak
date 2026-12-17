import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import {
  CLOUD_PROVIDER_GROUPS, CLOUD_PROVIDER_TABS, CLOUD_PROVIDER_URLS,
  allowedCloudTabsForProfile, resolveCloudTab, resolveScreenRoute,
} from "../src/lib/navigation.ts";
import { CLOUD_PROVIDERS, cloudTabForRoute, evaluateCloudProviderState } from "../src/lib/cloudPickerState.ts";
import { DOOR_ROUTE_META, routeAllowedInProfile } from "../src/types/cloak.ts";

test("Pearl Windows/Linux navigation, route gating, and cloud picker parity", () => {
  assert.equal(DOOR_ROUTE_META.pearl.shortLabel, "Pearl");
  assert.equal(routeAllowedInProfile("pearl", "localOnly"), false);
  assert.equal(routeAllowedInProfile("pearl", "anonCloud"), false);
  assert.equal(routeAllowedInProfile("pearl", "privateCloud"), true);

  assert.ok(CLOUD_PROVIDER_TABS.some((t) => t.id === "pearl" && t.label === "Pearl"));
  assert.equal(CLOUD_PROVIDER_URLS.pearl, "https://platform.pearlresearch.ai");
  const directGroup = CLOUD_PROVIDER_GROUPS.find((g) => g.id === "direct");
  assert.ok(directGroup?.providers.includes("pearl"));

  assert.equal(resolveCloudTab("pearl", "anonCloud"), "wallets");
  assert.equal(resolveCloudTab("pearl", "privateCloud"), "pearl");
  assert.ok(allowedCloudTabsForProfile("privateCloud").includes("pearl"));
  assert.deepEqual(resolveScreenRoute("pearl"), { sphere: "localWork", localWorkTab: "pearl" });

  assert.ok(CLOUD_PROVIDERS.some((p) => p.route === "pearl" && p.tab === "pearl"));
  assert.equal(cloudTabForRoute("pearl"), "pearl");

  const missingKey = evaluateCloudProviderState("pearl", {
    state: { platform: "linux", venicePays: "key" },
    credentialsStatus: {
      hasNearKey: false, hasVeniceKey: false, hasSurplusKey: false,
      configuredProviders: [], providerKeyMeta: {},
      nearSidecarAvailable: false, nearSidecarPath: null, senderSidecarAvailable: false,
      torSocksAvailable: false, torSocksAddr: null, activeLocalServerUrl: null,
    },
    phase3Status: null, balances: null, veniceCredit: null, orbio: null, og: null, ogOpg: null,
  });
  assert.equal(missingKey.isReady, false);
  assert.equal(missingKey.actionLabel, "Add key");

  const withKey = evaluateCloudProviderState("pearl", {
    state: { platform: "windows", venicePays: "key" },
    credentialsStatus: {
      hasNearKey: false, hasVeniceKey: false, hasSurplusKey: false,
      configuredProviders: ["pearl"], providerKeyMeta: {},
      nearSidecarAvailable: false, nearSidecarPath: null, senderSidecarAvailable: false,
      torSocksAvailable: false, torSocksAddr: null, activeLocalServerUrl: null,
    },
    phase3Status: null, balances: null, veniceCredit: null, orbio: null, og: null, ogOpg: null,
  });
  assert.equal(withKey.isReady, true);
  assert.equal(withKey.creditsText, "API key");
});

test("Pearl Windows/Linux IPC & UI enforce main-window, Linux Unix-socket Tor, Tor sync, and destructive confirmation", () => {
  const winRoot = path.resolve(import.meta.dirname, "..");
  const pearlRs = fs.readFileSync(path.join(winRoot, "src-tauri/src/pearl.rs"), "utf8");
  const libRs = fs.readFileSync(path.join(winRoot, "src-tauri/src/lib.rs"), "utf8");
  const pearlView = fs.readFileSync(path.join(winRoot, "src/views/PearlView.tsx"), "utf8");

  assert.match(pearlRs, /window:\s*WebviewWindow/);
  assert.match(pearlRs, /window\.label\(\)\s*!=\s*"main"/);
  assert.match(pearlRs, /unix_socks_path\.is_some\(\)/);
  assert.match(libRs, /crate::pearl::sync_pearl_tor_setting/);
  assert.match(libRs, /crate::pearl::reserve_pearl_chat_turn/);
  assert.match(libRs, /crate::pearl::settle_pearl_chat_turn/);
  assert.match(libRs, /crate::pearl::release_pearl_chat_turn_pre_charge/);
  assert.match(libRs, /crate::pearl::is_pearl_pre_charge_code/);
  assert.match(pearlRs, /clear_pearl_receipts_preserving_spend/);
  assert.match(pearlRs, /commit_pearl_catalog_if_matching/);
  assert.match(pearlRs, /mutate_pearl_state/);
  assert.match(pearlRs, /pearl_active_spend_summary/);
  assert.match(pearlView, /disabled=\{!allowed \|\| refreshModelsAct\.busy \|\| \(Boolean\(profile\?\.viaTor\) && !torRunning\)\}[^\n]*>Test \/models</);
  assert.match(pearlView, /Confirm Clear/);
  // B10: residency & custom URL stay in local draft state and save atomically without clobbering active config.
  assert.match(pearlView, /residencyDraft === "enterpriseCustom"/);
  assert.match(pearlView, /saveProfileAct\.run\(\{\s*residency:\s*"enterpriseCustom",\s*customBaseUrl:\s*trimmed\s*\}\)/);
  assert.match(pearlView, /cancelCustomResidencyDraft/);
  // B11: UI ignores obsolete refresh_models generations and stale server responses.
  assert.match(pearlView, /refreshGenRef\.current/);
  assert.match(pearlView, /res\.stale/);
  // SM-5/SM-8/SM-9/SM-10: Stop metadata retention, partial patches, catalog purge on key removal, no Tor OR-latch, live spend refresh.
  assert.match(libRs, /pearl_progress/);
  assert.match(libRs, /clear_pearl_cached_catalog/);
  assert.match(libRs, /cloak:\/\/pearl-state-updated/);
  assert.match(pearlRs, /p\.get\("patch"\)/);
  assert.doesNotMatch(pearlRs, /cfg\.pearl_tor\s*\|\|\s*state\.profile\.via_tor/);
  assert.match(pearlView, /snapshotSeqRef\.current/);
  assert.match(pearlView, /editingLimitsRef\.current/);
  assert.match(pearlView, /onPearlStateUpdated/);
  assert.match(pearlView, /save_profile",\s*\{\s*patch\s*\}/);

  // Action-graph unblocking & state-machine fixes across Windows/Linux PearlView + pearl.rs.
  assert.match(pearlRs, /evaluate_pearl_readiness/);
  assert.match(pearlRs, /"pearl_unauthorized"[\s\S]*\| "pearl_credit_exhausted"/);
  assert.match(pearlView, /Connect your Pearl account/);
  assert.match(pearlView, /Replace Key/);
  assert.match(pearlView, /Re-test \/models/);
  assert.match(pearlView, /Use Direct HTTPS/);
  assert.match(pearlView, /Clear filters/);
  assert.match(pearlView, /No local cap/);
  assert.match(pearlView, /residency_invalid/);
  assert.match(pearlView, /Use Global/);
  assert.match(pearlView, /stillPending/);
  assert.match(pearlView, /x\.id === item\.id && x\.status === "pendingApproval"/);
  assert.doesNotMatch(pearlView, /ShowMoreFooter/);
  assert.match(pearlView, /overflow-y-auto/);

  // 10x Pearl upgrades: streaming playground, local Privacy Shield preview, session cap + reset, verified receipts, 8 coding agents.
  assert.match(pearlRs, /"preview_egress"/);
  assert.match(pearlRs, /"send_prompt"/);
  assert.match(pearlRs, /"cancel_prompt"/);
  assert.match(pearlRs, /"reset_session_spend"/);
  assert.match(pearlRs, /summarize_pearl_telemetry/);
  assert.match(pearlRs, /PEARL_CODING_AGENTS/);
  assert.match(pearlView, /onPearlStream/);
  assert.match(pearlView, /preview_egress/);
  assert.match(pearlView, /send_prompt/);
  assert.match(pearlView, /reset_session_spend/);
  assert.match(pearlView, /claude-code/);
  assert.match(pearlView, /grok-build/);
  assert.match(pearlView, /residencyVerified/);
  assert.match(pearlView, /Local AI \(\$0\.00\)|Local AI \$0\.00/);
  // Watchdog #2 P1-1 / P1-2 / P2 invariants.
  assert.match(pearlRs, /"pearl_rate_limited"/);
  assert.match(pearlRs, /tokio::sync::watch/);
  assert.match(pearlRs, /stream_err_code/);
  assert.match(pearlRs, /saw_completed/);
  assert.match(pearlRs, /pub\(crate\) fn cancel_active_playground/);
  assert.match(libRs, /crate::pearl::cancel_active_playground\(&runtime\.data_dir\)/);
  assert.match(pearlView, /cancelActiveRun/);
  assert.match(pearlView, /previewGenRef/);
  assert.match(pearlView, /residencyVerified \?\? false/);
});
