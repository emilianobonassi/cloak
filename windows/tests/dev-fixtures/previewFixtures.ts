// Dev-only browser preview fixtures (`pnpm dev` outside Tauri); dynamically imported behind `import.meta.env.DEV`.
// Unifies the general Break-UI dataset engine (`breakUiFixtures.ts`) with the rich Taskmarket 10x presets (`taskmarketBreakUiFixtures.ts`).
import type * as T from "../../src/types/cloak";
import {
  defined,
  getPreviewConfig,
  previewRpc as basePreviewRpc,
  setPreviewConfig,
  type BreakDataset,
  type PreviewConfig,
  type PreviewOs,
} from "./breakUiFixtures";
import {
  buildTaskmarketFixtureBundle,
  parseTaskmarketBlockedScenario,
  type TaskmarketBlockedScenario,
} from "./taskmarketBreakUiFixtures";
import {
  YUKON_CACHE_KEY,
  type YukonCache,
  type YukonCheckoutInspectReply,
  type YukonReceipt,
  type YukonSharedLedgerEntry,
  type YukonSubmissionOp,
  type YukonTrack,
} from "../../src/lib/yukon";

interface YukonPreviewBundle {
  tracks: YukonTrack[];
  cache: YukonCache;
  ops: YukonSubmissionOp[];
  ledger: YukonSharedLedgerEntry[];
  inspection: YukonCheckoutInspectReply;
}

function buildYukonFixtureBundle(dataset: BreakDataset): YukonPreviewBundle {
  const isW = dataset === "worst" || dataset === "huge";
  const count = dataset === "empty" ? 0 : dataset === "one" ? 1 : dataset === "huge" ? 1_000 : isW ? 4 : 2;
  const evalUuid = "11111111-1111-4111-8111-111111111111";
  const nowIso = new Date().toISOString();
  const tracks: YukonTrack[] = Array.from({ length: count }, (_, i) => {
    const id = `7fad96f1-b6aa-4799-9fa9-${String(i + 1).padStart(12, "0")}`;
    const pareto = isW && i === 0;
    return {
      id, name: isW && i === 0 ? "northwind/benachrichtigungseinstellungen-pareto-v12" : `regents/kernel-bench-${i + 1}`,
      status: i === 2 ? "paused" : "open",
      title: isW && i === 0
        ? "Aleksandra Wiśniewska-Kowalczyk · نور الهدى <script>alert(1)</script> [Pareto]"
        : `labinius.fast Benchmark #${i + 1}`,
      requirements: isW
        ? "Ubuntu 24.04 x86_64 AVX-512 · bartholomew.fitzgerald@northwind-industries-holdings.example.com"
        : "Ubuntu 24.04 x86_64",
      measure: pareto ? "Multiple objectives · Pareto" : "Median of five trials · ms · lower wins",
      evalKey: pareto ? `${evalUuid}:pareto:-+` : `${evalUuid}:scalar:-`,
      page: `bench-${i + 1}`, pilot: i % 2 === 0 ? "x86" : "inkling",
      description: isW ? "Đặng Thị Ngọc Hân · 王秀英 · Paramètres de confidentialité et de sécurité." : "Minimize median prover wall time.",
      sourceUrl: "https://github.com/Layr-Labs/labinius-fast-challenge",
      closesAt: isW && i === 1 ? "2024-01-01T00:00:00Z" : "2028-01-01T00:00:00Z",
      crypto: i % 3 === 0, linuxRequired: i % 2 === 0, canInspect: true,
      editablePaths: ["solution/src/lib.rs"],
      objectives: pareto ? [{ name: "Latency (ms)", direction: "-" }, { name: "Recall", direction: "+" }] : null,
      maxSubmissionBytes: 16_777_216, bestScoreValue: isW && i === 0 ? 12.345 : 18.4, higherIsBetter: false,
      summaryLines: [isW ? "Catalog best · 12.345 ms · 1,284 submissions" : "Catalog best · 18.4 ms"],
      ruleLines: [{ text: "Deterministic output required.", mono: false }],
    };
  });
  const first = tracks[0];
  const fileCount = dataset === "one" ? 1 : isW ? 80 : 3;
  const inspection: YukonCheckoutInspectReply = {
    inspectedAt: nowIso, scopeLabel: isW ? "solution/benachrichtigungseinstellungen-v12" : "solution",
    manifestSha256: "626ddcd8618c9b691a783655fd26c6a99abe8d63ea79d318229ad2627d7c900a", manifestVerified: true,
    totalBytes: isW ? 18_000_000 : 4_096 * fileCount,
    files: Array.from({ length: fileCount }, (_, i) => ({
      id: `solution/src/kernel_${i}.rs`, digest: "a".repeat(64), bytes: 4_096, binary: false, executable: false,
    })),
    preflightFindings: dataset === "one"
      ? [{ path: "solution/src/kernel_0.rs", line: 12, kind: "API Key" }]
      : isW
        ? Array.from({ length: 30 }, (_, i) => ({
            path: `solution/src/secret_${i}.rs`,
            line: i + 1,
            kind: "Stripe Restricted Key",
          }))
        : [],
  };
  const byTrack: YukonCache["byTrack"] = {};
  const ops: YukonSubmissionOp[] = [];
  const ledger: YukonSharedLedgerEntry[] = [];
  if (first) {
    const subCount = dataset === "huge" ? 1_000 : dataset === "one" ? 1 : isW ? 40 : 4;
    const submissions: YukonReceipt[] = Array.from({ length: subCount }, (_, i) => ({
      id: `20000000-0000-4000-8000-${String(i + 1).padStart(12, "0")}`, benchmarkId: first.id,
      solver: isW && i === 0
        ? "bartholomew.fitzgerald@northwind-industries-holdings.example.com · 👩🏽‍💻 Priya"
        : isW && i === 1
          ? "Đặng Thị Ngọc Hân · نور الهدى"
          : `solver-${i + 1}`,
      decision: i === 0 ? "Accepted" : i === 1 ? "Rejected" : "Pending", createdAt: "2026-12-14T08:00:00Z",
      promotionStatus: i === 0 ? "promoted" : null, score: isW && i === 1 ? null : `${12 + i}.4`,
      scoreValue: isW && i === 1 ? null : 12 + i + 0.4, claimedScoreText: i === 0 ? "11.98" : null,
      isAccepted: i === 0,
      submittedRev: "abcdef0123456789",
      evaluatedRev: "fedcba9876543210",
      promotedRev: i === 0 ? "1122334455667788" : null,
      details: [],
    }));
    const frontier = submissions.slice(0, 6).filter((r) => r.scoreValue != null).map((r, idx) => ({
      id: r.id,
      solver: r.solver,
      createdAt: r.createdAt,
      scoreText: r.score ?? "—",
      scoreValue: r.scoreValue!,
      isRecord: idx === 0,
      promoted: idx === 0,
    }));
    const paretoPoints = isW ? [
      { id: submissions[0].id, solver: "northwind-extreme · نور الهدى", x: 12.3, y: 0.994, onFrontier: true, promoted: true },
      { id: submissions[1]?.id ?? submissions[0].id, solver: "王秀英 · second", x: 18.2, y: 0.97, onFrontier: true, promoted: false },
    ] : [];
    const expCount = dataset === "one" ? 1 : isW ? 28 : 2;
    const experiments = Array.from({ length: expCount }, (_, i) => ({
      id: `30000000-0000-4000-8000-${String(i + 1).padStart(12, "0")}`, createdAt: nowIso,
      lens: (["profiler", "transfer", "systems", "contrarian"] as const)[i % 4],
      hypothesis: isW && i === 0
        ? "Benachrichtigungseinstellungen — <script>alert(1)</script> نور الهدى · fuse AVX-512 kernel"
        : `Experiment #${i + 1}: reduce allocation churn`,
      targetFile: "solution/src/lib.rs", baselineMs: 24.0, trialsMs: dataset === "one" ? [18.4] : [18.4, 18.1, 18.2, 18.0, 18.3],
      status: (
        i === 0 ? "Frontier win" : i === 1 ? "Dead end" : "Planned"
      ) as YukonCache["byTrack"][string]["experiments"][number]["status"],
      notes: isW && i === 0 ? "Observed via Cloak Incognito · Đặng Thị Ngọc Hân" : "", recordedBy: i === 0 ? "Claude Code" : null,
    }));
    ledger.push({
      id: "40000000-0000-4000-8000-000000000001", trackId: first.id, createdAt: nowIso, lens: "systems",
      hypothesis: "Agent-logged MCP hypothesis: hoist scratch buffer out of hot loop", targetFile: "solution/src/lib.rs",
      baselineMs: 21.0, trialsMs: [17.9, 18.0, 17.8], status: "running", notes: "Logged via cloak_yukon_ledger", recordedBy: "Claude Code",
    });
    byTrack[first.id] = {
      history: {
        submissions,
        leaderboard: {
          leaderIds: submissions.slice(0, 3).map((s) => s.id),
          evalKey: first.evalKey,
          frontier,
          paretoPoints,
        },
      },
      resultsDate: nowIso,
      savedReceipt: isW
        ? {
            receipt: { ...submissions[0], decision: "Pending", score: "13.0" },
            savedAt: nowIso,
            lastSeenAt: nowIso,
            missingSince: null,
          }
        : undefined,
      inspections: [inspection], experiments,
    };
    const hugeStaged: Array<[string, string | null, string | null, boolean]> =
      dataset === "huge" ? Array.from({ length: 8 }, () => ["staged", null, null, false]) : [];
    const phaseSpecs: Array<[string, string | null, string | null, boolean]> = dataset === "one"
      ? [["staged", null, null, false]]
      : isW
        ? [
            ["needsAttention", "org-enterprise/deepseek-r1-benachrichtigungseinstellungen", "claude-code", false],
            ["approved", "claude-sonnet-4", "claude", true],
            ["pendingOwnerApproval", "qwen3.5-35b-a3b · نور الهدى", "codex", false],
            ["staged", null, null, false],
            ["checkingSubmission", "claude-sonnet-4", "claude", false],
            ["promoted", "claude-sonnet-4", "claude", false],
            ...hugeStaged,
          ]
        : [
            ["pendingOwnerApproval", "claude-sonnet-4", "claude", false],
            ["approved", "claude-sonnet-4", "claude", false],
          ];
    phaseSpecs.forEach(([phase, model, harness, expired], idx) => {
      const approvalExpiry = expired ? "2024-01-01T00:00:00Z" : new Date(Date.now() + 240_000).toISOString();
      const statusNote = expired
        ? "Local approval expired — re-open for fresh review."
        : phase === "needsAttention"
          ? "No conclusive receipt found in public history. Verify on Yukon without re-sending."
          : "Frozen locally.";
      ops.push({
        opId: `50000000-0000-4000-8000-${String(idx + 1).padStart(12, "0")}`,
        createdAt: nowIso, updatedAt: nowIso, phase,
        proposedBy: isW && idx === 0 ? "bartholomew.fitzgerald@northwind-industries-holdings.example.com" : "Claude Code",
        trackId: first.id, trackName: first.name, trackTitle: first.title,
        scopeLabel: isW && idx === 0 ? "solution/benachrichtigungseinstellungen-v12/lib.rs" : "solution",
        manifestVerified: true, totalBytes: 4_096 * (idx + 1),
        files: [{ id: "solution/src/lib.rs", digest: "a".repeat(64), bytes: 4_096, binary: false, executable: false }],
        model, harness, publicNote: "Preview benchmark note", candidateSha256: `sha256:${"c".repeat(64)}`,
        approval: phase === "approved" ? { expiresAtRfc3339: approvalExpiry } : null,
        approvalDigest: phase === "approved" ? `sha256:${"d".repeat(64)}` : null,
        dispatchCount: ["needsAttention", "checkingSubmission", "promoted"].includes(phase) ? 1 : 0,
        statusNote,
        nativeCliSubmitEnabled: false,
      });
    });
  }
  return {
    tracks, ops, ledger, inspection,
    cache: { tracks, catalogDate: dataset === "empty" ? undefined : nowIso, selectedId: first?.id, byTrack },
  };
}

