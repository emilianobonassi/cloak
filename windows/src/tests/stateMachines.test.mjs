import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { fileURLToPath } from "node:url";
import {
  createHudPromptTracker,
  createInFlightCounter,
  createKeyedBusyTracker,
  createRefreshLock,
  shouldAutoOpenShieldedWallet,
} from "../lib/stateHelpers.ts";
import { formatTime } from "../lib/format.ts";

test("createInFlightCounter keeps busy true across overlapping calls until all finish", () => {
  const c = createInFlightCounter();
  assert.equal(c.busy(), false);
  assert.equal(c.enter(), true);
  assert.equal(c.enter(), true);
  assert.equal(c.count(), 2);
  assert.equal(c.leave(), true);
  assert.equal(c.busy(), true);
  assert.equal(c.leave(), false);
  assert.equal(c.busy(), false);
  assert.equal(c.leave(), false);
  assert.equal(c.count(), 0);
});

test("createKeyedBusyTracker tracks concurrent keys independently and refcounts duplicates", () => {
  const t = createKeyedBusyTracker();
  assert.equal(t.size(), 0);
  assert.equal(t.latestKey(), null);

  t.enter("dl:qwen");
  t.enter("pin:app-1");
  assert.equal(t.isBusy("dl:qwen"), true);
  assert.equal(t.isBusy("pin:app-1"), true);
  assert.equal(t.hasPrefix("dl:"), true);
  assert.equal(t.hasPrefix("rm:"), false);
  assert.equal(t.latestKey(), "pin:app-1");

  t.enter("dl:qwen");
  t.leave("dl:qwen");
  assert.equal(t.isBusy("dl:qwen"), true, "duplicate enter requires matching leave");

  t.leave("pin:app-1");
  assert.equal(t.isBusy("pin:app-1"), false);
  assert.equal(t.isBusy("dl:qwen"), true, "finishing pin:app-1 must not clear dl:qwen");
  assert.equal(t.latestKey(), "dl:qwen");

  t.leave("dl:qwen");
  assert.equal(t.size(), 0);
  assert.equal(t.latestKey(), null);
});

test("createHudPromptTracker deduplicates retries, blocks resurrection, and isolates Prompt 1 vs Prompt 2", () => {
  const h = createHudPromptTracker(null, 2);
  assert.equal(h.accept("p1"), true);
  assert.equal(h.accept("p1"), false, "duplicate delivery of active prompt must be ignored");
  assert.equal(h.activeId(), "p1");

  // Begin resolving p1, then p2 arrives before p1 IPC returns.
  assert.equal(h.beginResolve("p1"), true);
  assert.equal(h.beginResolve("p1"), false, "duplicate resolve of p1 must be ignored");
  assert.equal(h.accept("p2"), true);
  assert.equal(h.activeId(), "p2");
  assert.equal(h.accept("p1"), false, "retried delivery of in-flight p1 must not overwrite p2");

  // p1 finishes resolving — must NOT clear p2!
  assert.deepEqual(h.finishResolve("p1", true), { shouldClearActive: false });
  assert.equal(h.activeId(), "p2");
  assert.equal(h.hasResolved("p1"), true);
  assert.equal(h.accept("p1"), false, "resolved prompt must never resurrect");

  // Failed resolve on p2 unlocks retry; successful resolve clears active.
  assert.equal(h.beginResolve("p2"), true);
  assert.deepEqual(h.finishResolve("p2", false), { shouldClearActive: false });
  assert.equal(h.beginResolve("p2"), true, "failed resolve must allow retry");
  assert.deepEqual(h.finishResolve("p2", true), { shouldClearActive: true });
  assert.equal(h.activeId(), null);

  // Bounded resolved history evicts oldest beyond maxResolved=2.
  assert.equal(h.accept("p3"), true);
  assert.equal(h.beginResolve("p3"), true);
  assert.deepEqual(h.finishResolve("p3", true), { shouldClearActive: true });
  assert.equal(h.hasResolved("p1"), false);
  assert.equal(h.hasResolved("p2"), true);
  assert.equal(h.hasResolved("p3"), true);
});

