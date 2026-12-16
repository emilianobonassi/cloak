import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import {
  buildCleanRoomSideBySideDiff,
  checkTaskmarketBalanceSufficiency,
  clampPercent,
  classifyArtifactPreviewHash,
  classifyDiffLines,
  computeTaskmarketGrantStatus,
  computeTaskmarketMargin,
  effectiveTaskmarketEligibility,
  filterActiveTrackedTaskIds,
  filterAndSortTaskmarketTasks,
  filterSettleableCampaignEntries,
  formatTaskmarketModelHint,
  formatTaskmarketPlural,
  formatTaskmarketRequestBodySummary,
  isSafePreviewImageDataUrl,
  isTaskmarketCommitmentClosed,
  isTaskmarketPendingApprovalPhase,
  normalizeTaskmarketList,
  resolveTaskmarketEffectiveMode,
  TASKMARKET_MODES,
  taskmarketModeMatches,
} from "../src/types/cloak.ts";
import {
  buildTaskmarketFixtureBundle,
  parseTaskmarketBlockedScenario,
  TASKMARKET_BLOCKED_SCENARIOS,
} from "./dev-fixtures/taskmarketBreakUiFixtures.ts";

const ROOT = path.resolve(import.meta.dirname, "..");
const readRel = (rel: string) => fs.readFileSync(path.join(ROOT, rel), "utf8");
const TASKMARKET_MODULE_FILES = [
  "src/components/TaskmarketWorkbench.tsx",
  "src/components/taskmarket/helpers.ts",
  "src/components/taskmarket/primitives.tsx",
  "src/components/taskmarket/ExploreTab.tsx",
  "src/components/taskmarket/WorkAndRequestTabs.tsx",
  "src/components/taskmarket/Modals.tsx",
  "src/components/taskmarket/TapAndBountyUI.tsx",
  "src/components/taskmarket/videoToGif.ts",
] as const;
const readTaskmarketSuite = () => TASKMARKET_MODULE_FILES.map(readRel).join("\n");

test("Taskmarket 10x mode filtering and sorting covers all 6 modes cleanly", () => {
  assert.deepEqual(TASKMARKET_MODES, ["all", "claim", "bounty", "auction", "pitch", "benchmark", "campaign"]);
  assert.equal(taskmarketModeMatches("auction-priority-settlement", "auction"), true);
  assert.equal(taskmarketModeMatches("campaign", "claim"), false);
  assert.equal(taskmarketModeMatches(null, "all"), true);

  const demo = buildTaskmarketFixtureBundle("demo", "windows");
  assert.equal(demo.tasks.length, 6, "demo fixture covers all 6 Taskmarket modes");
  for (const mode of ["claim", "bounty", "auction", "pitch", "benchmark", "campaign"] as const) {
    const matched = filterAndSortTaskmarketTasks(demo.tasks, { mode, sort: "default", query: "", chainId: 8453 });
    assert.equal(matched.length, 1, `expected exactly 1 demo task for mode ${mode}`);
  }

  const byNet = filterAndSortTaskmarketTasks(demo.tasks, { mode: "all", sort: "highestNet", query: "", chainId: 8453 });
  assert.equal(byNet[0].id, "tm-demo-104", "highest net reward ($17.10) sorts first");
  assert.equal(byNet[byNet.length - 1].id, "tm-demo-103", "unknown auction net reward sorts last");

  const byExpiry = filterAndSortTaskmarketTasks(demo.tasks, { mode: "all", sort: "expiringSoon", query: "", chainId: 8453 });
  assert.equal(byExpiry[0].id, "tm-demo-102", "soonest positive expiry sorts first");

  const byQuery = filterAndSortTaskmarketTasks(demo.tasks, { mode: "all", sort: "default", query: "foundry", chainId: 8453 });
  assert.equal(byQuery.length, 1);
  assert.equal(byQuery[0].id, "tm-demo-104");
});

test("Taskmarket 10x preview safety allows only base64 raster data URLs and rejects SVG/script/http URLs", () => {
  assert.equal(isSafePreviewImageDataUrl("data:image/png;base64,iVBORw0KGgo="), true);
  assert.equal(isSafePreviewImageDataUrl("data:image/jpeg;base64,/9j/4AAQ"), true);
  assert.equal(isSafePreviewImageDataUrl("data:image/webp;base64,UklGRg=="), true);
  assert.equal(isSafePreviewImageDataUrl("data:image/gif;base64,R0lGODlh"), true);
  assert.equal(isSafePreviewImageDataUrl("data:image/svg+xml;base64,PHN2Zz48L3N2Zz4="), false);
  assert.equal(isSafePreviewImageDataUrl("data:image/SVG+XML;utf8,<svg/>"), false);
  assert.equal(isSafePreviewImageDataUrl("javascript:alert(1)"), false);
  assert.equal(isSafePreviewImageDataUrl("https://example.com/image.png"), false);
  assert.equal(isSafePreviewImageDataUrl(null), false);
});