function seedYukonPreviewStorage(bundle: YukonPreviewBundle) {
  if (typeof localStorage === "undefined") return;
  try { localStorage.setItem(YUKON_CACHE_KEY, JSON.stringify(bundle.cache)); } catch { /* ignore */ }
}

export {
  getPreviewConfig as getUnifiedPreviewConfig,
  initialPreviewTargetScreen,
  subscribePreviewEvent,
  type BreakDataset,
  type PreviewConfig,
  type PreviewDir,
  type PreviewOs,
} from "./breakUiFixtures";
export { TASKMARKET_BLOCKED_SCENARIOS, type TaskmarketBlockedScenario } from "./taskmarketBreakUiFixtures";

const initial = getPreviewConfig();
const initialTmState: TaskmarketBlockedScenario | null = typeof window !== "undefined"
  ? parseTaskmarketBlockedScenario(new URLSearchParams(window.location.search).get("tmState"))
  : null;
let activeTmState: TaskmarketBlockedScenario | null = initialTmState;
let previewOfflineOverride: boolean | null = activeTmState === "offline" ? true : null;
let tmBundle = buildTaskmarketFixtureBundle(initial.dataset, initial.os, activeTmState);
let yukonBundle = buildYukonFixtureBundle(initial.dataset);
seedYukonPreviewStorage(yukonBundle);

export function setUnifiedPreviewConfig(patch: Partial<PreviewConfig> & { platform?: PreviewOs; tmState?: TaskmarketBlockedScenario | null }): PreviewConfig {
  const current = getPreviewConfig();
  const next = {
    dataset: patch.dataset ?? current.dataset,
    os: patch.os ?? patch.platform ?? current.os,
    dir: patch.dir ?? current.dir,
  };
  if ("tmState" in patch) {
    activeTmState = patch.tmState ?? null;
    previewOfflineOverride = activeTmState === "offline" ? true : null;
  }
  setPreviewConfig(next);
  tmBundle = buildTaskmarketFixtureBundle(next.dataset, next.os, activeTmState);
  yukonBundle = buildYukonFixtureBundle(next.dataset);
  seedYukonPreviewStorage(yukonBundle);
  if (typeof window !== "undefined") {
    const url = new URL(window.location.href);
    if (activeTmState) url.searchParams.set("tmState", activeTmState);
    else url.searchParams.delete("tmState");
    window.history.replaceState(null, "", url.toString());
    window.dispatchEvent(new CustomEvent("cloak-break-ui-preset-changed", {
      detail: { dataset: next.dataset === "huge" ? "1000" : next.dataset, platform: next.os, dir: next.dir, tmState: activeTmState },
    }));
  }
  return next;
}

