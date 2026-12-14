import { useEffect, useMemo, useRef, useState } from "react";
import { ChevronLeft, ChevronRight, Copy, ExternalLink, FolderSearch, RefreshCw, ShieldAlert, ShieldCheck, Trash2, X } from "lucide-react";
import { cloakIpc, pickFolderDialog } from "../lib/ipc";
import { errText, formatBytes, formatDateTime } from "../lib/format";
import { useCopyText } from "../lib/hooks";
import { moveTabFocus } from "../lib/navigation";
import {
  YUKON_CACHE_KEY, YUKON_LENSES, YUKON_STATUSES, buildDraftText, buildGuardedAgentCommand,
  diffInspections, emptyCache, emptyTrackState, medianMs, readYukonCache, receiptMatches,
  trackMatches, trackStateLabel, validTrials, writeYukonCache,
  type YukonCache, type YukonCheckoutInspectReply, type YukonExperiment, type YukonExperimentStatus, type YukonFrontierPoint,
  type YukonLens, type YukonParetoPoint, type YukonPreflightReply, type YukonReceipt,
  type YukonReply, type YukonTrack, type YukonTrackState,
} from "../lib/yukon";
import type { AppStateSnapshot, Phase3RuntimeStatusDto } from "../types/cloak";
import { Disclosure, Modal, StatusPill } from "../components/Controls";
import { AlertBanner, SectionCard, SubtlePanel } from "../components/primitives";

type SubTab = "challenges" | "runs" | "submissions" | "settings";
type LedgerFilter = "all" | "active" | "deadEnd" | "wins";

interface Props {
  state: AppStateSnapshot;
  phase3Status: Phase3RuntimeStatusDto | null;
  chatAvailable: boolean;
  onOpenGeneral: () => void;
  onStartTor: () => void;
  onOpenInChat: (draft: string) => void;
  onAnnounce: (msg: string) => void;
}

function FrontierSvgChart({
  points, unit, localEstimateMs, onSelectReceipt,
}: {
  points: YukonFrontierPoint[]; unit: string; localEstimateMs: number | null; onSelectReceipt: (id: string) => void;
}) {
  const valid = useMemo(() => points.filter((p) => Number.isFinite(p.scoreValue)), [points]);
  const [idx, setIdx] = useState<number | null>(null);
  const activeIdx = idx !== null && idx >= 0 && idx < valid.length ? idx : null;
  const active = activeIdx !== null ? valid[activeIdx] : null;
  const record = useMemo(() => [...valid].reverse().find((p) => p.isRecord) ?? null, [valid]);

  if (valid.length === 0) {
    return <SubtlePanel><p className="text-[12px] text-sec">No comparable accepted scores to plot yet.</p></SubtlePanel>;
  }
  const vals = valid.map((p) => p.scoreValue).concat(localEstimateMs !== null && Number.isFinite(localEstimateMs) ? [localEstimateMs] : []);
  const rawLo = Math.min(...vals), rawHi = Math.max(...vals);
  const pad = Math.max((rawHi - rawLo) * 0.14, Math.abs(rawLo) * 0.02, 0.5);
  const lo = rawLo - pad, span = Math.max(rawHi + pad - lo, 1e-9);
  const W = 560, H = 136;
  const yOf = (v: number) => H - ((v - lo) / span) * (H - 20) - 10;
  const coords = valid.map((pt, i) => ({
    x: valid.length <= 1 ? W / 2 : 14 + ((W - 28) * i) / (valid.length - 1),
    y: yOf(pt.scoreValue),
    pt,
  }));
  let stepD = "";
  let lastY: number | null = null;
  coords.forEach(({ x, y, pt }, i) => {
    if (pt.isRecord) {
      stepD += lastY === null ? `M${x} ${y}` : ` L${x} ${lastY} L${x} ${y}`;
      lastY = y;
    } else if (lastY !== null && i === coords.length - 1) {
      stepD += ` L${x} ${lastY}`;
    }
  });
  const stepFocus = (delta: number) => {
    const cur = activeIdx ?? (delta > 0 ? -1 : valid.length);
    setIdx((cur + delta + valid.length) % valid.length);
  };

  return (
    <SubtlePanel className="space-y-2">
      <div className="flex flex-wrap items-center justify-between gap-2 text-[12px]">
        <span className="font-semibold">Frontier progression</span>
        <span className="text-sec tabular-nums">
          {active ? `${active.solver} · ${active.scoreText}${unit}${active.promoted ? " · Promoted" : active.isRecord ? " · Record" : ""}`
            : record ? `Frontier · ${record.scoreText}${unit} (${valid.length} accepted)` : ""}
        </span>
      </div>
      <svg viewBox={`0 0 ${W} ${H}`} className="h-[132px] w-full" role="img" aria-label={`Frontier progression chart with ${valid.length} accepted submissions${record ? `, record ${record.scoreText}${unit}` : ""}`}>
        {[0.25, 0.5, 0.75].map((f) => <line key={f} x1={0} x2={W} y1={H * f} y2={H * f} stroke="currentColor" strokeOpacity={0.08} />)}
        {localEstimateMs !== null && Number.isFinite(localEstimateMs) && (
          <line x1={0} x2={W} y1={yOf(localEstimateMs)} y2={yOf(localEstimateMs)} stroke="#f59e0b" strokeDasharray="5 4" strokeWidth={1.5} />
        )}
        {stepD && <path d={stepD} fill="none" stroke="var(--accent, #2563eb)" strokeWidth={2} strokeLinecap="round" strokeLinejoin="round" />}
        {coords.map(({ x, y, pt }, i) => (
          <circle
            key={pt.id} cx={x} cy={y} r={activeIdx === i ? 5.5 : pt.promoted ? 4.5 : pt.isRecord ? 3.8 : 2.7}
            fill={pt.promoted ? "#16a34a" : pt.isRecord ? "var(--accent, #2563eb)" : "currentColor"}
            fillOpacity={pt.promoted || pt.isRecord ? 0.95 : 0.45}
            className="cursor-pointer"
            onMouseEnter={() => setIdx(i)}
            onClick={() => onSelectReceipt(pt.id)}
          />
        ))}
      </svg>
      <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-sec">
        <div className="flex flex-wrap items-center gap-3">
          <span>Blue: Frontier record</span><span>Green: Promoted</span>
          {localEstimateMs !== null && Number.isFinite(localEstimateMs) && <span className="text-warn tabular-nums">Dashed: Local dev p50 {localEstimateMs.toFixed(2)}{unit} (unverified)</span>}
        </div>
        <div className="flex items-center gap-1">
          <button type="button" className="cloak-btn-secondary px-1.5 py-0.5 text-[11px]" onClick={() => stepFocus(-1)} aria-label="Previous frontier point"><ChevronLeft size={12} /></button>
          <button type="button" className="cloak-btn-secondary px-1.5 py-0.5 text-[11px]" onClick={() => stepFocus(1)} aria-label="Next frontier point"><ChevronRight size={12} /></button>
          {active && <button type="button" className="cloak-btn-secondary px-2 py-0.5 text-[11px]" onClick={() => onSelectReceipt(active.id)}>Inspect receipt</button>}
        </div>
      </div>
    </SubtlePanel>
  );
}

