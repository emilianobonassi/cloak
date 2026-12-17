import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { LOCAL_WORK_TABS, PROVIDER_CATALOG_REGISTRY, resolveScreenRoute } from "../src/lib/navigation.ts";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const winRoot = path.resolve(__dirname, "..");
const readWin = (rel: string) => fs.readFileSync(path.join(winRoot, rel), "utf8");

test("Malibu cleanly separates portable Cloud Client (All OSes) from macOS-only Apple Silicon MLX hosting", () => {
  const entry = PROVIDER_CATALOG_REGISTRY.find((r) => r.catalogId === "malibu");
  assert.ok(entry, "malibu entry must exist in PROVIDER_CATALOG_REGISTRY");
  assert.deepEqual(entry.clientPlatforms, { macos: true, linux: true, windows: true });
  assert.deepEqual(entry.hostingPlatforms, { macos: true, linux: false, windows: false });
  assert.equal(entry.cloudTab, "malibu");
  assert.ok(!LOCAL_WORK_TABS.includes("malibu" as never), "Windows/Linux LocalWork tabs must not claim local MLX hosting");
  assert.deepEqual(resolveScreenRoute("malibu"), { sphere: "cloud", cloudTab: "malibu" });
});

test("Windows/Linux MalibuCloudPanel & Tauri IPC wire pool telemetry, agent routing, attribution, and zero pagination footers", () => {
  const panel = readWin("src/components/MalibuCloudPanel.tsx");
  const cloudView = readWin("src/views/PrivateCloudView.tsx");
  const tauriMalibu = readWin("src-tauri/src/malibu.rs");
  const ipc = readWin("src/lib/ipc.ts");

  assert.match(cloudView, /<MalibuCloudPanel/);
  assert.match(panel, /getMalibuPoolSnapshot/);
  assert.match(panel, /getMalibuAgentRoutePlan/);
  assert.match(panel, /setDefaultRoute\("malibu"\)/);
  assert.match(panel, /malibuAttribution/);
  assert.match(panel, /poolAct\.clearError\(\)/);
  assert.doesNotMatch(panel, /PaginatedList|ShowMoreFooter|PagedListFooter/);
  assert.doesNotMatch(panel, /fail[- ]?closed/i);

  assert.match(ipc, /getMalibuPoolSnapshot/);
  assert.match(ipc, /getMalibuAgentRoutePlan/);
  assert.match(tauriMalibu, /fetch_malibu_pool_snapshot/);
  assert.match(tauriMalibu, /build_malibu_agent_route_plan/);
  assert.match(tauriMalibu, /malibu_quota_exhausted/);
  assert.match(tauriMalibu, /malibu_no_ready_host/);
});