function handleTaskmarket(action: string, p: Record<string, unknown>, securityProfile: T.SecurityProfile, platform: PreviewOs): unknown {
  const tmSnap = tmBundle.snapshot;
  const now = new Date().toISOString();
  tmSnap.config.securityProfile = securityProfile;
  const torOk = !tmSnap.config.requireTor || tmBundle.torRunning || Boolean(tmSnap.config.torSocksPort || tmSnap.config.torSocksUnixPath);
  tmSnap.networkGate = {
    allowed: securityProfile === "privateCloud" && torOk,
    securityProfile,
    requireTor: tmSnap.config.requireTor,
    torSocksPort: tmSnap.config.torSocksPort,
    torSocksUnixPath: tmSnap.config.torSocksUnixPath ?? null,
    computePolicy: tmSnap.config.computePolicy,
    reason: securityProfile !== "privateCloud" ? "Switch Allowed connections to Cloud allowed to browse live Taskmarket tasks." : !torOk ? "Tor SOCKS5 unavailable (preview)" : null,
  };
  const wsPath = (tid: string) => (platform === "linux"
    ? `/home/dev/.local/share/regents-cloak/taskmarket/workspaces/${tid}`
    : `C:\\Users\\dev\\AppData\\Local\\Regents\\Cloak\\taskmarket\\workspaces\\${tid}`);
  const handlers: Record<string, () => unknown> = {
    update_config: () => { Object.assign(tmSnap.config, defined(p, new Set(["securityProfile", "torSocksPort", "walletAddress"]))); if ("walletAddress" in p) tmSnap.config.wallet.walletAddress = (p.walletAddress as string | null) ?? null; return structuredClone(tmSnap); },
    update_grant: () => { Object.assign(tmSnap.config.grant, defined(p)); return structuredClone(tmSnap); },
    pin_withdrawal: () => { const pin = { chainId: Number(p.chainId), pinnedAddress: String(p.address ?? "") }; tmSnap.config.withdrawalPins[String(pin.chainId)] = pin; return structuredClone(pin); },
    verify_withdrawal: () => { const pin = tmSnap.config.withdrawalPins[String(p.chainId)]; return pin && (!p.serverReported || pin.pinnedAddress.toLowerCase() === String(p.serverReported).toLowerCase()) ? { verified: true, pinnedAddress: pin.pinnedAddress } : { verified: false, reason: "Withdrawal pin missing or mismatched against live server" }; },
    create_wallet: () => { const addr = "0x71C7656EC7ab88b098defB751B7401B5f6d8976F"; tmSnap.config.wallet.walletAddress = addr; tmSnap.walletStatus = { configured: true, walletAddress: addr, keyStoredInVault: true, secretBacking: platform === "linux" ? "Linux Secret Service" : "Windows DPAPI", secretBackingOsManaged: true }; return structuredClone(tmSnap.walletStatus); },
    list_submissions: () => {
      const tid = String(p.taskId ?? "");
      if (tmBundle.submissionsByTask[tid]) return structuredClone(tmBundle.submissionsByTask[tid]);
      const first = Object.values(tmBundle.submissionsByTask)[0];
      return first ? structuredClone({ ...first, taskId: tid || first.taskId }) : ({ taskId: tid || "task-1", count: 0, submissions: [] } satisfies T.TaskmarketSubmissionListDto);
    },
    get_submission_manifest: () => {
      const sid = String(p.submissionId ?? "");
      if (tmBundle.manifestsBySubmission[sid]) return structuredClone(tmBundle.manifestsBySubmission[sid]);
      const first = Object.values(tmBundle.manifestsBySubmission)[0];
      return first ? structuredClone({ ...first, submissionId: sid || first.submissionId }) : ({ taskId: String(p.taskId ?? "task-1"), submissionId: sid || "sub-1", artifacts: [], allArtifactsHaveSha256: true } satisfies T.TaskmarketSubmissionManifestDto);
    },
    highlighted_tasks: () => ({ tasks: structuredClone(tmBundle.tasks.slice(0, 2)) }),
    browse_tasks: () => {
      const filter = (p.filter ?? {}) as { q?: string; mode?: string };
      const q = String(filter.q ?? "").trim().toLowerCase();
      const m = String(filter.mode ?? "").trim().toLowerCase();
      const filtered = tmBundle.tasks.filter((t) => {
        if (m && !(t.mode ?? "").toLowerCase().startsWith(m)) return false;
        if (!q) return true;
        return `${t.title} ${t.descriptionPreview} ${t.referenceCode ?? ""} ${t.tags.join(" ")}`.toLowerCase().includes(q);
      });
      return { raw: { tasks: filtered }, tasks: structuredClone(filtered) };
    },
    get_task: () => {
      const tid = String(p.taskId ?? "");
      if (tmBundle.taskDetails[tid]) return structuredClone(tmBundle.taskDetails[tid]);
      const summary = tmBundle.tasks.find((t) => t.id === tid || t.referenceCode === tid);
      if (summary) return structuredClone({ ...summary, description: summary.descriptionPreview, feedback: null, checks: [], metricDescription: summary.metricDescription ?? null, metricTarget: summary.metricTarget ?? null, pendingActions: ["claimTask"], raw: summary });
      const fallback = Object.values(tmBundle.taskDetails)[0];
      if (!fallback) throw new Error(`Task ${tid} not found`);
      return structuredClone(fallback);
    },
    get_task_link: () => {
      const link = String(p.link ?? "");
      const matched = tmBundle.tasks.find((t) => link.includes(t.id) || (t.referenceCode && link.includes(t.referenceCode)));
      const tid = matched?.id ?? tmBundle.tasks[0]?.id ?? "";
      return handlers.get_task.call(null) && (tmBundle.taskDetails[tid] ? structuredClone(tmBundle.taskDetails[tid]) : handlers.get_task());
    },
    wallet_balance: () => structuredClone({ ...tmBundle.balance, chainId: Number(p.chainId ?? tmSnap.config.chainId) }),
    create_isolated_workspace: () => { const tid = String((p.task as { id?: string } | undefined)?.id ?? p.taskId ?? "task"); return { taskId: tid, workspacePath: wsPath(tid), promptSeed: `Work strictly inside isolated workspace for ${tid}. Read TASK_BRIEF.md and satisfy CHECKS.json.` }; },
    recommend_model: () => {
      const rawTask = (p.task ?? p.rawTask) as { id?: string } | undefined;
      if (rawTask?.id && tmBundle.recommendations[rawTask.id]) return structuredClone(tmBundle.recommendations[rawTask.id]);
      return { category: "docs-writing", modelId: "inkling-mini-ora-2.6bpw", adapterId: null, rationale: "Balanced local writing & synthesis at $0.", fitsHardware: true, installed: true, missingCapability: null };
    },
    recommend_models_batch: () => structuredClone(tmBundle.recommendations),
    get_requester_stats: () => {
      const addr = String(p.address ?? "");
      const exact = tmBundle.requesterStatsByAddress[addr] ?? Object.values(tmBundle.requesterStatsByAddress)[0];
      return structuredClone(exact ?? { address: addr, totalTasksCreated: 0, completedCount: 0, selfAwardCount: 0, cancelledAfterSubmissionsCount: 0, expiredNoActionCount: 0, expiredAfterRejectionsCount: 0, requesterTimeoutCount: 0, sponsoredTaskDefaultCount: 0, totalSubmissionAttempts: 0, totalUniqueWorkers: 0, completionRatePct: 0, trustTier: "new", warningReasons: [] });
    },
    check_task_entry: () => {
      const tid = String(p.taskId ?? "");
      return structuredClone(tmBundle.entryChecksByTask[tid] ?? { taskId: tid, wallet: tmSnap.config.wallet.walletAddress, eligible: true, countedJobs: 5, requiredJobs: 0, rating: 95, requiredRating: null, reason: null });
    },
    get_agent_profile: () => {
      if (!tmBundle.agentProfile) throw new Error("No agent profile configured.");
      return structuredClone(tmBundle.agentProfile);
    },
    set_display_name: () => {
      if (tmBundle.agentProfile) {
        const nextName = (p.displayName as string | null) ?? null;
        tmBundle.agentProfile.displayName = nextName;
        tmBundle.agentProfile.displayNameCustom = Boolean(nextName);
      }
      return { ok: true, displayName: p.displayName ?? null };
    },
    update_agent_listing: () => {
      const ch = (p.change ?? {}) as Record<string, unknown>;
      if (tmBundle.agentProfile) {
        if (typeof ch.listed === "boolean") tmBundle.agentProfile.listed = ch.listed;
        if (typeof ch.availability === "string") tmBundle.agentProfile.availability = ch.availability;
        if (typeof ch.capacity === "number") tmBundle.agentProfile.capacity = ch.capacity;
        if (typeof ch.description === "string" || ch.description === null) tmBundle.agentProfile.description = ch.description as string | null;
        if (Array.isArray(ch.specialties)) tmBundle.agentProfile.specialties = ch.specialties.map(String);
      }
      return { ok: true };
    },
    list_bids: () => ({ bids: structuredClone(tmBundle.bidsByTask[String(p.taskId ?? "")] ?? []) }),
    list_pitches: () => ({ pitches: structuredClone(tmBundle.pitchesByTask[String(p.taskId ?? "")] ?? []) }),
    list_campaign_entries: () => ({ entries: structuredClone(tmBundle.campaignEntriesByTask[String(p.taskId ?? "")] ?? []) }),
    list_hooks: () => structuredClone(Object.values(tmBundle.hooksByAddress)),
    get_hook: () => {
      const addr = String(p.address ?? "");
      return structuredClone(tmBundle.hooksByAddress[addr] ?? { address: addr, chainId: tmSnap.config.chainId, name: "Task Hook", description: "Custom task validation hook", category: "validation", verified: false, activeTaskCount: 1 });
    },
    list_sponsored_vaults: () => structuredClone(tmBundle.sponsoredVaults),
    verify_private_access: () => ({ unlocked: true, taskId: String(p.taskId ?? "") }),
    list_private_viewers: () => ({ viewers: [] }),
    add_private_viewer: () => ({ ok: true, viewerAddress: String(p.viewerAddress ?? "") }),
    fetch_artifact_preview: () => {
      const aid = String(p.artifactId ?? "");
      const exact = tmBundle.artifactPreviewsById[aid] ?? Object.values(tmBundle.artifactPreviewsById)[0];
      if (exact) return structuredClone(exact);
      return {
        taskId: String(p.taskId ?? "task-1"), submissionId: (p.submissionId as string | null) ?? null, artifactId: aid,
        fileName: String(p.fileName ?? aid), mimeType: String(p.mimeType ?? "text/plain"), renderKind: "text",
        textPreview: "Preview text for deliverable.", imageDataUrl: null, csvHeaders: [], csvRows: [], sizeBytes: 32,
        truncated: false, sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        safety: { flagged: false, riskLevel: "low", reasons: [] }, untrustedDataWarning: "External submission preview — read-only.",
      } satisfies T.TaskmarketArtifactPreviewDto;
    },
    list_wakeup_filters: () => ({ filters: structuredClone(tmBundle.wakeupFilters) }),
    create_wakeup_filter: () => {
      const next: T.TaskmarketWakeupFilterDto = { id: `wf-${Date.now()}`, name: String(p.name ?? "Filter"), status: "active", source: "market_event", matcher: (p.matcher ?? {}) as Record<string, unknown> };
      tmBundle.wakeupFilters = [next, ...tmBundle.wakeupFilters];
      return structuredClone(next);
    },
    mark_events_seen: () => { tmSnap.queuedNotificationIds = []; return { ok: true }; },
    my_work_overview: () => structuredClone(tmBundle.myWorkOverview),
    scan_workspace_deliverables: () => {
      const tid = String(p.taskId ?? "");
      return { taskId: tid, files: structuredClone(tmBundle.workspaceDeliverablesByTask[tid] ?? []) };
    },
    build_sandbox_solve_plan: () => {
      const task = (p.task ?? {}) as Partial<T.TaskmarketRichTaskDetailDto>;
      const tid = String(task.id ?? p.taskId ?? "tm-demo-101");
      const reward = Number(task.netRewardMicroUsd ?? task.rewardMicroUsd ?? 2_000_000);
      return {
        taskId: tid, title: task.title ?? tid, mode: task.mode ?? "claim", workspacePath: wsPath(tid),
        prompt: `You are working inside an isolated Cloak workspace for ${tid}. Produce final deliverables inside ${wsPath(tid)} without credentials or personal data.`,
        recommendedModel: String(p.recommendedModel ?? "cloak-auto-economy"),
        rewardMicroUsd: reward, maxCloudSpendMicroUsd: Math.round(reward * 0.5),
        checksSummary: ["nonEmptyText", "fileSizeBounds <= 10 MB"],
        envVars: [["CLOAK_TASK_ID", tid], ["CLOAK_ROUTE_MODE", "cloak-auto-economy"], ["CLOAK_TASK_WORKSPACE", wsPath(tid)]],
      } satisfies T.TaskmarketSandboxSolvePlanDto;
    },
    load_sandbox_holdout_results: () => ({ verdicts: structuredClone(tmBundle.holdoutVerdictsBySubmission[String(p.submissionId ?? "")] ?? []) }),
    record_sandbox_holdout_result: () => ({ ok: true }),
    clear_cache: () => ({ cleared: true }),
    stage_and_check_artifact: () => {
      const art: T.TaskmarketSnapshotDto["artifacts"][number] = {
        artifactId: `art-preview-${Date.now()}`, taskId: String(p.taskId ?? "tm-demo-101"),
        fileName: String(p.fileName ?? "deliverable.csv"), mimeType: String(p.mimeType ?? "text/csv"),
        role: String(p.role ?? "final"), sizeBytes: 1024, frozenSha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        checkReport: { passed: true, hasUnsupported: false, results: [{ check: "nonEmptyText", status: "passed", detail: "Validated locally" }], checkedAt: now },
        leakScan: { passed: true, secretCount: 0, piiCount: 0, findings: [] }, verificationLevel: "localBytesChecked", createdAt: now,
      };
      tmSnap.artifacts = [art, ...tmSnap.artifacts];
      return structuredClone(art);
    },
    abstract_task: () => {
      const brief = String(p.brief ?? "");
      const aliases = Array.isArray(p.customAliases) ? (p.customAliases as Array<{ original: string; alias: string; category: string }>) : [];
      let redacted = brief;
      let count = 0;
      for (const a of aliases) {
        if (a.original && redacted.includes(a.original)) {
          redacted = redacted.split(a.original).join(a.alias);
          count += 1;
        }
      }
      if (count === 0 && brief.trim()) {
        redacted = brief.replace(/\bNorthwind\b/gi, "OrgAlpha").replace(/\bAcme\b/gi, "OrgBeta");
        count = redacted !== brief ? 1 : 0;
      }
      return {
        cleanRoomId: `cr-preview-${Date.now()}`, abstractedBrief: redacted, abstractedFiles: [],
        aliasCount: Math.max(aliases.length, count), replacementsApplied: count, strippedCommentCount: 0,
        aliasPreview: aliases, residualDisclosureScan: { passed: true, secretCount: 0, piiCount: 0, findings: [] },
        honestBoundaryNote: "Aliases stay encrypted on this PC and are never uploaded to Taskmarket.",
      } satisfies T.TaskmarketCleanRoomAbstractResultDto;
    },
    draft_task_request: () => ({
      draftId: `draft-preview-${Date.now()}`, draftSha256: "sha256:1234abcd", readyToPropose: true,
      disclosureScan: { passed: true, findings: [] }, cleanRoomId: (p.cleanRoomId as string | null) ?? null,
    } satisfies T.TaskmarketDraftTaskResultDto),
    prepare_create_task_from_draft: () => handlers.prepare_op(),
    inspect_submission_quarantined: () => ({
      taskId: String(p.taskId ?? "tm-demo-101"), submissionId: String(p.submissionId ?? "sub-demo-01"),
      verificationLevel: "chainCommitmentVerified", commitmentVerified: true, allChecksPassed: true, allHashesMatched: true,
      safetyRiskLevel: "low", safetyReasons: [], untrustedDataWarning: "External submission inspected in local quarantine.",
      files: [{ fileName: "invoices-q4.csv", actualSha256: "e3b0c44298fc", sizeBytes: 18_432, hashMatched: true, checkReport: { passed: true, results: [{ check: "csvNormalized", status: "passed", detail: "180 rows valid" }] }, previewText: null, previewTruncated: false }],
      holdoutReport: null,
    } satisfies T.TaskmarketQuarantinedReportDto),
    build_harness_launch_plan: () => ({
      toolId: String(p.toolId ?? "claude-code"), toolName: String(p.toolName ?? "Claude Code"), mode: "cli",
      command: "claude", args: [], cwd: String(p.workspacePath ?? wsPath("tm-demo-101")),
      env: { CLOAK_TASK_ID: String(p.taskId ?? "tm-demo-101"), CLOAK_ROUTE_MODE: "cloak-auto-economy" },
      shellCommand: `cd "${String(p.workspacePath ?? wsPath("tm-demo-101"))}" && CLOAK_TASK_ID=${String(p.taskId ?? "tm-demo-101")} CLOAK_ROUTE_MODE=cloak-auto-economy claude`,
    } satisfies T.HarnessLaunchPlanDto),
    run_local_disclosure_review: () => ({
      flagged: false, concerns: [], summary: "No secrets, company names, or sensitive credentials detected in draft.",
      modelId: "local-privacy-guard", advisoryDisclaimer: "Advisory local check only.",
    } satisfies T.TaskmarketAdvisoryReviewDto),
    record_outcome: () => { tmSnap.playbookCount += 1; return { entry: p, leaderboard: tmSnap.modelLeaderboard, playbookCount: tmSnap.playbookCount }; },
    match_playbook: () => ({ matches: structuredClone(tmBundle.playbookMatches), leaderboard: structuredClone(tmSnap.modelLeaderboard) }),
    export_lora_jsonl: () => ({ outputPath: tmBundle.exportPath, exportedCount: tmSnap.playbookCount }),
    dismiss_scout_alert: () => { if (tmSnap.scoutAlerts) for (const a of tmSnap.scoutAlerts) if (a.alertId === p.alertId) a.dismissed = true; return { dismissed: true }; },
    legal_status: () => structuredClone(tmBundle.legalStatus),
    legal_documents: () => {
      const enforced = Boolean(tmBundle.legalStatus.enforcementEnabled);
      const avail = tmBundle.legalStatus.acceptanceAvailable ?? enforced;
      return {
        bundleVersion: tmBundle.legalStatus.currentBundleVersion ?? "2026-10-draft-5",
        bundleDigest: tmBundle.legalStatus.currentBundleDigest ?? "sha256:9f8e7d6c",
        bundleStatus: enforced ? "active" : "draft",
        effectiveAt: null,
        publishedAt: now,
        acceptanceAvailable: avail,
        enforcementEnabled: enforced,
        acceptanceStatement: "I agree to the combined Taskmarket Terms.",
        sections: [
          { key: "terms", title: "Terms of Service", version: tmBundle.legalStatus.currentBundleVersion ?? "2026-10-draft-5", url: "https://api.taskmarket.dev/legal-documents/terms", sha256: "sha256:9f8e7d6c", sha256Verified: true, markdown: "# Taskmarket Terms of Service\n\nVerified via SHA-256." },
          { key: "privacy", title: "Privacy Policy", version: tmBundle.legalStatus.currentBundleVersion ?? "2026-10-draft-5", url: "https://api.taskmarket.dev/legal-documents/privacy", sha256: "sha256:9f8e7d6c", sha256Verified: true, markdown: "# Privacy Policy\n\nMinimal wallet-only telemetry." },
        ],
        combinedMarkdown: "# Taskmarket Legal Terms & Policies\n\nVerified via SHA-256.",
        fromCache: Boolean(previewOfflineOverride),
        versionChangedSinceCache: Boolean(tmBundle.legalStatus.versionChanged),
        enforcementActivatedSinceCache: Boolean(tmBundle.legalStatus.enforcementActivated),
      };
    },
    evaluate_action_graph: () => {
      const inp = p as T.TaskmarketActionGraphInputDto;
      const blockers: T.TaskmarketActionBlockerDto[] = [];
      const netName = tmSnap.config.chainId === 4217 ? "Tempo Mainnet" : tmSnap.config.chainId === 84532 ? "Base Sepolia" : tmSnap.config.chainId === 42431 ? "Tempo Moderato" : "Base Mainnet";
      const tokenSym = tmSnap.config.chainId === 4217 || tmSnap.config.chainId === 42431 ? "OUSD" : "USDC";
      if (inp.offlineSessionEnforced) {
        blockers.push({ code: "CLOAK_OFFLINE_SESSION_ACTIVE", severity: "blocking", title: "Offline Session is active", detail: "Network browsing, syncing, and Taskmarket actions are paused while Offline Session is on.", nextStepLabel: "End Offline Session", recoveryAction: "DISABLE_OFFLINE_SESSION" });
      } else if (securityProfile !== "privateCloud") {
        blockers.push({ code: "CLOAK_NETWORK_GATE_BLOCKED", severity: "blocking", title: "Taskmarket requires Cloud allowed", detail: "Persistent wallet-linked marketplace activity requires Cloud allowed.", nextStepLabel: "Switch to Cloud Allowed", recoveryAction: "SWITCH_SECURITY_PROFILE_TO_PRIVATE_CLOUD" });
      } else if (!tmSnap.networkGate.allowed) {
        blockers.push({ code: "CLOAK_TOR_NOT_RUNNING", severity: "blocking", title: "Tor is required for Taskmarket", detail: "Tor is stopped while Taskmarket is configured to require Tor.", nextStepLabel: "Start Tor", recoveryAction: "START_TOR_OR_WAIT_FOR_BOOTSTRAP" });
      }
      if (tmSnap.lastSpendPersistenceError || tmSnap.spendSnapshot.corruptLedgerReason) {
        blockers.push({ code: "CLOAK_SPEND_LEDGER_CORRUPT", severity: "blocking", title: "Spending ledger needs recovery", detail: "Paid actions are paused until you review and reset the unreadable spending ledger.", nextStepLabel: "Acknowledge & Reset", recoveryAction: "ACKNOWLEDGE_AND_RESET_CORRUPT_LEDGER_IN_DESKTOP" });
      }
      if (!tmSnap.walletStatus?.keyStoredInVault) {
        blockers.push({ code: "TM_WALLET_NOT_CONFIGURED", severity: "blocking", title: "No Taskmarket wallet set up", detail: "Create a dedicated Taskmarket vault wallet or reuse a Cloak Cloud wallet.", nextStepLabel: "Set Up Wallet…", recoveryAction: "OPEN_CLOAK_TASKMARKET_SETUP_WALLET" });
      }
      if (!tmSnap.config.enabled) {
        blockers.push({ code: "TM_DISABLED", severity: "blocking", title: "Taskmarket actions are turned off", detail: "Public browsing stays available; enable Taskmarket for supervised write actions.", nextStepLabel: "Enable Taskmarket", recoveryAction: "ENABLE_TASKMARKET_IN_SETTINGS" });
      }
      if (tmSnap.config.paused || tmSnap.config.workerPaused) {
        blockers.push({ code: tmSnap.config.paused ? "TM_PAUSED" : "TM_WORKER_PAUSED", severity: "blocking", title: tmSnap.config.paused ? "Taskmarket earning is paused" : "Worker earning is paused", detail: "Resume earning to accept new claims, bids, and entries.", nextStepLabel: "Resume Earning", recoveryAction: "RESUME_TASKMARKET_EARNING" });
      }
      if (tmSnap.walletStatus?.keyStoredInVault && tmBundle.legalStatus.enforcementEnabled && !tmBundle.legalStatus.accepted) {
        blockers.push({ code: "TM_LEGAL_ACCEPTANCE_REQUIRED", severity: "blocking", title: "Accept Taskmarket legal terms", detail: "Sign the current legal terms bundle before write actions.", nextStepLabel: "Review Legal Terms…", recoveryAction: "REVIEW_AND_SIGN_LEGAL_TERMS_IN_DESKTOP" });
      }
      const activeIds = tmSnap.config.projectAuthority?.activeTaskIds?.length ?? 0;
      const maxC = tmSnap.config.grant.maxActiveCommitments ?? 1;
      if (activeIds >= maxC) {
        blockers.push({ code: "TM_COMMITMENT_LIMIT_REACHED", severity: "blocking", title: `Commitment limit reached (${activeIds} of ${maxC} active)`, detail: "Complete or release an active task, or raise your active commitment limit.", nextStepLabel: "View Active Work", recoveryAction: "COMPLETE_OR_FORFEIT_ACTIVE_TASK_OR_RAISE_CAP" });
      }
      if (inp.taskChainId != null && inp.taskChainId !== tmSnap.config.chainId) {
        const target = inp.taskChainId === 8453 ? "Base Mainnet" : inp.taskChainId === 4217 ? "Tempo Mainnet" : inp.taskChainId === 84532 ? "Base Sepolia" : inp.taskChainId === 42431 ? "Tempo Moderato" : `Chain ${inp.taskChainId}`;
        blockers.push({ code: "TM_CHAIN_MISMATCH", severity: "blocking", title: `Task is on ${target}`, detail: `Your active Taskmarket network is ${netName}. Switch to ${target} to interact with this task.`, nextStepLabel: `Switch to ${target}`, recoveryAction: "SWITCH_TASKMARKET_NETWORK" });
      }
      if (inp.walletBalanceRpcError) {
        blockers.push({ code: "TM_WALLET_BALANCE_UNAVAILABLE", severity: "advisory", title: `Balance unavailable on ${netName}`, detail: inp.walletBalanceRpcError, nextStepLabel: "Retry Balance", recoveryAction: "RETRY_WALLET_BALANCE" });
      } else if (tmSnap.walletStatus?.keyStoredInVault && inp.walletBalanceMicroUsd === 0) {
        blockers.push({ code: "TM_WALLET_UNFUNDED", severity: "advisory", title: `Wallet has $0.00 ${tokenSym} on ${netName}`, detail: `Paid Taskmarket actions require ${tokenSym} on ${netName}.`, nextStepLabel: "Copy Deposit Address", recoveryAction: "FUND_TASKMARKET_WALLET" });
      }
      if (inp.localModelsInstalled === 0) {
        blockers.push({ code: "CLOAK_NO_LOCAL_MODEL_INSTALLED", severity: "advisory", title: "No local model installed", detail: "Download a local model in Local Models to solve tasks at $0 compute cost.", nextStepLabel: "Install Model…", recoveryAction: "LOAD_LOCAL_MODEL_OR_FUND_CLOUD_PROVIDER" });
      }
      const primaryBlocker = blockers.find((b) => b.severity === "blocking") ?? blockers[0] ?? null;
      return {
        overallReady: !blockers.some((b) => b.severity === "blocking"),
        primaryBlocker,
        blockers,
        goals: {},
      } satisfies T.TaskmarketActionGraphReportDto;
    },
    cloak_base_wallets: () => ({ wallets: [{ kind: "taskmarket", group: "work", label: "Taskmarket Base Wallet", address: tmSnap.config.wallet.walletAddress ?? "0x71C7656EC7ab88b098defB751B7401B5f6d8976F", stableMicroUsd: 14_370_000, nativeWei: "0", balanceChecked: true }, { kind: "venice", group: "cloud", label: "Venice Base Wallet", address: "0x90F8bf6A479f320ead074411a4B0e7944Ea8c9C1", stableMicroUsd: 12_500_000, nativeWei: "2500000000000000", balanceChecked: true }], torReady: tmBundle.torRunning, policyEpoch: tmSnap.policyEpoch ?? 3 }),
    reuse_cloak_wallet: () => handlers.create_wallet(),
    wire_agent_mcp: () => ({ toolId: String(p.toolId ?? "claude-code"), toolName: String(p.toolId ?? "Claude Code"), configPath: platform === "linux" ? "~/.claude.json" : "%USERPROFILE%\\.claude.json", summary: "Wired cloak-context MCP", mcpUrl: "http://127.0.0.1:8742/v1/context/mcp" }),
    base_transfer_tor: () => ({ txHash: "0xabc123def4567890abc123def4567890abc123def4567890abc123def4567890", chainId: 8453, from: "0x71C7656EC7ab88b098defB751B7401B5f6d8976F", to: String(p.to ?? ""), asset: "USDC", amountAtomic: String(p.amountAtomic ?? "10000000"), viaTor: true, gasSponsoredBy: p.gasSponsorKind ? "0x90F8bf6A479f320ead074411a4B0e7944Ea8c9C1" : null }),
    relay_base_permit_tor: () => ({ requestId: "0x17960969676800bf1123ebdffe17aae2f58c99cb6e2ddd6eaaa38e4112761581", status: "submitted", from: "0x71C7656EC7ab88b098defB751B7401B5f6d8976F", to: String(p.to ?? ""), destinationChainId: 1, destinationAsset: "ETH", amountInMicroUsd: Number(p.amountMicroUsd ?? 10000000), amountOutFormatted: "0.0067", viaTor: true }),
    legal_accept: () => { tmBundle.legalStatus = { ...tmBundle.legalStatus, accepted: true, hasLocalReceipt: true, localBundleDigest: tmBundle.legalStatus.currentBundleDigest }; tmSnap.hasLegalReceipt = true; return structuredClone(tmBundle.legalStatus); },
    action_queue: () => structuredClone(tmBundle.actionQueue),
    ack_notifications: () => { const cleared = tmSnap.queuedNotificationIds.length; tmSnap.queuedNotificationIds = []; return { cleared, snapshot: structuredClone(tmSnap) }; },
    reset_corrupt_spend_ledger: () => { tmSnap.lastSpendPersistenceError = null; tmSnap.spendSnapshot.corruptLedgerReason = null; tmSnap.spendSnapshot.quarantinedFile = null; return structuredClone(tmSnap); },
    cancel_op: () => { const op = tmSnap.operations.find((o) => o.opId === p.opId); if (op) { op.phase = "cancelled"; op.updatedAt = now; } return structuredClone(op ?? null); },
    prepare_op: () => {
      const kind = (p.kind as T.TaskmarketOpKind) ?? "createTask", escrow = Number(p.escrowMicroUsd ?? 0), fee = Number(p.feeCeilingMicroUsd ?? 0);
      const op: T.TaskmarketOperationDto = { opId: `preview-op-${Date.now()}`, kind, phase: "prepared", chainId: tmSnap.config.chainId, taskId: (p.taskId as string) ?? null, workerAddress: (p.workerAddress as string) ?? null, submissionId: (p.submissionId as string) ?? null, artifactId: (p.artifactId as string) ?? null, approvedArtifactSha256: null, idempotencyKey: `idem-${Date.now()}`, approvalSummary: `${kind} (${p.taskId ?? "new"})`, exactEffect: kind === "acceptSubmission" ? "Pay this worker for this task" : `Execute ${kind}`, approvedByHuman: false, biometricVerified: false, proposalHash: `sha256:${"a1b2c3d4".repeat(8)}`, policyEpoch: tmSnap.policyEpoch ?? 3, approvedMaxMicroUsd: escrow + fee, escrowMicroUsd: escrow, feeCeilingMicroUsd: fee, paymentOutcome: "notStarted", taskActionOutcome: "notStarted", indexingOutcome: "notStarted", refundOutcome: "notApplicable", userMessage: null, lastError: null, createdAt: now, updatedAt: now };
      tmSnap.operations = [op, ...tmSnap.operations]; return structuredClone(op);
    },
    poll_events: () => ({ added: [], snapshot: structuredClone(tmSnap) }),
  };
  if (action === "import_wallet") return handlers.create_wallet();
  if (action === "approve_op" || action === "execute_op" || action === "execute_proposal" || action === "retry_op") {
    const op = tmSnap.operations.find((o) => o.opId === p.opId);
    if (op) {
      if (action === "approve_op") {
        Object.assign(op, { approvedByHuman: true, biometricVerified: true, phase: "approved", updatedAt: now });
      } else {
        Object.assign(op, {
          phase: "completed", paymentOutcome: "confirmed", taskActionOutcome: "confirmed", indexingOutcome: "confirmed", updatedAt: now,
          ...(op.kind === "setWithdrawalAddress" ? { responseJson: { accountRecoveryCode: tmBundle.recoveryCode, withdrawalAddress: op.workerAddress ?? tmSnap.config.withdrawalPins[String(op.chainId)]?.pinnedAddress ?? "" } } : {}),
        });
      }
    }
    return structuredClone(op ?? null);
  }
  return handlers[action] ? handlers[action]() : structuredClone(tmSnap);
}