test("Taskmarket 10x diff classifier, campaign clamp, margin meter, list normalizer, and clean-room diff work deterministically", () => {
  const lines = classifyDiffLines("diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,2 +1,2 @@\n-old\n+new\n ctx");
  assert.deepEqual(lines.map((l) => l.kind), ["meta", "meta", "meta", "hunk", "del", "add", "context"]);

  assert.equal(clampPercent(142, 100), 100);
  assert.equal(clampPercent(-3, 100), 0);
  assert.equal(clampPercent(10, 0), 0);
  assert.equal(clampPercent(Number.NaN, 100), 0);
  assert.equal(clampPercent(25, 100), 25);

  const localMargin = computeTaskmarketMargin(4_275_000, 0, 2_137_500);
  assert.equal(localMargin.localZeroCost, true);
  assert.equal(localMargin.spentPct, 0);
  assert.equal(localMargin.netProfitMicroUsd, 4_275_000);

  const hotMargin = computeTaskmarketMargin(10_000_000, 7_100_000, 5_000_000);
  assert.equal(hotMargin.overBudget, true);
  assert.equal(hotMargin.spentPct, 100);
  assert.equal(hotMargin.netProfitMicroUsd, 2_900_000);

  assert.deepEqual(normalizeTaskmarketList({ bids: [{ id: "b1" }] }, ["bids", "items"]), [{ id: "b1" }]);
  assert.deepEqual(normalizeTaskmarketList([{ id: "x" }], ["bids"]), [{ id: "x" }]);
  assert.deepEqual(normalizeTaskmarketList(null, ["bids"]), []);

  const diffRows = buildCleanRoomSideBySideDiff("ProjectHeliosCore\nkeep me", "KernelAlpha\nkeep me");
  assert.equal(diffRows.length, 2);
  assert.equal(diffRows[0].changed, true);
  assert.equal(diffRows[1].changed, false);

  assert.equal(formatTaskmarketPlural(0, "bid", "bids"), "0 bids");
  assert.equal(formatTaskmarketPlural(1, "bid", "bids"), "1 bid");
  assert.equal(formatTaskmarketPlural(1284, "entry", "entries"), "1,284 entries");
  assert.equal(formatTaskmarketPlural(Number.NaN, "task", "tasks"), "0 tasks");
});

test("Taskmarket 10x Break-UI fixtures cover demo, worst, empty, one, and 1,000 rows with zero unsafe HTML or banned copy", () => {
  for (const dataset of ["demo", "worst", "empty", "one", "huge"] as const) {
    for (const os of ["windows", "linux"] as const) {
      const b = buildTaskmarketFixtureBundle(dataset, os);
      if (dataset === "empty") {
        assert.equal(b.tasks.length, 0);
        assert.equal(b.snapshot.networkGate.allowed, false);
      } else if (dataset === "one") {
        assert.equal(b.tasks.length, 1);
        assert.equal(b.snapshot.operations.length, 1);
      } else if (dataset === "huge") {
        assert.equal(b.tasks.length, 1000);
        assert.equal(b.snapshot.operations.length, 1000);
      } else if (dataset === "worst") {
        assert.ok(b.tasks.some((t) => t.hasAccessPassword));
        assert.equal(isSafePreviewImageDataUrl(b.artifactPreviewsById["deliverables/untrusted-svg.svg"]?.imageDataUrl), false);
      }
    }
  }

  for (const rel of [
    ...TASKMARKET_MODULE_FILES,
    "src/components/SendToPrivateModal.tsx",
    "src/views/LocalWorkView.tsx",
    "tests/dev-fixtures/taskmarketBreakUiFixtures.ts",
    "tests/dev-fixtures/previewFixtures.ts",
  ]) {
    const content = readRel(rel);
    assert.doesNotMatch(content, /fail-closed|fail closed|failing closed/i, `${rel} must never contain fail-closed public copy`);
    assert.doesNotMatch(content, /dangerouslySetInnerHTML/, `${rel} must never use dangerouslySetInnerHTML`);
    assert.doesNotMatch(content, /Zero XMTP|Zero-shell checks/i, `${rel} must use plain-English labels without internal jargon`);
  }
});