function ParetoSvgChart({
  points, objectives, onSelectReceipt,
}: {
  points: YukonParetoPoint[]; objectives: Array<{ name: string; direction: string }>; onSelectReceipt: (id: string) => void;
}) {
  const valid = useMemo(() => points.filter((p) => Number.isFinite(p.x) && Number.isFinite(p.y)), [points]);
  const front = useMemo(() => valid.filter((p) => p.onFrontier).sort((a, b) => a.x - b.x), [valid]);
  const [idx, setIdx] = useState<number | null>(null);
  const activeIdx = idx !== null && idx >= 0 && idx < valid.length ? idx : null;
  const active = activeIdx !== null ? valid[activeIdx] : null;

  if (valid.length === 0) return null;
  const xs = valid.map((p) => p.x), ys = valid.map((p) => p.y);
  const xLo = Math.min(...xs), xSpan = Math.max(Math.max(...xs) - xLo, 1e-9);
  const yLo = Math.min(...ys), ySpan = Math.max(Math.max(...ys) - yLo, 1e-9);
  const W = 560, H = 136;
  const proj = (p: YukonParetoPoint) => ({ x: 14 + ((W - 28) * (p.x - xLo)) / xSpan, y: H - 14 - ((H - 28) * (p.y - yLo)) / ySpan });
  const frontD = front.length >= 2 ? front.map((p, i) => { const c = proj(p); return `${i === 0 ? "M" : "L"}${c.x} ${c.y}`; }).join(" ") : "";
  const xLabel = objectives[0]?.name || "Objective 1", yLabel = objectives[1]?.name || "Objective 2";
  const stepFocus = (delta: number) => setIdx(((activeIdx ?? (delta > 0 ? -1 : valid.length)) + delta + valid.length) % valid.length);

  return (
    <SubtlePanel className="space-y-2">
      <div className="flex flex-wrap items-center justify-between gap-2 text-[12px]">
        <span className="font-semibold">Pareto frontier</span>
        <span className="text-sec tabular-nums">
          {active ? `${active.solver} · (${active.x.toPrecision(3)}, ${active.y.toPrecision(3)})${active.onFrontier ? " · Frontier" : ""}`
            : `${front.length} non-dominated of ${valid.length} · ${xLabel} vs ${yLabel}`}
        </span>
      </div>
      <svg viewBox={`0 0 ${W} ${H}`} className="h-[132px] w-full" role="img" aria-label={`Pareto scatter plot with ${front.length} non-dominated points across ${valid.length} solutions`}>
        {[0.25, 0.5, 0.75].map((f) => <line key={f} x1={0} x2={W} y1={H * f} y2={H * f} stroke="currentColor" strokeOpacity={0.08} />)}
        {frontD && <path d={frontD} fill="none" stroke="var(--accent, #2563eb)" strokeWidth={1.75} />}
        {valid.map((pt, i) => {
          const c = proj(pt);
          return <circle key={pt.id} cx={c.x} cy={c.y} r={activeIdx === i ? 5.5 : pt.onFrontier ? 4.2 : 2.8} fill={pt.promoted ? "#16a34a" : pt.onFrontier ? "var(--accent, #2563eb)" : "currentColor"} fillOpacity={pt.onFrontier || pt.promoted ? 0.95 : 0.4} className="cursor-pointer" onMouseEnter={() => setIdx(i)} onClick={() => onSelectReceipt(pt.id)} />;
        })}
      </svg>
      <div className="flex items-center justify-end gap-1">
        <button type="button" className="cloak-btn-secondary px-1.5 py-0.5 text-[11px]" onClick={() => stepFocus(-1)} aria-label="Previous Pareto point"><ChevronLeft size={12} /></button>
        <button type="button" className="cloak-btn-secondary px-1.5 py-0.5 text-[11px]" onClick={() => stepFocus(1)} aria-label="Next Pareto point"><ChevronRight size={12} /></button>
        {active && <button type="button" className="cloak-btn-secondary px-2 py-0.5 text-[11px]" onClick={() => onSelectReceipt(active.id)}>Inspect receipt</button>}
      </div>
    </SubtlePanel>
  );
}