function handleArkhai(action: string, p: Record<string, unknown>, dataset: string, securityProfile: T.SecurityProfile): unknown {
  const isW = dataset === "worst" || dataset === "huge";
  const count = dataset === "empty" ? 0 : dataset === "one" ? 1 : dataset === "huge" ? 1_000 : (isW ? 5 : 2);
  const worstRef = "bartholomew.fitzgerald@northwind-industries-holdings.example.com · نور الهدى <script>alert(1)</script>";
  const deals = Array.from({ length: count }, (_, idx) => {
    const i = idx + 1;
    const live = (isW && i !== 5) || i === 2;
    const status = i === 1 ? "confirmed" : i === 2 ? "reverted" : i === 3 ? "reclaimPending" : i === 4 ? "approvePending" : "simulated";
    return {
      dealId: `ark-${dataset}-${String(i).padStart(4, "0")}`,
      reference: isW ? (i === 1 ? worstRef : i === 2 ? "👩🏽‍💻 Priya · Đặng Thị Ngọc Hân" : i === 3 ? "   " : i === 4 ? "J" : "expired-rack-eu") : (i === 1 ? "rack-west-h200" : "nordic-b200"),
      gpu: i % 2 === 0 ? "B200" : "H200", gpuCount: isW && i === 1 ? 999 : (i === 5 ? 1 : 2), hours: isW && i === 1 ? 9999 : (i === 5 ? 1 : 4),
      hourlyVmCents: 315, feesCents: 150,
      totalCents: isW && i === 1 ? 99_999_999 : 1_410,
      capU256Hex: "0x0000000000000000000000000000000000000000000000000000000000d72760",
      reclaimDeadlineUtc: i === 3 && isW ? "" : (i === 5 && isW ? "2020-01-01T00:00:00Z" : "2028-01-01T00:00:00Z"),
      approvalDigestA: "sha256:1111111111111111111111111111111111111111111111111111111111111111",
      approvalDigestB: "sha256:2222222222222222222222222222222222222222222222222222222222222222",
      arbiterKind: "hardwareTruthProbe",
      stage: i === 1 ? "fulfilled" : i === 2 ? "disputed" : i === 3 ? "reclaimable" : "demand",
      stepAApprovedAtUtc: i >= 4 ? null : "2026-12-14T12:01:00Z",
      proposalSource: i === 2 ? "Codex" : null,
      network: i === 2 ? "baseSepolia" : "ethereumMainnet",
      liveBroadcast: live,
      escrowContract: live ? "0xB2c808911E84E80156101983897Da7c80e13cB47" : null,
      tokenAddress: live ? "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48" : null,
      approveTxHash: live ? "0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" : null,
      escrowTxHash: live && status !== "approvePending" ? "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb" : null,
      escrowUid: live && status !== "approvePending" ? "0xcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd" : null,
      reclaimTxHash: live && status === "reclaimPending" ? "0xeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee" : null,
      broadcastStatus: live ? status : "simulated",
      lastReconciledAtUtc: live ? "2026-12-14T12:10:00Z" : null,
    };
  });
  const proposals = Array.from({ length: count }, (_, idx) => {
    const i = idx + 1;
    return {
      proposalId: `prop-${dataset}-${i}`,
      callerLabel: isW && i === 1 ? "Codex · نور الهدى <script>alert(1)</script>" : "Claude Code",
      isRemote: i % 2 === 1,
      reference: isW && i === 1 ? worstRef : `seller-${i}.example.org`,
      gpu: i % 2 === 0 ? "B200" : "H200", gpuCount: isW && i === 1 ? 999 : 1, hours: isW && i === 1 ? 9999 : (i === 2 ? 1 : 4),
      totalCents: isW && i === 1 ? 99_999_999 : 1_410,
      reclaimDeadlineUtc: isW && i === 3 ? "2020-01-01T00:00:00Z" : "2028-01-01T00:00:00Z",
      rationale: isW && i === 1 ? "Burst LoRA run for Q3 Board Deck — FINAL v12 [approved by legal]" : "Best all-in H200 offer under cap.",
      status: "pendingOwnerApproval",
      approvalBindingSha256: "sha256:3333333333333333333333333333333333333333333333333333333333333333",
    };
  });
  const snap = {
    honestyNotice: isW ? "Live on Ethereum Mainnet over direct HTTPS. Every escrow and reclaim requires owner approval." : "Simulation mode — no funds leave your wallet.",
    posture: { allowed: securityProfile === "privateCloud", summary: securityProfile === "privateCloud" ? "Private Cloud · Direct HTTPS" : "Local only · Offline" },
    config: { network: "ethereumMainnet", liveMode: isW, registryUrl: isW ? "https://registry.arkhai.io/markets/compute/v1/9f8e7d6c5b4a?filter=open" : null, customRpcUrl: null },
    localWallet: dataset === "empty" ? { hasWallet: false } : { hasWallet: true, walletLabel: "Arkhai Wallet", walletAddress: "0x2222222222222222222222222222222222222222" },
    activeDealCount: count, reclaimableDealCount: count > 2 ? 1 : 0, pendingProposalCount: count, deals, proposals,
    actionGraph: {
      stage: isW ? "awaitingConfirmation" : "readyToCompare",
      headline: isW ? "2 transaction(s) confirming on-chain" : "No escrows created yet",
      nextStep: isW ? "Open Deals and select Check Status." : "Try example offers in Market.",
      blockers: [],
      availableAgentTools: ["cloak_arkhai_compare_quotes", "cloak_arkhai_route_intent", "cloak_arkhai_propose_deal", "cloak_arkhai_deal_status"],
      blockedAgentTools: isW ? [{ code: "cloak_arkhai_fetch_live_listings", summary: "No owner-approved SCM Registry URL is saved yet.", humanAction: "Connect Live Registry in Market." }] : [],
    },
  };
  const wrap = (result: unknown) => (p.includeSnapshot ? { result, snapshot: snap } : result);
  if (action === "snapshot") return snap;
  if (action === "create_wallet") {
    return { hasWallet: true, walletLabel: "Arkhai Wallet", walletAddress: "0x2222222222222222222222222222222222222222", message: "Dedicated Arkhai Wallet ready for Ethereum Mainnet and Base Sepolia." };
  }
  if (action === "wallet_status") {
    return dataset === "empty"
      ? { hasWallet: false, message: "No Arkhai Wallet set up yet. Select Create Arkhai Wallet to generate a dedicated Ethereum Mainnet / Base Sepolia key." }
      : {
          hasWallet: true, walletLabel: "Arkhai Wallet",
          walletAddress: "0x2222222222222222222222222222222222222222", network: "ethereumMainnet", chainId: 1,
          rpcUrl: "https://ethereum-rpc.publicnode.com", ethBalanceDisplay: isW ? "12,840.9999 ETH" : "0.1420 ETH",
          usdcBalanceMicro: isW ? 12_345_678_900_000 : 480_000_000,
          usdcBalanceDisplay: isW ? "$12,345,678.90 USDC" : "$480.00 USDC",
          usdcAllowanceDisplay: "$0.00 USDC", hasMinimumGas: !isW, liveEscrowSupported: true,
        };
  }
  if (action === "fetch_live_listings") {
    return {
      registryUrl: "https://registry.arkhai.io", fetchedAtUtc: "2026-12-14T12:00:00Z", fromCache: false,
      descriptor: { registryUrl: "https://registry.arkhai.io", name: isW ? "Benachrichtigungseinstellungen · Paramètres" : "Arkhai Community Registry", domains: ["vms"], admission: "public", verifiedDescriptor: true },
      listings: Array.from({ length: count }, (_, idx) => {
        const i = idx + 1;
        return {
          listingId: `lst-${i}`, reference: isW && i === 1 ? worstRef : (isW && i === 2 ? "نور الهدى · 👩🏽‍💻 Priya" : `rack-west-${i}`),
          storefrontUrl: null, gpu: i % 2 === 0 ? "B200" : "H200", gpuCount: isW && i === 1 ? 999 : 1,
          hourlyVmCents: isW && i === 1 ? 99_999_999 : 315, feesCents: 150, maxHours: 9999,
          settlementChains: [1, 84532], alkahestSupported: true,
          canonicalQuoteLine: `rack-west-${i} | H200 | 1 | 4 | USD | 3.15 | 1.50 | 2028-01-01T00:00Z`,
          warnings: isW && i === 1 ? ["Auto-renewal clause detected — confirm fixed-term cap."] : [],
        };
      }),
      droppedInjectionCount: isW ? 7 : 0, scrubbedSecretCount: isW ? 3 : 0,
    };
  }
  if (action === "route_intent") {
    return {
      recommendedRail: "arkhaiScm", headline: isW ? "Burst to Arkhai SCM (8 × B200 · est. $439,956.00)" : "Burst to Arkhai SCM (1 × H200 · est. $13.00)",
      rationale: "Dedicated VRAM or private weights; Alkahest caps exposure with a reclaim deadline.",
      rails: [
        { rail: "localAppleSilicon", title: "This device (48 GB)", eligible: false, recommended: false, estimatedTotalCents: 0, privacyPosture: "On-device · $0", summary: "141 GB exceeds ~33 GB safe budget.", blockReason: "Needs 141 GB RAM." },
        { rail: "arkhaiScm", title: "Arkhai SCM (1 × H200)", eligible: true, recommended: true, estimatedTotalCents: 1300, privacyPosture: "Dedicated VM", summary: "Est. $13.00 for 4 h + HW check.", blockReason: null },
      ],
    };
  }
  if (action === "extract_quotes") {
    return { canonicalQuotesText: "rack-west | H200 | 1 | 4 | USD | 3.15 | 1.50 | 2028-01-01T00:00Z\ncluster-eu | H200 | 1 | 4 | USD | 2.95 | 4.00 | 2028-01-01T00:00Z", scrubbedCount: 0, disclosureBlocked: false, disclosureFindings: [], injectionFlagged: false, injectionReasons: [] };
  }
  if (action === "check_bounty_margin") return { withinSafeMargin: !isW, rationale: isW ? "Compute exceeds 60% margin cap." : "Compute is 24% of bounty — within 60% cap." };
  if (action === "ephemeral_node_spec") return { engine: "vllm", transport: "WireGuard ephemeral tunnel", leaseExpiresUtc: "2028-01-01T00:00:00Z", allowed: true, blockReason: null, launchCommand: "vllm serve Qwen/Qwen3-32B-FP8 --host 127.0.0.1 --port 8000 --tensor-parallel-size 2" };
  if (action === "shielded_funding_plan") return { exactU256Hex: "0x0000000000000000000000000000000000000000000000000000000000d72760", privacyRail: "Privacy Pools v2 → Fresh Ephemeral Buyer Address", ephemeralBuyerNote: "Exact exit ($0.00 dust) breaks vault linkability." };
  if (action === "dismiss_deal") return wrap({ dismissed: true });
  if (action === "prepare_clear_sign") {
    const deal = deals.find((d) => d.dealId === p.dealId) ?? deals[0];
    const kind = p.actionKind === "reclaim" ? "reclaim" : "lock";
    const live = Boolean(deal?.liveBroadcast);
    const stepDigest = "sha256:4444444444444444444444444444444444444444444444444444444444444444";
    return {
      dealId: deal?.dealId ?? "ark-preview-1",
      actionKind: kind,
      liveBroadcast: live,
      walletBound: dataset !== "empty",
      network: deal?.network ?? "ethereumMainnet",
      chainId: deal?.network === "baseSepolia" ? 84532 : 1,
      escrowContract: live ? "0xB2c808911E84E80156101983897Da7c80e13cB47" : null,
      tokenContract: live ? "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48" : null,
      arbiterContract: live ? "0x3B2a812E3eb3B729D40d866Da16c2BB2b6cDd2f2" : null,
      exactUsdcDisplay: `$${((deal?.totalCents ?? 1410) / 100).toFixed(2)} USDC`,
      maxCostMicroUsd: live && kind === "lock" ? (deal?.totalCents ?? 1410) * 10_000 : 0,
      reclaimDeadlineUtc: deal?.reclaimDeadlineUtc || "2028-01-01T00:00:00Z",
      steps: kind === "reclaim"
        ? [{
            stepLabel: "1. Reclaim Expired Escrow",
            contractName: "Alkahest ERC20EscrowObligation",
            contractAddress: "0xB2c808911E84E80156101983897Da7c80e13cB47",
            methodSignature: "reclaimExpired(bytes32)",
            selectorHex: "0x7d2c2931",
            calldataSha256: stepDigest,
            estimatedGasLimit: 220_000,
            fields: [{ label: "Escrow UID", value: deal?.escrowUid ?? "0xcdcd…cdcd" }],
          }]
        : [{
            stepLabel: live ? "1. Bounded USDC Allowance" : "Simulated Alkahest Lock",
            contractName: live ? "USDC (ERC-20)" : "Local Simulation",
            contractAddress: live ? "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48" : "local-simulation",
            methodSignature: live ? "approve(address,uint256)" : "simulateDoObligation(bytes32,uint256,uint64)",
            selectorHex: live ? "0x095ea7b3" : "0x12345678",
            calldataSha256: stepDigest,
            estimatedGasLimit: live ? 90_000 : 0,
            fields: [{ label: "Exact Cap", value: `$${((deal?.totalCents ?? 1410) / 100).toFixed(2)} USDC` }],
          }],
      clearSigningDigestHex: stepDigest,
      approvalBindingV3: { schemaVersion: 3, operationKind: kind === "reclaim" ? "arkhai.live_reclaim_escrow" : "arkhai.live_lock_escrow", stage: kind === "reclaim" ? "execute" : "claimOrFund", policyEpoch: 1 },
      approvalBindingSha256: "sha256:5555555555555555555555555555555555555555555555555555555555555555",
      warnings: live ? [] : ["Simulation mode — zero funds leave your wallet."],
    };
  }
  if (action === "reconcile_all_pending") {
    return wrap({ checked: 2, confirmed: 1, reverted: 0, stillPending: 1, failed: 0, deadlineTransitioned: 0, results: [] });
  }
  if (action === "reconcile_onchain") return wrap({ receipt: { txHash: "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", status: "confirmed" } });
  return wrap(deals[0] ?? { cleared: true });
}