test("shouldAutoOpenShieldedWallet refuses locked wallets even when forceOpen is true", () => {
  assert.equal(shouldAutoOpenShieldedWallet({ hasWallet: true, locked: true, isOpen: false, sidecarVerified: true }, true), false);
  assert.equal(shouldAutoOpenShieldedWallet({ hasWallet: true, locked: true, isOpen: false, sidecarVerified: true }, false), false);
  assert.equal(shouldAutoOpenShieldedWallet({ hasWallet: true, locked: false, isOpen: false, sidecarVerified: true }, false), true);
  assert.equal(shouldAutoOpenShieldedWallet({ hasWallet: true, locked: false, isOpen: true, sidecarVerified: true }, false), false);
  assert.equal(shouldAutoOpenShieldedWallet({ hasWallet: true, locked: false, isOpen: true, sidecarVerified: true }, true), true);
  assert.equal(shouldAutoOpenShieldedWallet({ hasWallet: true, locked: false, isOpen: false, sidecarVerified: false }, true), false);
});

test("createRefreshLock never permanently wedges when bump() runs mid-refresh", () => {
  const lock = createRefreshLock();
  const t1 = lock.beginRefresh(false);
  assert.notEqual(t1, null);
  assert.equal(lock.isRefreshing(), true);
  assert.equal(lock.beginRefresh(false), null, "concurrent non-forced refresh is skipped");

  // Simulate runOp bumping seq while refreshAll(t1) is in flight.
  const opSeq = lock.bump();
  assert.notEqual(opSeq, t1);
  assert.equal(lock.isCurrent(t1), false, "t1 snapshot is stale and will not overwrite state");
  assert.equal(lock.endRefresh(t1), true, "endRefresh must STILL release activeRefreshSeq");
  assert.equal(lock.isRefreshing(), false, "lock must not be permanently wedged");

  // Forced refresh supersedes prior refresh cleanly.
  const t2 = lock.beginRefresh(false);
  const t3 = lock.beginRefresh(true);
  assert.notEqual(t2, null);
  assert.notEqual(t3, null);
  assert.equal(lock.endRefresh(t2), false, "stale token must not release newer forced refresh");
  assert.equal(lock.isRefreshing(), true);
  assert.equal(lock.endRefresh(t3), true);
  assert.equal(lock.isRefreshing(), false);
});

const readSrc = (rel) => readFileSync(fileURLToPath(new URL(rel, import.meta.url)), "utf8");
const stripBlock = (ts) => stripTypeScriptTypes(ts).replace(/\bexport\s+/g, "");

test("createDraftMap notifies subscribers reactively, preserves empty-text route, and chatTitle never renders 'Draft undefined'", () => {
  const src = readSrc("../lib/chatHistory.ts");
  const draftBlock = src.slice(src.indexOf("export const EMPTY_DRAFT"), src.indexOf("export interface Chat {"));
  const titleBlock = src.slice(src.indexOf("export const chatTitle"), src.indexOf("export const isEmptyChat"));
  const { EMPTY_DRAFT, createDraftMap, chatTitle } = new Function(
    "formatTime",
    `${stripBlock(draftBlock)}\n${stripBlock(titleBlock)}\nreturn { EMPTY_DRAFT, createDraftMap, chatTitle };`,
  )(formatTime);

  const map = createDraftMap();
  let notifications = 0;
  const unsub = map.subscribe(() => { notifications += 1; });

  // No-op clear/update on missing empty draft must not fire spurious notifications.
  map.clear("c1");
  map.update("c1", () => EMPTY_DRAFT);
  assert.equal(notifications, 0);

  // Empty-text draft with route MUST be preserved and emit a new immutable snapshot reference.
  const snap0 = map.read();
  map.update("c1", (d) => ({ ...d, route: "venice" }));
  const snap1 = map.read();
  assert.equal(notifications, 1);
  assert.notEqual(snap1, snap0);
  assert.equal(map.get("c1").route, "venice");
  assert.equal(map.get("c1").text, "");

  // Editing text updates reactively; clearing removes draft and notifies; unsubscribe halts notifications.
  map.update("c1", (d) => ({ ...d, text: "hello" }));
  assert.equal(notifications, 2);
  assert.equal(map.get("c1").text, "hello");
  map.clear("c1");
  assert.equal(notifications, 3);
  assert.equal(map.get("c1"), EMPTY_DRAFT);
  unsub();
  map.update("c1", (d) => ({ ...d, text: "after-unsub" }));
  assert.equal(notifications, 3);

  // chatTitle never emits "Draft undefined" or "Taskmarket draft undefined" when draftNumber is omitted.
  const baseChat = { id: "c1", created: 1_780_000_000_000, messages: [], continuedFrom: null, unreadable: false, stored: false, memoryOnly: false, pending: null, rewording: null, unsent: null, stop: null };
  const draft = { text: "unsent prompt", files: [], notice: null };
  const unnamed = chatTitle(baseChat, draft);
  assert.ok(unnamed.startsWith("Draft · ") && !unnamed.includes("undefined"), `unexpected title: ${unnamed}`);
  const tmUnnamed = chatTitle({ ...baseChat, source: "taskmarket" }, draft);
  assert.ok(tmUnnamed.startsWith("Taskmarket draft · ") && !tmUnnamed.includes("undefined"), `unexpected tm title: ${tmUnnamed}`);
  const numbered = chatTitle({ ...baseChat, draftNumber: 3 }, draft);
  assert.ok(numbered.startsWith("Draft 3 · "));
  assert.equal(chatTitle(baseChat, { text: "", files: [], notice: null, route: "venice" }), "New chat");
});