test("Taskmarket 10x honest artifact preview hash status never shows verified on truncated or mismatched files", () => {
  assert.deepEqual(classifyArtifactPreviewHash({ truncated: false, hashMatched: true }), {
    status: "verified",
    label: "SHA-256 verified",
    tone: "ok",
  });
  assert.deepEqual(classifyArtifactPreviewHash({ truncated: true, hashMatched: true }), {
    status: "truncated",
    label: "Truncated — SHA-256 unverified",
    tone: "warn",
  });
  assert.deepEqual(classifyArtifactPreviewHash({ truncated: true, hashMatched: false }), {
    status: "truncated",
    label: "Truncated — SHA-256 unverified",
    tone: "warn",
  });
  assert.deepEqual(classifyArtifactPreviewHash({ truncated: false, hashMatched: false }), {
    status: "mismatch",
    label: "SHA-256 mismatch",
    tone: "err",
  });
  assert.deepEqual(classifyArtifactPreviewHash({ truncated: false, hashMatched: null }), {
    status: "unverified",
    label: "Preview SHA-256 (unverified)",
    tone: "sec",
  });
  assert.deepEqual(classifyArtifactPreviewHash({ truncated: false, hashMatched: undefined }), {
    status: "unverified",
    label: "Preview SHA-256 (unverified)",
    tone: "sec",
  });
});

test("Taskmarket 10x tracked watcher IDs, commitment closures, pending approvals, campaign settle filtering, and request body summaries enforce audit invariants", () => {
  // Active trackedTaskIds: active chain only, non-terminal only, deduplicated, capped at 20.
  const ops = [
    { taskId: "t-done", phase: "completed" as const, chainId: 8453 },
    { taskId: "t-fail", phase: "failed" as const, chainId: 8453 },
    { taskId: "t-cancel", phase: "cancelled" as const, chainId: 8453 },
    { taskId: "t-other-chain", phase: "reconciling" as const, chainId: 4217 },
    { taskId: null, phase: "prepared" as const, chainId: 8453 },
    { taskId: "t-active-1", phase: "prepared" as const, chainId: 8453 },
    { taskId: "t-active-1", phase: "approved" as const, chainId: 8453 },
    ...Array.from({ length: 25 }, (_, i) => ({ taskId: `t-bulk-${i}`, phase: "dispatched" as const, chainId: 8453 })),
  ];
  const tracked = filterActiveTrackedTaskIds(ops, 8453, 20);
  assert.equal(tracked.length, 20);
  assert.equal(tracked[0], "t-active-1");
  assert.ok(!tracked.includes("t-done"));
  assert.ok(!tracked.includes("t-fail"));
  assert.ok(!tracked.includes("t-cancel"));
  assert.ok(!tracked.includes("t-other-chain"));

  // Commitment closures cover releaseTask, forfeitClaim, declineHire, campaignSettle.
  for (const kind of ["submitWork", "cancelTask", "settleTask", "releaseTask", "forfeitClaim", "declineHire", "campaignSettle"] as const) {
    assert.equal(isTaskmarketCommitmentClosed(kind), true, `${kind} must close active commitment`);
  }
  for (const kind of ["claimTask", "enterCampaign", "submitBid", "submitPitch"] as const) {
    assert.equal(isTaskmarketCommitmentClosed(kind), false, `${kind} must not close commitment`);
  }

  // Pending approvals include both prepared and approved ops.
  assert.equal(isTaskmarketPendingApprovalPhase("prepared"), true);
  assert.equal(isTaskmarketPendingApprovalPhase("approved"), true);
  assert.equal(isTaskmarketPendingApprovalPhase("reconciling"), false);
  assert.equal(isTaskmarketPendingApprovalPhase("completed"), false);
  assert.equal(isTaskmarketPendingApprovalPhase("failed"), false);

  // Campaign settle filters out settled/paid/rejected/cancelled and deduplicates.
  const workers = filterSettleableCampaignEntries([
    { id: "e1", workerAddress: "0x1111", status: "pending" },
    { id: "e2", workerAddress: "0x2222", status: "verified" },
    { id: "e3", workerAddress: "0x3333", status: "settled" },
    { id: "e4", workerAddress: "0x4444", status: "PAID" },
    { id: "e5", workerAddress: "0x5555", status: "rejected" },
    { id: "e6", workerAddress: "0x6666", status: "Cancelled" },
    { id: "e7", worker: "0x1111", status: "entered" },
    { id: "e8", worker: "0x7777", status: null },
  ]);
  assert.deepEqual(workers, ["0x1111", "0x2222", "0x7777"]);

  // Request body summary highlights payout/workerAddress/price/units/reward/pitchId and ignores empty/invalid bodies.
  assert.deepEqual(formatTaskmarketRequestBodySummary(null), []);
  assert.deepEqual(formatTaskmarketRequestBodySummary("{}"), []);
  assert.deepEqual(formatTaskmarketRequestBodySummary("not-json"), []);
  const summary = formatTaskmarketRequestBodySummary(JSON.stringify({
    note: "fast turnaround",
    payout: "0xATTACKER00000000000000000000000000000001",
    workerAddress: "0xWORKER0000000000000000000000000000000002",
    price: "2500000",
    units: 4,
    reward: "10000000",
    pitchId: "pitch-42",
  }));
  assert.deepEqual(
    summary.slice(0, 6).map((f) => f.key),
    ["payout", "workerAddress", "price", "units", "reward", "pitchId"],
  );
  assert.equal(summary[0].highlight, true);
  assert.equal(summary[0].value, "0xATTACKER00000000000000000000000000000001");
  assert.equal(summary[2].value, "$2.50 (2500000)");
  assert.equal(summary[4].value, "$10.00 (10000000)");
  assert.equal(summary[6].key, "note");
  assert.equal(summary[6].highlight, false);

  const createSummary = formatTaskmarketRequestBodySummary(
    JSON.stringify({ description: "Long public brief", reward: "4500000", auctionFloorPrice: "1000000" }),
    { omitDescription: true },
  );
  assert.ok(!createSummary.some((f) => f.key === "description"));
  assert.deepEqual(createSummary.map((f) => f.key), ["reward", "auctionFloorPrice"]);
});