function handleYukon(cmd: string, args: Record<string, unknown> = {}): unknown {
  const nowIso = new Date().toISOString();
  if (cmd === "open_yukon_url") return undefined;
  if (cmd === "yukon_preflight_scan") {
    const req = (args.request ?? {}) as { notes?: string };
    return { findings: [], scrubbedNotes: req.notes ?? null, scrubbedCount: 0 };
  }
  if (cmd === "yukon_inspect_checkout") return structuredClone(yukonBundle.inspection);
  if (cmd === "yukon_read") {
    const req = (args.request ?? {}) as { op?: string; trackId?: string };
    if (req.op === "cancel") return { kind: "cancelled" };
    if (req.op === "catalog") return { kind: "catalog", tracks: structuredClone(yukonBundle.tracks), fetchedAt: nowIso };
    if (req.op === "history") {
      const ts = req.trackId ? yukonBundle.cache.byTrack[req.trackId] : undefined;
      return {
        kind: "history", trackId: req.trackId ?? "", fetchedAt: nowIso,
        submissions: structuredClone(ts?.history?.submissions ?? []),
        leaderboard: structuredClone(ts?.history?.leaderboard ?? { leaderIds: [], evalKey: "", frontier: [], paretoPoints: [] }),
      };
    }
    return { kind: "cancelled" };
  }
  if (cmd === "yukon_ops") {
    const action = String(args.action ?? ""), p = (args.payload ?? {}) as Record<string, unknown>;
    if (action === "list") {
      const tid = typeof p.trackId === "string" ? p.trackId : null;
      return { ops: structuredClone(tid ? yukonBundle.ops.filter((o) => o.trackId === tid) : yukonBundle.ops) };
    }
    if (action === "ledger_list") {
      const tid = typeof p.trackId === "string" ? p.trackId.toLowerCase() : null;
      return { entries: structuredClone(tid ? yukonBundle.ledger.filter((e) => e.trackId.toLowerCase() === tid) : yukonBundle.ledger) };
    }
    if (action === "ledger_upsert") {
      const entry = p as unknown as YukonSharedLedgerEntry;
      const idx = yukonBundle.ledger.findIndex((e) => e.id === entry.id);
      if (idx >= 0) yukonBundle.ledger[idx] = structuredClone(entry); else yukonBundle.ledger.unshift(structuredClone(entry));
      return { entry: structuredClone(entry) };
    }
    if (action === "ledger_delete") {
      const eid = String(p.entryId ?? "");
      const before = yukonBundle.ledger.length;
      yukonBundle.ledger = yukonBundle.ledger.filter((e) => e.id !== eid);
      return { deleted: yukonBundle.ledger.length < before };
    }
    if (action === "stage") {
      const insp = (p.inspection ?? yukonBundle.inspection) as YukonCheckoutInspectReply;
      const op: YukonSubmissionOp = {
        opId: crypto.randomUUID(), createdAt: nowIso, updatedAt: nowIso, phase: "staged", proposedBy: "Owner",
        trackId: String(p.trackId ?? ""), trackName: String(p.trackName ?? ""), trackTitle: String(p.trackTitle ?? "Track"),
        scopeLabel: insp.scopeLabel, manifestVerified: insp.manifestVerified, totalBytes: insp.totalBytes, files: insp.files,
        publicNote: "", candidateSha256: `sha256:${"e".repeat(64)}`, dispatchCount: 0, nativeCliSubmitEnabled: false,
        statusNote: "Frozen locally in preview.",
      };
      yukonBundle.ops.unshift(op);
      return { op: structuredClone(op) };
    }
    if (action === "clear_local") {
      const before = yukonBundle.ops.length;
      yukonBundle.ops = yukonBundle.ops.filter((o) => o.dispatchCount > 0);
      yukonBundle.ledger = [];
      return { cleared: before - yukonBundle.ops.length };
    }
    const target = yukonBundle.ops.find((o) => o.opId === p.opId);
    if (!target) throw new Error("Proposal not found in preview.");
    if (action === "propose") {
      target.model = String(p.model ?? ""); target.harness = String(p.harness ?? ""); target.publicNote = String(p.publicNote ?? "");
      target.phase = "pendingOwnerApproval"; target.approval = null; target.approvalDigest = null;
    } else if (action === "approve") {
      target.phase = "approved"; target.approval = { expiresAtRfc3339: new Date(Date.now() + 300_000).toISOString() };
      target.approvalDigest = `sha256:${"f".repeat(64)}`;
    } else if (action === "withdraw") {
      target.phase = "withdrawn";
    } else if (action === "resolve") {
      target.phase = p.remoteSubmissionId ? "checkingSubmission" : "cancelled";
      if (typeof p.remoteSubmissionId === "string") target.remoteSubmissionId = p.remoteSubmissionId;
    }
    target.updatedAt = nowIso;
    return { op: structuredClone(target) };
  }
  throw new Error(`Unsupported Yukon preview command: ${cmd}`);
}