test("LocalWorkView W3 encodes ::wsl vs ::host tool choices distinctly and validates finite holdout numeric bounds", () => {
  const src = readSrc("../components/TaskmarketWorkbench.tsx");
  const toolBlock = src.slice(src.indexOf("const toolChoiceKey"), src.indexOf("const safeHttpsUrl"));
  const { toolChoiceKey, findToolByChoice } = new Function(
    `${stripBlock(toolBlock)}\nreturn { toolChoiceKey, findToolByChoice };`,
  )();

  const tools = [
    { id: "claude-code", name: "Claude Code", wsl: false },
    { id: "claude-code", name: "Claude Code", wsl: true },
  ];
  assert.equal(toolChoiceKey(tools[0]), "claude-code::host");
  assert.equal(toolChoiceKey(tools[1]), "claude-code::wsl");
  assert.equal(findToolByChoice(tools, "claude-code::host")?.wsl, false);
  assert.equal(findToolByChoice(tools, "claude-code::wsl")?.wsl, true);
  assert.equal(findToolByChoice(tools, "claude-code")?.wsl, false);
  assert.equal(findToolByChoice(tools, null), undefined);

  // Extract real handleAddHoldout validation directly from LocalWorkView.tsx.
  const holdStart = src.indexOf("const handleAddHoldout = () => {");
  const holdEnd = src.indexOf("const activeNetName =", holdStart);
  const holdFnBody = stripBlock(src.slice(holdStart, holdEnd));
  const runHoldout = (kind, expVal, maxVal) => {
    let err = null;
    const added = [];
    new Function(
      "holdoutKind", "holdoutExpected", "holdoutMax", "holdoutLabel", "holdoutTarget", "holdoutGlob", "holdoutItems",
      "setError", "setHoldoutItems", "setHoldoutLabel", "setHoldoutExpected", "setHoldoutMax",
      `${holdFnBody}\nhandleAddHoldout();`,
    )(kind, expVal, maxVal, "", "/metrics/score", "*.json", added, (e) => { err = e; }, (fn) => added.push(...fn([])), () => {}, () => {}, () => {});
    return { err, added };
  };

  for (const [lo, hi] of [["abc", "10"], ["0", "NaN"], ["Infinity", "100"], ["-Infinity", "1"], ["0", "1e999"]]) {
    const r = runHoldout("jsonNumericRange", lo, hi);
    assert.match(r.err ?? "", /valid finite numbers/i, `expected finite error for [${lo}, ${hi}]`);
    assert.equal(r.added.length, 0);
  }
  assert.match(runHoldout("jsonNumericRange", "10", "5").err ?? "", /cannot exceed maximum/i);
  assert.match(runHoldout("jsonNumericRange", "", "").err ?? "", /expected value or range bound/i);
  for (const [lo, hi] of [["0", "100"], ["0.5", ""], ["", "0.05"], ["-10.5", "0"]]) {
    const r = runHoldout("jsonNumericRange", lo, hi);
    assert.equal(r.err, null, `expected valid bounds [${lo}, ${hi}], got ${r.err}`);
    assert.equal(r.added.length, 1);
  }

  // Verify SendToPrivateModal exact integer floor math never rounds 1,239,999 micro-USDC up to 1.24 / 0.62.
  const modalSrc = readSrc("../components/SendToPrivateModal.tsx");
  const floorBlock = modalSrc.slice(modalSrc.indexOf("const formatMicroFloor"), modalSrc.indexOf("const savedRail"));
  const formatMicroFloor = new Function(`${stripBlock(floorBlock)}\nreturn formatMicroFloor;`)();
  assert.equal(formatMicroFloor(1_239_999), "1.239999");
  assert.equal(formatMicroFloor(Math.floor(1_239_999 / 2)), "0.619999");
  assert.equal(formatMicroFloor(5_000_000), "5.00");
});