test("Taskmarket 10x audit hardening invariants stay wired in TaskmarketWorkbench and SendToPrivateModal", () => {
  const wb = readTaskmarketSuite();
  const sendModal = readRel("src/components/SendToPrivateModal.tsx");

  // P0 #1: Offline Session enforcement in refresh deps, canBrowse, and background watcher.
  assert.match(wb, /const canBrowse = Boolean\(gate\?\.allowed\) && !state\.offlineSessionEnforced;/);
  assert.match(wb, /\[state\.securityProfile,\s*state\.offlineSessionEnforced,\s*phase3Status\?\.torState,\s*refresh\]/);

  // P0 #5 + P2 #17: Keyed unlockedTaskIds Set + selectedTaskIdRef guard + WAL bypassCache.
  assert.doesNotMatch(wb, /const \[privateUnlocked,\s*setPrivateUnlocked\]/);
  assert.match(wb, /const \[unlockedTaskIds,\s*setUnlockedTaskIds\]/);
  assert.match(wb, /selectedTaskIdRef\.current === taskId/);
  assert.match(wb, /"browse_tasks",\s*\{[^}]*bypassCache/);
  assert.match(wb, /"get_agent_profile",\s*\{[^}]*bypassCache/);
  assert.match(wb, /"get_requester_stats",\s*\{[^}]*bypassCache/);
  assert.match(wb, /taskId: selectedTaskId!,\s*\.\.\.\(bypassCache \? \{ bypassCache: true \}/);

  // P0 #4 + P0 #6 + P2 #14: Single outer run() in handleApproveExec, awaited refresh preserving error, legal button + request body in Modal 5.
  assert.match(wb, /const handleApproveExec = \(exec: boolean\) => run\(async \(\) => \{/);
  assert.match(wb, /await refresh\(false,\s*\{ preserveError: true \}\);/);
  assert.match(wb, /id="cloak-tm-modal-open-legal"/);
  assert.match(wb, /data-testid="cloak-tm-modal-request-body"/);

  // P1 #7 + P1 #8: expectedSha256 passed to preview, resetPreview + subsSeq invalidation, awaited prepareAndReview before closing subs.
  assert.match(wb, /"fetch_artifact_preview",\s*\{[\s\S]*?expectedSha256/);
  assert.match(wb, /const handleSubmissionDecision = async[\s\S]*?await prepareAndReview[\s\S]*?if \(prepared\)[\s\S]*?subsSeq\.invalidate\(\);[\s\S]*?resetPreview\(\);[\s\S]*?setSubs\(null\);/);

  // P1 #9: Auto-select only when selectedTaskId === null; chain switch clears selection & detail unless retaining pasted task.
  assert.match(wb, /if \(!selectedLink && selectedTaskId === null && unifiedFeedTasks\.length > 0\)/);
  assert.match(wb, /if \(chainChanged\) \{[\s\S]*?retainTaskIdRef\.current[\s\S]*?setSelectedTaskId\(null\);[\s\S]*?setSelectedLink\(null\);[\s\S]*?setMobileShowDetail\(false\);/);

  // P1 #10: Background watcher uses usePolling (no raw setInterval) and sequences syncSnap with snapshotSeq.
  assert.doesNotMatch(wb, /window\.setInterval\(/);
  assert.match(wb, /usePolling\(watcherEnabled,\s*watcherMs,\s*async \(\) => \{[\s\S]*?snapshotSeq\.next\(\)/);
  assert.match(wb, /if \(expectedSeq !== undefined && !snapshotSeq\.isCurrent\(expectedSeq\)\) return;/);

  // P1 #11 + P1 #13 + P2 #14 + P2 #15 + P2 #17: Busy guards, legalSeq, modeExtra, paused worker controls, task/wallet draft resets.
  assert.match(wb, /open=\{activityOpen\} busy=\{busy\}/);
  assert.match(wb, /open=\{tourOpen\} busy=\{busy\}/);
  assert.match(wb, /title="Setup error"/);
  assert.match(wb, /legalSeq = useSeqGuard\(\)/);
  assert.match(wb, /if \(!legalSeq\.isCurrent\(seq\)\) return;/);
  assert.match(wb, /"draft_task_request",\s*\{[\s\S]*?modeExtra/);
  assert.match(wb, /TASK_SCOPED_FORM_KEYS/);
  assert.match(wb, /clearDirty\("displayNameDraft",\s*"listingDesc",\s*"listingSkills",\s*"listingCapacity"\)/);
  assert.match(sendModal, /modalBusy = busy \|\| sweeping \|\| allocDb/);
  assert.match(sendModal, /open=\{open\} busy=\{modalBusy\}/);
});

test("Taskmarket 10x zero-pill design discipline: TaskmarketWorkbench and LocalWorkView import and render zero StatusPills", () => {
  const wb = readTaskmarketSuite();
  const localWork = readRel("src/views/LocalWorkView.tsx");
  assert.doesNotMatch(wb, /\bStatusPill\b/, "TaskmarketWorkbench.tsx must neither import nor render StatusPill");
  assert.doesNotMatch(localWork, /\bStatusPill\b/, "LocalWorkView.tsx must neither import nor render StatusPill");
  assert.doesNotMatch(
    wb,
    /rounded-full\s+bg-warn-bg\s+text-warn/,
    "Activity & Audit button must use plain tabular text counts rather than amber rounded-full pills",
  );
});

test("Taskmarket 10x P0/P1 pure state-machine helpers: private unlock, claimable mode, balance check, honest local model hint, and grant expiry", () => {
  // P0-F1: Unlocking a private password task clears access-password ineligibility while preserving other reasons.
  const lockedTask = { hasAccessPassword: true, eligibility: { eligible: false, reasons: ["Task requires an access password"] } };
  assert.deepEqual(effectiveTaskmarketEligibility(lockedTask, false), { eligible: false, reasons: ["Task requires an access password"] });
  assert.deepEqual(effectiveTaskmarketEligibility(lockedTask, true), { eligible: true, reasons: [] });

  const multiReasonTask = {
    hasAccessPassword: true,
    eligibility: { eligible: false, reasons: ["Task requires an access password", "Requires 5 completed jobs"] },
  };
  assert.deepEqual(effectiveTaskmarketEligibility(multiReasonTask, true), { eligible: false, reasons: ["Requires 5 completed jobs"] });

  // P0-F6: Only explicit claim mode is claimable — NEVER bounty or benchmark.
  assert.equal(resolveTaskmarketEffectiveMode("claim"), "claim");
  assert.equal(resolveTaskmarketEffectiveMode(null), "claim");
  assert.equal(resolveTaskmarketEffectiveMode("bounty"), "bounty");
  assert.equal(resolveTaskmarketEffectiveMode("benchmark"), "benchmark");
  assert.equal(resolveTaskmarketEffectiveMode("auction-priority-settlement"), "auction");
  assert.equal(resolveTaskmarketEffectiveMode("pitch"), "pitch");
  assert.equal(resolveTaskmarketEffectiveMode("campaign"), "campaign");

  // P0-F5: Balance pre-check differentiates sufficient, insufficient, unavailable RPC error, and unknown states.
  assert.equal(checkTaskmarketBalanceSufficiency(1_000_000, { stableMicroUsd: 2_000_000, stableSymbol: "USDC", rpcError: null }, "Base Mainnet").status, "ok");
  const short = checkTaskmarketBalanceSufficiency(5_000_000, { stableMicroUsd: 1_250_000, stableSymbol: "USDC", rpcError: null }, "Base Mainnet");
  assert.equal(short.status, "insufficient");
  assert.match(short.message ?? "", /Needs \$5\.00 USDC on Base Mainnet \(balance: \$1\.25\)/);
  const rpcErr = checkTaskmarketBalanceSufficiency(5_000_000, { stableMicroUsd: 0, stableSymbol: "OUSD", rpcError: "503" }, "Tempo Mainnet");
  assert.equal(rpcErr.status, "unavailable");
  assert.equal(checkTaskmarketBalanceSufficiency(5_000_000, null, "Base Mainnet").status, "unknown");

  // P1-F13: Never print "$0 Local" unless rec.installed && rec.fitsHardware.
  assert.deepEqual(
    formatTaskmarketModelHint({ modelId: "qwen3-8b-q4", installed: true, fitsHardware: true, missingCapability: null }, 1),
    { label: "$0 Local", needsInstall: false, tone: "ok" },
  );
  const notInstalled = formatTaskmarketModelHint({ modelId: "qwen3-8b-q4", installed: false, fitsHardware: true, missingCapability: null }, 0);
  assert.equal(notInstalled.label.includes("$0 Local"), false);
  assert.equal(notInstalled.needsInstall, true);
  assert.match(notInstalled.label, /Recommended: qwen3-8b-q4 · Not installed/);
  const tightRam = formatTaskmarketModelHint({ modelId: "qwen3-32b", installed: true, fitsHardware: false, missingCapability: "Requires >= 24 GiB RAM." }, 1);
  assert.equal(tightRam.label.includes("$0 Local"), false);
  assert.equal(tightRam.tone, "warn");
  const zeroModels = formatTaskmarketModelHint(null, 0);
  assert.equal(zeroModels.label.includes("$0 Local"), false);
  assert.equal(zeroModels.needsInstall, true);

  // P1-F17: Grant expiry and rolling 24h fee exhaustion detection.
  const nowMs = Date.parse("2026-12-15T12:00:00Z");
  assert.deepEqual(
    computeTaskmarketGrantStatus({ rollingFeeAllowanceMicroUsd: 500_000, feeSpentMicroUsd: 500_000, expiresAt: "2026-12-14T00:00:00Z", maxActiveCommitments: 1 }, nowMs),
    { expired: true, feeRemainingMicroUsd: 0, feeExhausted: true },
  );
  assert.deepEqual(
    computeTaskmarketGrantStatus({ rollingFeeAllowanceMicroUsd: 500_000, feeSpentMicroUsd: 100_000, expiresAt: "2027-01-01T00:00:00Z", maxActiveCommitments: 2 }, nowMs),
    { expired: false, feeRemainingMicroUsd: 400_000, feeExhausted: false },
  );
});

test("Taskmarket 10x P0/P1/P2 UI wiring invariants across Workbench, SendToPrivateModal, LocalWorkView, and App", () => {
  const wb = readTaskmarketSuite();
  const sendModal = readRel("src/components/SendToPrivateModal.tsx");
  const localWork = readRel("src/views/LocalWorkView.tsx");
  const appTsx = readRel("src/App.tsx");

  // P0-F6: claimable restricted strictly to effectiveMode === "claim" (never bounty or benchmark).
  assert.match(wb, /const claimable = effectiveMode === "claim" &&/);
  assert.doesNotMatch(wb, /claimable = \(isClaim \|\| isBounty \|\| isBenchmark\)/);

  // P0-F4: ensureWriteReady gates on legalStatus acceptance, never silently enables cfg.enabled, and Tour Step 3 is interactive.
  assert.match(wb, /if \(cfg && !cfg\.enabled\) \{[^}]*Taskmarket write actions are turned off/);
  assert.doesNotMatch(wb, /if \(cfg && !cfg\.enabled\) \{[^}]*update_config",\s*\{\s*enabled:\s*true\s*\}/);
  assert.match(wb, /effectiveLegal && !effectiveLegal\.accepted && effectiveLegal\.enforcementEnabled && effectiveLegal\.acceptanceAvailable/);
  assert.match(wb, /data-testid="cloak-tm-tour-network-selector"/);
  assert.match(wb, /checkTestId="cloak-tm-tour-legal-check"/);
  assert.match(wb, /acceptBtnId="cloak-tm-tour-legal-accept"/);
  assert.match(wb, /data-testid=\{checkTestId\}/);
  assert.match(wb, /Preview draft — signing not required yet/);

  // P1-F8: Evaluator tasks replace direct Pay This Worker with automatic evaluator settlement notice + Appeal Verdict.
  assert.match(wb, /subs\.hasEvaluator/);
  assert.match(wb, /Settled automatically by assigned evaluator/);

  // P1-F9: End Offline Session 1-click CTA, collapsed Explore offline card, and Darkbloom offline gate folded in LocalWorkView.
  assert.match(wb, /End Offline Session/);
  assert.match(wb, /data-testid="cloak-tm-explore-offline-card"/);
  assert.match(localWork, /securityProfile=\{state\.offlineSessionEnforced \? "localOnly" : state\.securityProfile\}/);

  // P1-F12: Modal suspend/restore prevents modal stacking.
  assert.match(wb, /suspendedModalRef/);
  assert.match(wb, /suspendModalsForOverlay/);
  assert.match(wb, /restoreSuspendedModal/);

  // P1-F14: Isolated Chat returnTo handles Taskmarket in App.tsx and chatAvailable flows through LocalWorkView -> TaskmarketWorkbench.
  assert.match(appTsx, /workTab === "taskmarket" \|\| source === "taskmarket"[\s\S]*?label:\s*"Taskmarket"/);
  assert.match(localWork, /chatAvailable=\{chatAvailable\}/);
  assert.match(wb, /chatAvailable = true/);

  // P1-F15: Private Funds deposit gated to Base Mainnet (8453) with calm non-Base caption.
  assert.match(wb, /const isBaseMainnet = \(chainId \?\? 8453\) === 8453;/);
  assert.match(wb, /Private Funds deposit is available on Base Mainnet/);

  // P1-F16/F17: Action-Graph readiness strip + evaluate_action_graph IPC + authoritative projectAuthority commitment cap + balance pre-checks.
  assert.match(wb, /data-testid="cloak-tm-readiness-strip"/);
  assert.match(wb, /"evaluate_action_graph"/);
  assert.match(wb, /cfg\?\.projectAuthority\?\.activeTaskIds\?\.length/);
  assert.match(wb, /data-testid="cloak-tm-balance-insufficient"/);
  assert.match(sendModal, /data-testid="cloak-send-private-insufficient"/);
  assert.match(sendModal, /active && active\.balanceChecked && micros > active\.stableMicroUsd/);

  // P2-F20: Unwired agent warning in Launch in Agent selector.
  assert.match(wb, /Connect MCP first/);
  assert.match(wb, /Connect Coding Agents…/);
});

test("Taskmarket 10x native virtualized scrolling replaces all ShowMoreFooter pagination with >5 inline filters", () => {
  const wb = readTaskmarketSuite();

  // Zero ShowMoreFooter imports/usages and zero legacy pagination limit states.
  assert.doesNotMatch(wb, /\bShowMoreFooter\b/, "TaskmarketWorkbench.tsx must neither import nor render ShowMoreFooter");
  assert.doesNotMatch(
    wb,
    /\b(taskLimit|artLimit|lbLimit|opLimit|aqLimit|evLimit|subLimit)\b/,
    "Legacy ShowMoreFooter pagination states must be completely removed",
  );

  // Lightweight zero-dependency VirtualList with native scroll + overscan + content-visibility fallback + >5 inline filter.
  assert.match(wb, /function VirtualList<T>/);
  assert.match(wb, /onScroll=\{handleScroll\}/);
  assert.match(wb, /scrollTop/);
  assert.match(wb, /overscan/);
  assert.match(wb, /estimatedItemHeight/);
  assert.match(wb, /contentVisibility:\s*"auto"/);
  assert.match(wb, /containIntrinsicSize:/);
  assert.match(wb, /filterThreshold\s*=\s*5/);
  assert.match(wb, /items\.length\s*>\s*filterThreshold/);

  // Explore feed + all 6 previously-paginated lists use VirtualList with inline filters when count > 5.
  assert.match(wb, /testId="cloak-tm-task-feed"/);
  assert.match(wb, /filterTestId="cloak-tm-filter-artifacts"/);
  assert.match(wb, /filterTestId="cloak-tm-filter-action-queue"/);
  assert.match(wb, /filterTestId="cloak-tm-filter-operations"/);
  assert.match(wb, /filterTestId="cloak-tm-filter-events"/);
  assert.match(wb, /filterTestId="cloak-tm-filter-leaderboard"/);
  assert.match(wb, /testId:\s*"cloak-tm-leaderboard"/);
  assert.match(wb, /filterTestId="cloak-tm-filter-submissions"/);
});

test("Taskmarket 10x blocked-state Break-UI fixtures build cleanly across all 8 readiness scenarios on Windows & Linux", () => {
  assert.deepEqual(
    TASKMARKET_BLOCKED_SCENARIOS,
    ["noWallet", "unfunded", "noModel", "offline", "wrongNetwork", "slotFull", "evaluator", "rpcError"],
  );
  assert.equal(parseTaskmarketBlockedScenario("slotFull"), "slotFull");
  assert.equal(parseTaskmarketBlockedScenario("invalidState"), null);

  for (const os of ["windows", "linux"] as const) {
    const noWallet = buildTaskmarketFixtureBundle("demo", os, "noWallet");
    assert.equal(noWallet.snapshot.walletStatus?.keyStoredInVault, false);
    assert.equal(noWallet.snapshot.config.wallet.walletAddress, null);

    const unfunded = buildTaskmarketFixtureBundle("demo", os, "unfunded");
    assert.equal(unfunded.balance.stableMicroUsd, 0);
    assert.equal(unfunded.balance.rpcError, null);

    const noModel = buildTaskmarketFixtureBundle("demo", os, "noModel");
    assert.equal(noModel.localModelsInstalledOverride, 0);
    assert.ok(Object.values(noModel.recommendations).every((r) => !r.installed));

    const offline = buildTaskmarketFixtureBundle("demo", os, "offline");
    assert.equal(offline.offlineSessionOverride, true);
    assert.equal(offline.snapshot.networkGate.allowed, false);

    const wrongNet = buildTaskmarketFixtureBundle("demo", os, "wrongNetwork");
    assert.equal(wrongNet.snapshot.config.chainId, 4217);
    assert.equal(wrongNet.tasks[0].chainId, 8453);

    const slotFull = buildTaskmarketFixtureBundle("demo", os, "slotFull");
    assert.equal(slotFull.snapshot.config.grant.maxActiveCommitments, 1);
    assert.equal(slotFull.snapshot.config.projectAuthority?.activeTaskIds.length, 1);

    const evaluator = buildTaskmarketFixtureBundle("demo", os, "evaluator");
    assert.ok(evaluator.tasks[0].settlement.evaluator);
    assert.ok(evaluator.taskDetails[evaluator.tasks[0].id].settlement.evaluator);

    const rpcError = buildTaskmarketFixtureBundle("demo", os, "rpcError");
    assert.ok(rpcError.balance.rpcError);
  }
});

test("Watchdog #2 P1-3: SendToPrivateModal requires securityProfile === 'privateCloud' (never !== 'localOnly')", () => {
  const sendModal = readRel("src/components/SendToPrivateModal.tsx");
  assert.match(sendModal, /securityProfile\s*===\s*"privateCloud"/);
  assert.doesNotMatch(sendModal, /securityProfile\s*!==\s*"localOnly"/);
  assert.doesNotMatch(sendModal, /securityProfile\s*===\s*"localOnly"/);
  assert.match(sendModal, /Cloud allowed \/ All modes required/);
  assert.doesNotMatch(sendModal, /fail-closed|fail closed|failing closed/i);
});

test("Watchdog #2 P1-4: TaskmarketWorkbench boot effect guards async writes and clears cloakWallets offline or outside privateCloud", () => {
  const wb = readRel("src/components/TaskmarketWorkbench.tsx");
  const bootMatch = wb.match(
    /useEffect\(\(\) => \{\s*let cancelled = false;[\s\S]*?\}, \[state\.securityProfile, state\.offlineSessionEnforced, phase3Status\?\.torState, refresh\]\);/,
  );
  assert.ok(bootMatch, "TaskmarketWorkbench must guard the boot effect with `let cancelled = false`");
  const boot = bootMatch[0];

  assert.match(
    boot,
    /if \(state\.offlineSessionEnforced \|\| state\.securityProfile !== "privateCloud"\) \{\s*setCloakWallets\(\[\]\);\s*\} else \{/,
  );
  assert.match(
    boot,
    /"cloak_base_wallets"[\s\S]*?if \(!cancelled && mountedRef\.current\) setCloakWallets\(r\.wallets \?\? \[\]\);/,
  );
  assert.match(
    boot,
    /detectCodingTools\(\)\.then\([\s\S]*?if \(!cancelled && mountedRef\.current\) setDetectedTools\(tools\);/,
  );
  assert.match(
    boot,
    /listGgufCatalog\(\)\.then\([\s\S]*?if \(!cancelled && mountedRef\.current\) \{\s*setLocalModelsInstalled\(/,
  );
  assert.match(boot, /return \(\) => \{\s*cancelled = true;\s*\};/);
  assert.doesNotMatch(wb, /detectCodingTools\(\)\.then\(setDetectedTools/);
});

test("Taskmarket TAP verification, cross-chain link retention, Public Gallery, and Bounty Entry GIF Composer invariants", () => {
  const suite = readTaskmarketSuite();
  assert.match(suite, /data-testid="cloak-tm-tap-card"/);
  assert.match(suite, /data-testid="cloak-tm-bounty-composer"/);
  assert.match(suite, /retainTaskIdRef/);
  assert.match(suite, /ENROL_TAP_KEY/);
  assert.match(suite, /POLL_TAP_ENROLMENT/);
  assert.match(suite, /Public Competition Gallery/);
  assert.match(suite, /resolvePreviewArtifactId/);
  assert.match(suite, /convertVideoFileToMemeGif/);
  assert.match(suite, /stage_inline_artifact/);
  assert.match(suite, /taskRequiresTap/);
  assert.match(suite, /submitRequiresPayment/);
  assert.doesNotMatch(suite, /window\.setInterval\(/);
});