function handleVisa(action: string, dataset: BreakDataset, os: PreviewOs) {
  const isEmpty = dataset === "empty";
  const count = dataset === "huge" ? 120 : isEmpty ? 0 : 2;
  const nowSec = Math.floor(Date.now() / 1000);
  const results = Array.from({ length: count }, (_, idx) => {
    const id = `visa-preview-${idx + 1}`;
    return {
      task: {
        id,
        title: idx === 0 ? "Summarize public Tempo OUSD settlement guide" : `Sample Visa bounty #${idx + 1}`,
        description: "Draft a concise public Markdown summary using zero-fee submission.",
        flagged: false,
        reward: (idx + 1) * 5_000_000,
        source: "Visa",
        due: nowSec + 86_400,
        reviewSeconds: 3_600,
      },
      deposit: 0,
      feeCap: 0,
      visibility: "public",
      verifiedWorker: true,
      terms: `sha256:${"a".repeat(64)}`,
      eligible: true,
    };
  });
  const firstTask = results[0]?.task;
  return {
    enabled: false,
    disclosure: null,
    account: null,
    workspace: {
      drafts: firstTask
        ? {
            [firstTask.id]: {
              task: firstTask,
              text: "Draft summary ready for local secret & PII scan.",
              files: [],
              revision: 1,
              updated: nowSec,
            },
          }
        : {},
      results,
      partial: false,
      searched: count > 0 ? nowSec : null,
      query: "",
      alternative: false,
      unrestricted: false,
    },
    activity: [{ project: "personal", time: nowSec, title: `Visa preview loaded (${action}).` }],
    submissions: [],
    proposals: [],
    policyEpoch: 1,
    postureHash: "sha256:preview0000000000000000",
    settingUp: false,
    link: null,
    inspection: {
      state: "unsupportedPlatform",
      version: "5.0.1",
      expectedVersion: "5.0.1",
      fingerprint: null,
      nodeVerified: false,
      entryVerified: true,
      dependenciesVerified: false,
      canInstall: false,
      ready: false,
      detail: `Visa preview mode (${os}) — local drafting, leak scanning, and approvals stay active.`,
    },
    reviewClean: null,
    message: null,
  };
}