test("Windows audit hardening regressions stay enforced across CSS, installer, PS1, offline UI, and WAV duration", () => {
  const css = readSrc("../styles/app.css");
  assert.match(css, /:dir\(rtl\)\s+\.answer-code pre\b/);
  assert.doesNotMatch(css, /\.answer-code pre:dir\(rtl\)/);

  const nsh = readSrc("../../src-tauri/installer/path.nsh");
  assert.match(nsh, /Delete "\$0\\chat-history\.sqlite3"/);
  assert.doesNotMatch(nsh, /Delete.*credentials\.enc|Delete.*spend-ledger\.json/i);

  const ps1 = readSrc("../../scripts/verify-funds-live.ps1");
  assert.match(ps1, /`\$0\.01.*`\$5\.00/);

  const swarmHub = readSrc("../components/ModelSwarmHub.tsx");
  assert.match(swarmHub, /\["checking",\s*"starting",\s*"downloading",\s*"verifying",\s*"stopping",\s*"seeding"\]/);
  // State-machine regressions: refreshStatus must NOT depend on runBrowse/flt (no IPC spam per keystroke),
  // Pirate Face & policy & dedupe & inspect must use sequence guards, and progress must clamp 0..100.
  assert.match(swarmHub, /pfLookupSeq\s*=\s*useSeqGuard\(\)/);
  assert.match(swarmHub, /policySeq\s*=\s*useSeqGuard\(\)/);
  assert.match(swarmHub, /dedupeSeq\s*=\s*useSeqGuard\(\)/);
  assert.match(swarmHub, /const clampPct\s*=/);
  assert.match(swarmHub, /const cleanLicense\s*=/);
  assert.doesNotMatch(swarmHub, /\}, \[statusSeq, runBrowse\]\);/);

  const swarmClientSrc = readSrc("../lib/swarmClient.ts");
  assert.match(swarmClientSrc, /export function hardwareFitVerdict/);
  assert.match(swarmClientSrc, /export function recommendedQuantId/);
  assert.match(swarmClientSrc, /export function formatSpeedBps/);
  assert.match(swarmClientSrc, /export function isPreviewableTextPath/);

  const updates = readSrc("../components/WindowsUpdates.tsx");
  assert.match(updates, /offlineSessionEnforced/);
  const feedback = readSrc("../components/FeedbackBugReportModal.tsx");
  assert.doesNotMatch(feedback, /window\.open\(/);

  const toolsSrc = readSrc("../views/WindowsWorkspaceTools.tsx");
  const wavLine = toolsSrc.split("\n").find((l) => l.startsWith("const wavSeconds ="));
  const wavSeconds = new Function(`${stripBlock(wavLine)}\nreturn wavSeconds;`)();
  assert.equal(wavSeconds(new Uint8Array(0)), 0);
  assert.equal(wavSeconds(new Uint8Array(20)), 0);
  assert.equal(wavSeconds(new Uint8Array(64)), 0);
  const validWav = new Uint8Array(44 + 32000);
  new DataView(validWav.buffer).setUint32(28, 32000, true);
  assert.equal(wavSeconds(validWav), 1);
});