export function YukonView({ state, phase3Status, chatAvailable, onOpenGeneral, onStartTor, onOpenInChat, onAnnounce }: Props) {
  const [cache, setCache] = useState<YukonCache>(() => readYukonCache());
  const [subTab, setSubTab] = useState<SubTab>("challenges");
  const [query, setQuery] = useState("");
  const [cryptoOnly, setCryptoOnly] = useState(false);
  const [statusFilter, setStatusFilter] = useState<"All" | "Open" | "Closed">("All");
  const [resultQuery, setResultQuery] = useState("");
  const [ledgerFilter, setLedgerFilter] = useState<LedgerFilter>("all");
  const [busyLabel, setBusyLabel] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [saveError, setSaveError] = useState(false);
  const [retryUntil, setRetryUntil] = useState<number | null>(null);
  const [confirmUrl, setConfirmUrl] = useState<string | null>(null);
  const [confirmClear, setConfirmClear] = useState(false);
  const [lens, setLens] = useState<YukonLens>("profiler");
  const [agentCli, setAgentCli] = useState("claude");
  const [hypInput, setHypInput] = useState("");
  const [targetInput, setTargetInput] = useState("");
  const [baselineInput, setBaselineInput] = useState("");
  const [trialDrafts, setTrialDrafts] = useState<Record<string, string>>({});
  const [expandedRules, setExpandedRules] = useState<Record<string, boolean>>({});
  const [expandedFiles, setExpandedFiles] = useState(false);
  const [expandedFindings, setExpandedFindings] = useState(false);
  const activeReqId = useRef<string | null>(null);
  const opToken = useRef(0);
  const { copy } = useCopyText(onAnnounce);

  const effectiveProfile = state.offlineSessionEnforced ? "localOnly" : state.securityProfile;
  const viaTor = Boolean(state.firewallSnapshot?.tokenTor);
  const torRunning = phase3Status?.torState === "running";
  const blockedReason = state.offlineSessionEnforced
    ? "Offline Session is on. Yukon reads are paused."
    : effectiveProfile !== "privateCloud"
      ? "Public Yukon reads require All modes in Settings → Preferences."
      : null;
  const needsTor = !blockedReason && viaTor && !torRunning;
  const online = !blockedReason && !needsTor;
  const rateLimited = retryUntil !== null && retryUntil > Date.now();
  const privateTerms = useMemo(
    () => (state.privateWords ?? "").split(/[,\n\r;]+/).map((s) => s.trim()).filter((s) => s.length >= 2),
    [state.privateWords],
  );

  useEffect(() => () => {
    const reqId = activeReqId.current;
    opToken.current += 1;
    activeReqId.current = null;
    if (reqId) void cloakIpc.yukonRead({ op: "cancel", requestId: reqId }).catch(() => {});
  }, []);

  useEffect(() => {
    if (online || !activeReqId.current) return;
    const reqId = activeReqId.current;
    opToken.current += 1;
    activeReqId.current = null;
    setBusyLabel(null);
    void cloakIpc.yukonRead({ op: "cancel", requestId: reqId }).catch(() => {});
    setNotice("Cancelled in-flight Yukon request because online reads are paused.");
  }, [online]);

  useEffect(() => {
    if (retryUntil === null) return;
    const ms = retryUntil - Date.now();
    if (ms <= 0) {
      setRetryUntil(null);
      return;
    }
    const timer = window.setTimeout(() => setRetryUntil(null), ms + 50);
    return () => window.clearTimeout(timer);
  }, [retryUntil]);

  const updateCache = (fn: (prev: YukonCache) => YukonCache) => {
    setCache((prev) => {
      const next = fn(prev);
      setSaveError(!writeYukonCache(next));
      return next;
    });
  };

  const selectedTrack = cache.tracks.find((t) => t.id === cache.selectedId) ?? null;
  const trackState: YukonTrackState = selectedTrack ? (cache.byTrack[selectedTrack.id] ?? emptyTrackState()) : emptyTrackState();
  const unitSuffix = selectedTrack && (selectedTrack.pilot === "arm" || selectedTrack.pilot === "x86") ? " ms" : "";

  const bestLocalMedian = useMemo(() => {
    const meds = trackState.experiments.map((e) => medianMs(e.trialsMs)).filter((v): v is number => v !== null);
    if (meds.length === 0) return null;
    return selectedTrack?.higherIsBetter ? Math.max(...meds) : Math.min(...meds);
  }, [trackState.experiments, selectedTrack?.higherIsBetter]);

  const cancelActive = () => {
    const reqId = activeReqId.current;
    opToken.current += 1;
    activeReqId.current = null;
    setBusyLabel(null);
    if (reqId) void cloakIpc.yukonRead({ op: "cancel", requestId: reqId }).catch(() => {});
    setNotice("Cancelled. Previous results are unchanged.");
  };

  const runRead = async (kind: "catalog" | "history") => {
    if (!online || busyLabel || rateLimited) return;
    const targetTrack = kind === "history" ? selectedTrack : null;
    if (kind === "history" && !targetTrack) return;
    const reqId = `yukon-${crypto.randomUUID()}`;
    const token = ++opToken.current;
    activeReqId.current = reqId;
    setNotice(null);
    setBusyLabel(kind === "catalog" ? "Reading Yukon challenges…" : "Reading public results…");
    try {
      const payload = kind === "catalog"
        ? { op: "catalog", requestId: reqId }
        : { op: "history", trackId: targetTrack!.id, evalKey: targetTrack!.evalKey, requestId: reqId };
      const reply = await cloakIpc.yukonRead<YukonReply>(payload);
      if (opToken.current !== token) return;
      if (reply.kind === "cancelled") return;
      if (reply.kind === "rateLimited") {
        const secs = Math.min(Math.max(reply.retryAfterSecs || 60, 1), 3600);
        setRetryUntil(Date.now() + secs * 1000);
        setNotice(reply.message || `Yukon paused requests. Retry in ${secs}s.`);
        return;
      }
      if (reply.kind === "catalog") {
        updateCache((prev) => {
          const selId = prev.selectedId && reply.tracks.some((t) => t.id === prev.selectedId) ? prev.selectedId : reply.tracks[0]?.id;
          return { ...prev, tracks: reply.tracks, catalogDate: reply.fetchedAt, selectedId: selId };
        });
      } else if (reply.kind === "history" && targetTrack && reply.trackId === targetTrack.id) {
        updateCache((prev) => {
          const cur = prev.byTrack[targetTrack.id] ?? emptyTrackState();
          let saved = cur.savedReceipt;
          if (saved) {
            const match = reply.submissions.find((s) => s.id === saved!.receipt.id);
            if (match) {
              saved = { ...saved, missingSince: null, lastSeenAt: JSON.stringify(match) === JSON.stringify(saved.receipt) ? reply.fetchedAt : saved.lastSeenAt };
            } else if (!saved.missingSince) {
              saved = { ...saved, missingSince: reply.fetchedAt };
            }
          }
          return {
            ...prev,
            byTrack: {
              ...prev.byTrack,
              [targetTrack.id]: { ...cur, history: { submissions: reply.submissions, leaderboard: reply.leaderboard }, resultsDate: reply.fetchedAt, savedReceipt: saved },
            },
          };
        });
      }
    } catch (e) {
      if (opToken.current === token) setNotice(errText(e));
    } finally {
      if (opToken.current === token) { activeReqId.current = null; setBusyLabel(null); }
    }
  };

  const inspectCheckout = async (track: YukonTrack) => {
    const dir = await pickFolderDialog();
    if (!dir) return;
    const token = ++opToken.current;
    setNotice(null);
    setBusyLabel("Inspecting checkout & running Privacy Shield scan…");
    try {
      const req = track.canInspect
        ? { rootDir: dir, arm: track.pilot === "arm" }
        : { rootDir: dir, editablePaths: track.editablePaths ?? [] };
      const res = await cloakIpc.yukonInspectCheckout<YukonCheckoutInspectReply>(req);
      if (opToken.current !== token) return;
      updateCache((prev) => {
        const cur = prev.byTrack[track.id] ?? emptyTrackState();
        return { ...prev, byTrack: { ...prev.byTrack, [track.id]: { ...cur, inspections: [res, ...cur.inspections.slice(0, 1)] } } };
      });
      onAnnounce(`Inspected ${res.files.length} files (${formatBytes(res.totalBytes)}).`);
    } catch (e) {
      if (opToken.current === token) setNotice(errText(e));
    } finally {
      if (opToken.current === token) setBusyLabel(null);
    }
  };

  const mutateTrackState = (trackId: string, fn: (cur: YukonTrackState) => YukonTrackState) => {
    updateCache((prev) => {
      const cur = prev.byTrack[trackId] ?? emptyTrackState();
      return { ...prev, byTrack: { ...prev.byTrack, [trackId]: fn(cur) } };
    });
  };

  const copyScrubbedDraft = async (kind: "Submission note" | "GitHub Discussion draft" | "Track research brief", track: YukonTrack, exp?: YukonExperiment, receipt?: YukonReceipt, toChat = false) => {
    const deadEnds = (cache.byTrack[track.id]?.experiments ?? []).filter((e) => e.status === "Dead end");
    const raw = buildDraftText({ kind, track, experiment: exp, receipt, deadEnds });
    try {
      const reply = await cloakIpc.yukonPreflightScan<YukonPreflightReply>({ notes: raw, privateTerms });
      if (!reply.scrubbedNotes) {
        setNotice("Privacy Shield couldn't scrub this draft. Retry before copying.");
        return;
      }
      if (toChat) {
        onOpenInChat(reply.scrubbedNotes);
      } else {
        await copy(reply.scrubbedNotes, kind);
        setNotice(reply.scrubbedCount > 0 ? `Copied scrubbed ${kind.toLowerCase()} (${reply.scrubbedCount} sensitive item${reply.scrubbedCount === 1 ? "" : "s"} masked).` : `Copied Privacy Shield–checked ${kind.toLowerCase()}.`);
      }
    } catch {
      setNotice("Privacy Shield couldn't scrub this draft. Retry before copying.");
    }
  };

  const nowMs = Date.now();
  const matchedTracks = cache.tracks.filter((t) => (!cryptoOnly || t.crypto) && (statusFilter === "All" || trackStateLabel(t, nowMs) === statusFilter) && trackMatches(t, query));
  const savedReceiptChanged = Boolean(
    trackState.savedReceipt && trackState.history?.submissions.some((s) => s.id === trackState.savedReceipt!.receipt.id && JSON.stringify(s) !== JSON.stringify(trackState.savedReceipt!.receipt)),
  );
  const filteredExperiments = trackState.experiments.filter((e) => {
    if (ledgerFilter === "active") return e.status === "Planned" || e.status === "Running";
    if (ledgerFilter === "deadEnd") return e.status === "Dead end";
    if (ledgerFilter === "wins") return e.status === "Frontier win" || e.status === "Promoted";
    return true;
  });

  const subBtn = (id: SubTab, label: string) => (
    <button key={id} type="button" role="tab" aria-selected={subTab === id} tabIndex={subTab === id ? 0 : -1} onClick={() => setSubTab(id)} className={`rounded-[6px] px-3 py-1.5 text-[12px] font-medium cursor-pointer ${subTab === id ? "bg-cta text-cta-text" : "text-sec hover:bg-hover hover:text-ink"}`}>{label}</button>
  );

  const extBtn = (label: string, url: string) => (
    <button type="button" className="cloak-btn-secondary inline-flex items-center gap-1 text-[12px]" disabled={!online} onClick={() => setConfirmUrl(url)}>
      {label}<ExternalLink aria-hidden="true" size={12} />
    </button>
  );

  const renderChart = (track: YukonTrack) => {
    const board = trackState.history?.leaderboard;
    if (!board) return null;
    if (board.paretoPoints.length > 0) {
      return <ParetoSvgChart points={board.paretoPoints} objectives={track.objectives ?? []} onSelectReceipt={(id) => { setResultQuery(id); setSubTab("submissions"); }} />;
    }
    if (board.frontier.length > 0) {
      return <FrontierSvgChart points={board.frontier} unit={unitSuffix} localEstimateMs={bestLocalMedian} onSelectReceipt={(id) => { setResultQuery(id); setSubTab("submissions"); }} />;
    }
    return null;
  };

  return (
    <div className="space-y-4">
      <SectionCard
        title="Yukon Research Workbench"
        subtitle="Public read-only benchmark discovery, lossless Frontier/Pareto analysis, offline Privacy Shield pre-flight, and local hypothesis ledger."
        badge={
          <div className="flex flex-wrap gap-1.5">
            <StatusPill tone="neutral">Public · Read only</StatusPill>
            {online && <StatusPill tone="blue">{viaTor ? "Tor" : "Direct HTTPS"}</StatusPill>}
            <StatusPill tone="amber">Trace unknown</StatusPill>
          </div>
        }
        actions={
          <div role="tablist" onKeyDown={moveTabFocus} aria-label="Yukon sections" className="flex flex-wrap gap-1 rounded-[8px] border border-hairline bg-subtle p-1">
            {subBtn("challenges", "Challenges")}{subBtn("runs", "Runs")}{subBtn("submissions", "Submissions")}{subBtn("settings", "Settings")}
          </div>
        }
      >
        {blockedReason && <AlertBanner tone="warn" actions={<button type="button" className="cloak-btn-secondary text-[12px]" onClick={onOpenGeneral}>Open Settings</button>}>{blockedReason}</AlertBanner>}
        {needsTor && <AlertBanner tone="warn" actions={<button type="button" className="cloak-btn-primary text-[12px]" onClick={onStartTor}>Start Tor</button>}>Start Tor to read public Yukon data.</AlertBanner>}
        {busyLabel && <AlertBanner tone="info" actions={<button type="button" className="cloak-btn-secondary text-[12px]" onClick={cancelActive}>Cancel</button>}>{busyLabel}</AlertBanner>}
        {notice && !busyLabel && <AlertBanner tone="neutral" actions={<button type="button" className="cloak-btn-secondary text-[12px]" onClick={() => setNotice(null)}><X size={12} /></button>}>{notice}</AlertBanner>}
        {saveError && <AlertBanner tone="warn" actions={<button type="button" className="cloak-btn-secondary text-[12px]" onClick={() => setSaveError(!writeYukonCache(cache))}>Retry saving</button>}>Offline storage couldn't save recent Yukon changes.</AlertBanner>}
      </SectionCard>

      {subTab === "challenges" && (
        <SectionCard
          title="Challenges"
          subtitle={cache.catalogDate ? `Saved ${formatDateTime(cache.catalogDate)}` : "Refresh challenges when online to load public tracks."}
          actions={
            <div className="flex flex-wrap items-center gap-2">
              <button type="button" className="cloak-btn-primary inline-flex items-center gap-1.5 text-[12px]" disabled={!online || Boolean(busyLabel) || rateLimited} onClick={() => void runRead("catalog")}><RefreshCw size={13} />Refresh challenges</button>
              {extBtn("Yukon Points", "https://www.yukon.org/leaderboard")}
            </div>
          }
        >
          <div className="flex flex-wrap items-center gap-2">
            <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Name, ID, or https://www.yukon.org/..." aria-label="Find a Yukon track" className="cloak-input flex-1 min-w-[200px]" />
            <label className="inline-flex items-center gap-1.5 text-[12px]"><input type="checkbox" checked={cryptoOnly} onChange={(e) => setCryptoOnly(e.target.checked)} />Cryptography</label>
            <select value={statusFilter} onChange={(e) => setStatusFilter(e.target.value as "All" | "Open" | "Closed")} aria-label="Track status filter" className="cloak-input w-auto">
              <option value="All">All</option><option value="Open">Open</option><option value="Closed">Closed</option>
            </select>
          </div>
          {matchedTracks.length === 0 ? (
            <p className="text-[12.5px] text-sec">{cache.tracks.length === 0 ? "No saved catalog yet. Click Refresh challenges when online." : "No matching tracks. Try clearing filters."}</p>
          ) : (
            <div className="space-y-2">
              {matchedTracks.slice(0, 50).map((t) => {
                const isSel = selectedTrack?.id === t.id;
                return (
                  <SubtlePanel key={t.id} className={isSel ? "ring-1 ring-cta/50 space-y-2.5" : "space-y-1"}>
                    <button type="button" className="w-full text-start cursor-pointer" onClick={() => { setResultQuery(""); updateCache((prev) => ({ ...prev, selectedId: t.id })); }}>
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <span className="font-semibold text-[13px]">{t.title}</span>
                        <span className="text-[11.5px] text-sec">{trackStateLabel(t, nowMs)} · {t.linuxRequired ? "Linux required" : "Check requirements"} · {t.measure}</span>
                      </div>
                    </button>
                    {isSel && (
                      <div className="space-y-2 pt-1 border-t border-hairline">
                        <p className="text-[12px]">{t.requirements}</p>
                        {t.summaryLines.map((line, i) => <p key={i} className="text-[12px] text-sec tabular-nums">{line}</p>)}
                        {renderChart(t)}
                        <div className="flex flex-wrap gap-2">
                          <button type="button" className="cloak-btn-primary text-[12px]" onClick={() => setSubTab("submissions")}>Leaderboard & results</button>
                          <button type="button" className="cloak-btn-secondary text-[12px]" onClick={() => setSubTab("runs")}>Open research lab</button>
                          {t.page && extBtn("Challenge page", `https://www.yukon.org/${t.page}`)}
                          {t.sourceUrl && extBtn("Source repo", t.sourceUrl)}
                        </div>
                        <Disclosure title="Source and rules" open={Boolean(expandedRules[t.id])} onToggle={() => setExpandedRules((p) => ({ ...p, [t.id]: !p[t.id] }))}>
                          {t.ruleLines.map((rl, i) => <p key={i} className={`text-[12px] ${rl.mono ? "font-mono-cloak" : ""}`}>{rl.text}</p>)}
                        </Disclosure>
                      </div>
                    )}
                  </SubtlePanel>
                );
              })}
            </div>
          )}
        </SectionCard>
      )}

      {subTab === "runs" && (
        <>
          <AlertBanner tone="warn">Managed runs are unavailable. Cloak never invokes the Yukon CLI, never auto-executes coding agents, and never spends funds automatically.</AlertBanner>
          {!selectedTrack ? (
            <SectionCard title="Select a track"><button type="button" className="cloak-btn-primary text-[12px]" onClick={() => setSubTab("challenges")}>Choose track in Challenges</button></SectionCard>
          ) : (
            <>
              <SectionCard
                title={`Local checkout & Privacy Shield pre-flight · ${selectedTrack.title}`}
                subtitle={selectedTrack.canInspect ? "Pinned labinius.fast manifest check + offline Privacy Shield secret scan." : (selectedTrack.editablePaths?.length ? `Unpinned pre-flight on editablePaths (${selectedTrack.editablePaths.join(", ")}). Source revision unverified.` : "No editablePaths declared by this track.")}
                actions={
                  <div className="flex flex-wrap gap-2">
                    <button type="button" className="cloak-btn-primary inline-flex items-center gap-1.5 text-[12px]" disabled={Boolean(busyLabel) || (!selectedTrack.canInspect && !(selectedTrack.editablePaths?.length))} onClick={() => void inspectCheckout(selectedTrack)}><FolderSearch size={13} />Inspect checkout…</button>
                    <button type="button" className="cloak-btn-secondary text-[12px]" disabled={!chatAvailable} onClick={() => void copyScrubbedDraft("Track research brief", selectedTrack, undefined, undefined, true)}>Draft in Local Chat</button>
                  </div>
                }
              >
                {trackState.inspections[0] && (() => {
                  const curr = trackState.inspections[0], prev = trackState.inspections[1];
                  const limit = selectedTrack.maxSubmissionBytes ?? null;
                  const ratio = limit && limit > 0 ? Math.min(curr.totalBytes / limit, 1) : null;
                  const diff = prev ? diffInspections(curr, prev) : null;
                  return (
                    <div className="space-y-2.5">
                      <div className="flex flex-wrap items-center gap-2 text-[12px]">
                        <StatusPill tone={curr.manifestVerified ? "green" : "amber"}>{curr.manifestVerified ? "Pinned manifest verified" : "Unpinned local pre-flight · revision unverified"}</StatusPill>
                        <span className="font-mono-cloak text-sec">{curr.scopeLabel} · {curr.files.length} files · {formatBytes(curr.totalBytes)}</span>
                      </div>
                      {ratio !== null && limit !== null && (
                        <div className="space-y-1">
                          <div className="flex justify-between text-[11.5px] tabular-nums"><span>Upload byte budget</span><span className={curr.totalBytes > limit ? "text-err" : "text-sec"}>{curr.totalBytes.toLocaleString()} / {limit.toLocaleString()} bytes</span></div>
                          <div className="h-2 rounded-full bg-subtle overflow-hidden"><div className={`h-full ${curr.totalBytes > limit ? "bg-err" : ratio > 0.8 ? "bg-warn" : "bg-cta"}`} style={{ width: `${Math.round(ratio * 100)}%` }} /></div>
                        </div>
                      )}
                      {diff && <p className="text-[11.5px] text-sec tabular-nums">Delta vs prior · +{diff.added} added · ~{diff.changed} changed · -{diff.removed} removed · {diff.byteDelta >= 0 ? "+" : ""}{diff.byteDelta.toLocaleString()} bytes</p>}
                      {curr.preflightFindings.length === 0 ? (
                        <p className="inline-flex items-center gap-1.5 text-[12px] text-ok"><ShieldCheck size={14} />Privacy Shield pre-flight: 0 secrets detected in editable text files.</p>
                      ) : (
                        <Disclosure title={`Privacy Shield flagged ${curr.preflightFindings.length} potential secret${curr.preflightFindings.length === 1 ? "" : "s"}`} open={expandedFindings} onToggle={() => setExpandedFindings((v) => !v)} badge={<StatusPill tone="amber" icon={<ShieldAlert size={11} />}>Review</StatusPill>}>
                          {curr.preflightFindings.slice(0, 25).map((f, i) => <p key={i} className="font-mono-cloak text-[11.5px] text-warn">{f.path}:{f.line} · {f.kind}</p>)}
                        </Disclosure>
                      )}
                      <Disclosure title="File list and SHA-256" open={expandedFiles} onToggle={() => setExpandedFiles((v) => !v)}>
                        <div className="space-y-1.5 max-h-56 overflow-auto">
                          {curr.files.slice(0, 60).map((f) => (
                            <div key={f.id} className="text-[11.5px] font-mono-cloak">
                              <div>{f.id} · {f.bytes.toLocaleString()} B{f.binary ? " · Binary" : ""}{f.executable ? " · Exec" : ""}</div>
                              <div className="text-sec truncate">{f.digest}</div>
                            </div>
                          ))}
                        </div>
                      </Disclosure>
                    </div>
                  );
                })()}
              </SectionCard>

              <SectionCard
                title="Research ledger & local trials"
                badge={<StatusPill tone="amber">Local Dev Estimate · Unverified</StatusPill>}
                actions={
                  <div className="flex flex-wrap gap-1.5">
                    <select value={ledgerFilter} onChange={(e) => setLedgerFilter(e.target.value as LedgerFilter)} aria-label="Filter experiments" className="cloak-input w-auto text-[12px]">
                      <option value="all">All</option><option value="active">Active</option><option value="deadEnd">Dead ends</option><option value="wins">Wins</option>
                    </select>
                    <button type="button" className="cloak-btn-secondary text-[12px]" onClick={() => void copyScrubbedDraft("Track research brief", selectedTrack)}>Copy Track Brief</button>
                  </div>
                }
              >
                <div className="grid gap-2 sm:grid-cols-[150px_1fr_140px_90px_auto]">
                  <select value={lens} onChange={(e) => setLens(e.target.value as YukonLens)} aria-label="Research lens" className="cloak-input text-[12px]">
                    {YUKON_LENSES.map((l) => <option key={l.id} value={l.id}>{l.label}</option>)}
                  </select>
                  <input value={hypInput} onChange={(e) => setHypInput(e.target.value)} placeholder="One falsifiable mechanism or optimization" aria-label="Hypothesis" className="cloak-input text-[12px]" />
                  <input value={targetInput} onChange={(e) => setTargetInput(e.target.value)} placeholder={selectedTrack.editablePaths?.[0] ?? "solution/"} aria-label="Target path" className="cloak-input text-[12px]" />
                  <input value={baselineInput} onChange={(e) => setBaselineInput(e.target.value)} placeholder="Base ms" aria-label="Baseline ms" className="cloak-input text-[12px]" />
                  <button
                    type="button" className="cloak-btn-primary text-[12px]" disabled={!hypInput.trim()}
                    onClick={() => {
                      const base = Number(baselineInput);
                      const exp: YukonExperiment = {
                        id: crypto.randomUUID(), createdAt: new Date().toISOString(), lens,
                        hypothesis: hypInput.trim().slice(0, 240), targetFile: targetInput.trim().slice(0, 160),
                        baselineMs: Number.isFinite(base) && base > 0 ? base : null, trialsMs: [], status: "Planned", notes: "",
                      };
                      mutateTrackState(selectedTrack.id, (cur) => ({ ...cur, experiments: [exp, ...cur.experiments].slice(0, 100) }));
                      setHypInput(""); setTargetInput(""); setBaselineInput("");
                    }}
                  >Add</button>
                </div>
                {filteredExperiments.length === 0 ? (
                  <p className="text-[12px] text-sec">Log hypotheses, local 5-trial timings, and dead ends here so parallel runs avoid repeating failed ideas.</p>
                ) : (
                  <div className="space-y-2">
                    {filteredExperiments.slice(0, 20).map((exp) => {
                      const med = medianMs(exp.trialsMs), validCount = validTrials(exp.trialsMs).length;
                      const tDraft = trialDrafts[exp.id] ?? "", parsedTrial = Number(tDraft);
                      return (
                        <SubtlePanel key={exp.id} className="space-y-2">
                          <div className="flex flex-wrap items-center justify-between gap-2">
                            <div className="flex items-center gap-2">
                              <StatusPill tone={exp.status === "Frontier win" || exp.status === "Promoted" ? "green" : exp.status === "Dead end" ? "amber" : exp.status === "Running" ? "blue" : "neutral"}>{exp.status}</StatusPill>
                              <span className="text-[11.5px] text-sec">{exp.lens}</span>
                            </div>
                            <div className="flex items-center gap-1.5">
                              <select value={exp.status} aria-label="Experiment status" className="cloak-input w-auto text-[11.5px]" onChange={(e) => mutateTrackState(selectedTrack.id, (cur) => ({ ...cur, experiments: cur.experiments.map((x) => x.id === exp.id ? { ...x, status: e.target.value as YukonExperimentStatus } : x) }))}>
                                {YUKON_STATUSES.map((st) => <option key={st} value={st}>{st}</option>)}
                              </select>
                              <button type="button" className="cloak-btn-secondary p-1 text-err" aria-label="Delete experiment" onClick={() => mutateTrackState(selectedTrack.id, (cur) => ({ ...cur, experiments: cur.experiments.filter((x) => x.id !== exp.id) }))}><Trash2 size={12} /></button>
                            </div>
                          </div>
                          <p className="text-[13px]">{exp.hypothesis}</p>
                          {exp.targetFile && <p className="font-mono-cloak text-[11.5px] text-sec">{exp.targetFile}</p>}
                          {med !== null && <p className="text-[12px] text-warn tabular-nums">Local p50 · {med.toFixed(2)}{unitSuffix} ({validCount} trials · unverified)</p>}
                          <input value={exp.notes} onChange={(e) => mutateTrackState(selectedTrack.id, (cur) => ({ ...cur, experiments: cur.experiments.map((x) => x.id === exp.id ? { ...x, notes: e.target.value.slice(0, 600) } : x) }))} placeholder="Notes / dead-end takeaway (scrubbed before export)" aria-label="Experiment notes" className="cloak-input w-full text-[11.5px]" />
                          <div className="flex flex-wrap items-center gap-2">
                            <input value={tDraft} onChange={(e) => setTrialDrafts((p) => ({ ...p, [exp.id]: e.target.value }))} placeholder="Trial ms" aria-label="Trial duration" className="cloak-input w-24 text-[12px]" />
                            <button type="button" className="cloak-btn-secondary text-[11.5px]" disabled={!Number.isFinite(parsedTrial) || parsedTrial <= 0} onClick={() => { mutateTrackState(selectedTrack.id, (cur) => ({ ...cur, experiments: cur.experiments.map((x) => x.id === exp.id ? { ...x, trialsMs: [...x.trialsMs.slice(-19), parsedTrial] } : x) })); setTrialDrafts((p) => ({ ...p, [exp.id]: "" })); }}>+ Trial</button>
                            <button type="button" className="cloak-btn-secondary text-[11.5px]" onClick={() => void copyScrubbedDraft("GitHub Discussion draft", selectedTrack, exp)}>Copy Discussion</button>
                            <button type="button" className="cloak-btn-secondary text-[11.5px]" disabled={!chatAvailable} onClick={() => void copyScrubbedDraft("GitHub Discussion draft", selectedTrack, exp, undefined, true)}>Draft in Chat</button>
                          </div>
                        </SubtlePanel>
                      );
                    })}
                  </div>
                )}
              </SectionCard>

              <SectionCard title="Cloak Incognito guarded agent command" subtitle="Copy-only shell setup routing your coding agent through Cloak Incognito. Never auto-executed.">
                <div className="flex flex-wrap items-center gap-2">
                  <select value={agentCli} onChange={(e) => setAgentCli(e.target.value)} aria-label="Preferred coding agent" className="cloak-input w-auto text-[12px]">
                    <option value="claude">Claude Code</option><option value="codex">Codex</option><option value="opencode">OpenCode</option><option value="pi">Pi</option>
                  </select>
                  <button type="button" className="cloak-btn-secondary inline-flex items-center gap-1.5 text-[12px]" onClick={() => { void copy(buildGuardedAgentCommand({ track: selectedTrack, agent: agentCli, lens, doorPort: state.doorPort, platform: state.platform }), "Guarded command"); setNotice("Copied guarded Cloak Incognito command. Review before running; Cloak never invokes the Yukon CLI."); }}><Copy size={12} />Copy guarded agent command</button>
                  <span className="text-[11.5px] text-sec">Gateway: 127.0.0.1:{state.doorPort} · Actual solver model: Unknown</span>
                </div>
              </SectionCard>
            </>
          )}
        </>
      )}

      {subTab === "submissions" && (
        <SectionCard
          title={selectedTrack ? `Frontier & public submissions · ${selectedTrack.title}` : "Public submissions"}
          subtitle={trackState.resultsDate ? `Saved ${formatDateTime(trackState.resultsDate)}` : "Refresh results to fetch public submissions."}
          actions={selectedTrack && <button type="button" className="cloak-btn-primary inline-flex items-center gap-1.5 text-[12px]" disabled={!online || Boolean(busyLabel) || rateLimited} onClick={() => void runRead("history")}><RefreshCw size={13} />Refresh results</button>}
        >
          {!selectedTrack ? (
            <button type="button" className="cloak-btn-primary text-[12px]" onClick={() => setSubTab("challenges")}>Choose track in Challenges</button>
          ) : (
            <div className="space-y-3">
              {trackState.savedReceipt && (
                <SubtlePanel className="space-y-1">
                  <div className="flex items-center justify-between"><span className="text-[12px] font-semibold">Saved receipt</span><span className="text-[11px] text-sec tabular-nums">Last seen · {formatDateTime(trackState.savedReceipt.lastSeenAt)}</span></div>
                  <p className="font-mono-cloak text-[11.5px]">{trackState.savedReceipt.receipt.id}</p>
                  <p className="text-[12px]">{trackState.savedReceipt.receipt.solver} · {trackState.savedReceipt.receipt.decision} · Official {trackState.savedReceipt.receipt.score ?? "Unavailable"}</p>
                  {savedReceiptChanged && <p className="text-[11.5px] text-warn">The history shows a different version of this receipt.</p>}
                  {trackState.savedReceipt.missingSince && <p className="text-[11.5px] text-sec">Missing from results dated {formatDateTime(trackState.savedReceipt.missingSince)}. Showing last saved copy.</p>}
                </SubtlePanel>
              )}
              {renderChart(selectedTrack)}
              {trackState.history ? (
                <>
                  {trackState.history.leaderboard.unrankedReason ? (
                    <p className="text-[12px] text-sec">{trackState.history.leaderboard.unrankedReason}</p>
                  ) : (
                    <div className="grid gap-2 sm:grid-cols-2">
                      {trackState.history.leaderboard.leaderIds.slice(0, 10).map((lid, idx) => {
                        const row = trackState.history!.submissions.find((s) => s.id === lid);
                        return row ? (
                          <SubtlePanel key={lid} className="text-[12px]">
                            <div className="font-semibold">#{idx + 1} · {row.solver}</div>
                            <div className="text-sec tabular-nums">{row.score ?? "Unscored"}{unitSuffix} · {row.promotionStatus ?? "Unreported"}</div>
                          </SubtlePanel>
                        ) : null;
                      })}
                    </div>
                  )}
                  <input value={resultQuery} onChange={(e) => setResultQuery(e.target.value)} placeholder="Filter by solver or receipt ID" aria-label="Search submissions" className="cloak-input w-full text-[12px]" />
                  <div className="space-y-2 max-h-[380px] overflow-auto">
                    {trackState.history.submissions.filter((r) => receiptMatches(r, resultQuery)).slice(0, 30).map((row) => (
                      <SubtlePanel key={row.id} className="space-y-1.5 text-[12px]">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <span className="font-semibold">{row.solver} · {row.decision}</span>
                          <span className="tabular-nums text-sec">{row.score ?? "Unavailable"}{unitSuffix} · {row.promotionStatus ?? "Unreported"}</span>
                        </div>
                        <div className="flex flex-wrap items-center gap-1.5 text-[11px] font-mono-cloak">
                          <span className="rounded-full bg-hover px-2 py-0.5">Submitted {row.submittedRev ? row.submittedRev.slice(0, 8) : "—"}</span>
                          <span>→</span>
                          <span className="rounded-full bg-hover px-2 py-0.5">Evaluated {row.evaluatedRev ? row.evaluatedRev.slice(0, 8) : "—"}</span>
                          <span>→</span>
                          <span className="rounded-full bg-hover px-2 py-0.5">{row.decision}{row.promotedRev ? ` · ${row.promotedRev.slice(0, 8)}` : ""}</span>
                        </div>
                        {row.claimedScoreText && <p className="text-[11.5px] text-sec tabular-nums">Claimed {row.claimedScoreText} vs Official {row.score ?? "Unavailable"}</p>}
                        <div className="flex flex-wrap gap-2">
                          <button type="button" className="cloak-btn-secondary text-[11.5px]" onClick={() => void copyScrubbedDraft("Submission note", selectedTrack, undefined, row)}>Copy scrubbed note</button>
                          <button type="button" className="cloak-btn-secondary text-[11.5px]" onClick={() => mutateTrackState(selectedTrack.id, (cur) => ({ ...cur, savedReceipt: { receipt: row, savedAt: new Date().toISOString(), lastSeenAt: cur.resultsDate ?? new Date().toISOString(), missingSince: null } }))}>{trackState.savedReceipt ? "Replace saved receipt" : "Save receipt"}</button>
                        </div>
                      </SubtlePanel>
                    ))}
                  </div>
                </>
              ) : (
                <p className="text-[12px] text-sec">No saved results yet. Click Refresh results when online.</p>
              )}
            </div>
          )}
        </SectionCard>
      )}

      {subTab === "settings" && (
        <SectionCard title="Yukon privacy, MCP tools & offline storage">
          <div className="space-y-2 text-[12.5px]">
            <p><strong>Trace capture:</strong> Unknown · <strong>CLI telemetry:</strong> Unknown · <strong>Actual solver model:</strong> Unknown</p>
            <p className="text-sec">Cloak never invokes the <code>yukon</code> CLI (even passive status checks can sync transcripts in the background). Connected coding agents can use Cloak's Local Context MCP tools (<code>cloak_yukon_describe</code>, <code>cloak_yukon_preflight_scan</code>, <code>cloak_yukon_inspect_checkout</code>, <code>cloak_yukon_ledger</code>) under your Permission Center grants.</p>
            <div className="flex flex-wrap gap-2 pt-1">
              {extBtn("Yukon website", "https://www.yukon.org/")}
              {extBtn("Regents Yukon guidance", "https://regents.sh/keyfleet/skills/yukon/SKILL.md")}
            </div>
            <div className="pt-2 border-t border-hairline flex flex-wrap items-center gap-2">
              {confirmClear ? (
                <>
                  <button type="button" className="cloak-btn-primary bg-err text-white text-[12px]" onClick={() => { const reqId = activeReqId.current; opToken.current += 1; activeReqId.current = null; setBusyLabel(null); if (reqId) void cloakIpc.yukonRead({ op: "cancel", requestId: reqId }).catch(() => {}); localStorage.removeItem(YUKON_CACHE_KEY); setCache(emptyCache()); setConfirmClear(false); setNotice("Saved Yukon data cleared."); }}>Confirm clear</button>
                  <button type="button" className="cloak-btn-secondary text-[12px]" onClick={() => setConfirmClear(false)}>Keep data</button>
                </>
              ) : (
                <button type="button" className="cloak-btn-secondary text-err text-[12px]" onClick={() => setConfirmClear(true)}>Clear saved Yukon data…</button>
              )}
            </div>
          </div>
        </SectionCard>
      )}

      <Modal
        open={confirmUrl !== null}
        title="Open external link in browser?"
        subtitle="Cloak will open this URL in your default web browser outside Cloak's isolated transport."
        onClose={() => setConfirmUrl(null)}
        footer={
          <div className="flex justify-end gap-2">
            <button type="button" className="cloak-btn-secondary text-[12px]" onClick={() => setConfirmUrl(null)}>Cancel</button>
            <button type="button" className="cloak-btn-primary text-[12px]" onClick={() => { const target = confirmUrl; setConfirmUrl(null); if (target) void cloakIpc.openYukonUrl(target).catch((e) => setNotice(errText(e))); }}>Open in browser</button>
          </div>
        }
      >
        <p className="font-mono-cloak text-[12px] break-all">{confirmUrl}</p>
      </Modal>
    </div>
  );
}