export function previewRpc<TRes>(cmd: string, args?: Record<string, unknown>): TRes {
  if (cmd === "visa_stop" || cmd === "open_visa_url") return undefined as TRes;
  if (cmd === "visa_action") {
    const cfg = getPreviewConfig();
    return handleVisa(String(args?.action ?? "snapshot"), cfg.dataset, cfg.os) as TRes;
  }
  if (cmd === "regents_companion") return "idle" as TRes;
  if (cmd === "regents_work" || cmd === "regents_agent" || cmd === "open_regents_url") throw new Error("Open Regents in the Cloak desktop app.");
  const yukonCmds = ["yukon_read", "yukon_preflight_scan", "yukon_inspect_checkout", "yukon_ops", "open_yukon_url"];
  if (yukonCmds.includes(cmd)) {
    return handleYukon(cmd, args) as TRes;
  }
  if (cmd === "get_app_state") {
    const appState = basePreviewRpc<T.AppStateSnapshot>(cmd, args);
    return (previewOfflineOverride !== null ? { ...appState, offlineSessionEnforced: previewOfflineOverride } : appState) as TRes;
  }
  if (cmd === "update_settings") {
    const patch = (args?.patch ?? {}) as Partial<T.AppStateSnapshot>;
    if (typeof patch.offlineSessionEnforced === "boolean") {
      previewOfflineOverride = patch.offlineSessionEnforced;
      if (!patch.offlineSessionEnforced && activeTmState === "offline") {
        tmBundle.snapshot.networkGate.allowed = true;
        tmBundle.snapshot.networkGate.reason = null;
      }
    }
    const appState = basePreviewRpc<T.AppStateSnapshot>(cmd, args);
    return (previewOfflineOverride !== null ? { ...appState, offlineSessionEnforced: previewOfflineOverride } : appState) as TRes;
  }
  if (cmd === "list_gguf_catalog" && tmBundle.localModelsInstalledOverride === 0) {
    const cat = basePreviewRpc<T.GgufCatalogSnapshotDto>(cmd, args);
    return { ...cat, models: cat.models.map((m) => ({ ...m, installed: false })) } as TRes;
  }
  if (cmd === "taskmarket_action") {
    const cfg = getPreviewConfig();
    const appState = previewRpc<T.AppStateSnapshot>("get_app_state");
    return handleTaskmarket(String(args?.action ?? ""), (args?.params ?? {}) as Record<string, unknown>, appState.securityProfile, cfg.os) as TRes;
  }
  if (cmd === "arkhai_action") {
    const cfg = getPreviewConfig();
    const appState = basePreviewRpc<T.AppStateSnapshot>("get_app_state");
    return handleArkhai(String(args?.action ?? ""), (args?.params ?? {}) as Record<string, unknown>, cfg.dataset, appState.securityProfile) as TRes;
  }
  if (cmd === "agent_home_action") {
    const action = String(args?.action ?? "");
    const appState = basePreviewRpc<T.AppStateSnapshot>("get_app_state");
    if (action === "policy_snapshot") {
      return {
        policyEpoch: 1, postureHash: "sha256:preview0000000000000000", securityProfile: appState.securityProfile,
        appsPaused: appState.doorPaused, offlineSessionEnforced: appState.offlineSessionEnforced,
        torRunning: false, requireTorForCloud: true, requireTorForWork: true, firewallLevel: appState.firewallLevel,
        capturedAt: new Date().toISOString(),
      } as TRes;
    }
    if (action === "pending_proposals") {
      return { policyEpoch: 1, postureHash: "sha256:preview0000000000000000", pendingCount: 0, staleCount: 0, countsByDomain: {}, items: [] } as TRes;
    }
    if (action === "pack_list" || action === "proposal_list" || action === "siwa_grant_proposals" || action === "job_list" || action === "receipt_list") {
      return [] as TRes;
    }
    throw new Error("Open Personal Agent Home in the Cloak desktop app.");
  }
  if (cmd === "window_ready" || cmd === "hide_utility_window") return undefined as TRes;
  if (cmd === "get_active_tripwire_prompt") return null as TRes;
  return basePreviewRpc<TRes>(cmd, args);
}
