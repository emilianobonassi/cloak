import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import {
  AlertTriangle, CheckCircle2, Download, Eye, KeyRound, Lock, Play, RefreshCw, RotateCcw,
  ShieldCheck, Sparkles, Square, Trash2,
} from "lucide-react";
import { cloakIpc } from "../lib/ipc";
import { errText, formatDateTime } from "../lib/format";
import { useAsyncAction } from "../lib/hooks";
import { formatMicroUsd, parseUsdToMicro, type AppStateSnapshot, type Phase3RuntimeStatusDto } from "../types/cloak";
import { Disclosure, StatusPill } from "../components/Controls";
import { OutsideLink } from "../components/Feedback";
import { IntegrationLogo } from "../components/ProviderLogos";
import { AlertBanner, MetricStrip, SectionCard, SubtlePanel, ToggleRow } from "../components/primitives";

type Residency = "global" | "enterpriseEu" | "enterpriseCustom";
type StorePrompts = "unknownUserDeclared" | "declaredOff" | "declaredOn";
type Capability = "chat" | "completions" | "vision" | "tools" | "reasoning" | "structuredJson";
type OutputMode = "text" | "json" | "validatedJson";
type RiskTier = "readOnly" | "mutating" | "highRisk" | "secretBearing";
type ToolStatus = "approved" | "pendingApproval" | "denied" | "blocked";
type ProfileDto = {
  residency: Residency, customBaseUrl?: string | null, storePrompts: StorePrompts, viaTor: boolean,
  selectedModelId?: string | null, maxConcurrency: number, dailySpendCapMicroUsd: number,
  sessionSpendCapMicroUsd?: number, perRequestCapMicroUsd: number,
};
type ModelDto = {
  id: string, ownedBy?: string | null, contextWindow?: number | null, quantization?: string | null,
  inputUsdPerMtok?: number | null, outputUsdPerMtok?: number | null, capabilities: Capability[],
};
type ReceiptDto = {
  id: string, timestamp: string, endpointHost: string, modelId: string, estimatedMicroUsd?: number | null,
  status: string, partialStream?: boolean, clientStopped?: boolean, viaTor?: boolean,
  latencyMs?: number | null, privacyMaskedCount?: number, redactedSummary: string,
};
type PreviewDto = {
  allowed: boolean, blockedSecrets: string[], maskedPiiCount: number, previewPrompt: string,
  estimatedMicroUsd?: number | null, estimatedCachedSavingsPct?: number | null,
  residencyHost: string, transportLabel: string,
};
type SnapshotDto = {
  state: {
    profile: ProfileDto, cachedCatalog?: { endpointOrigin: string, fetchedAt: string, models: ModelDto[] } | null,
    recentReceipts: ReceiptDto[], quarantinedCorruptPath?: string | null,
  },
  hasApiKey: boolean, offlineSessionEnforced: boolean, torRunning: boolean, doorAddress: string,
  spentTodayMicroUsd: number, inFlightReservedMicroUsd?: number, sessionSpentMicroUsd?: number,
  sessionEffectiveMicroUsd?: number, latencyMs?: number, stale?: boolean, removedCount?: number,
  telemetry?: {
    avgLatencyMs?: number | null, cacheHitPct?: number | null, cachedTokensSaved: number,
    verifiedReceiptCount: number, totalReceiptCount: number, totalPrivacyMasked: number,
  },
  receiptVerifications?: Record<string, { residencyVerified: boolean, transportLabel: string }>,
  codingAgents?: Array<{ id: string, label: string, detail: string }>,
  detectedAgents?: string[], wiredAgents: string[], readiness?: { state: string, nextStep: string },
};
type ValidationResult = { valid: boolean, validatedBy: string, errors: Array<{ path?: string, message?: string } | string> };
type ToolItem = { id: string, toolName: string, canonicalArgsJson: string, reason: string, riskTier: RiskTier, status: ToolStatus };
type TurnDto = {
  status: string, text: string, reasoning: string, toolCalls: Array<{ name: string, arguments: string }>,
  servedHost?: string | null, privacyMaskedCount?: number, validation?: ValidationResult | null,
  error?: string | null, snapshot?: SnapshotDto,
};

const DASHBOARD_URL = "https://platform.pearlresearch.ai";
const RESIDENCY_META: Record<Residency, { label: string, endpoint: string }> = {
  global: { label: "Global (US / Global)", endpoint: "https://inference.pearlresearch.ai/v1" },
  enterpriseEu: { label: "Enterprise EU", endpoint: "https://inference-eu.pearlresearch.ai/v1" },
  enterpriseCustom: { label: "Enterprise Custom HTTPS", endpoint: "Custom HTTPS endpoint" },
};
const POSTURE_META: Record<StorePrompts, { picker: string, honesty: string }> = {
  unknownUserDeclared: { picker: "Unknown — verify in Pearl dashboard", honesty: "Store prompts: Unknown / user declared" },
  declaredOff: { picker: "User declared Off", honesty: "Store prompts: User declared Off (verify in Pearl dashboard)" },
  declaredOn: { picker: "User declared On", honesty: "Store prompts: User declared On (verify in Pearl dashboard)" },
};
const CAP_FILTERS: ReadonlyArray<[Capability | null, string]> = [
  [null, "All"], ["chat", "Chat"], ["completions", "Completions"], ["vision", "Vision"],
  ["tools", "Tools"], ["reasoning", "Reasoning"], ["structuredJson", "JSON Schema"],
];
const OUTPUT_MODES: ReadonlyArray<[OutputMode, string]> = [
  ["text", "Text"], ["json", "JSON"], ["validatedJson", "Validated JSON (Cloak)"],
];
const FALLBACK_AGENTS = [
  ["claude-code", "Claude Code", "Anthropic CLI via Cloak localhost pass"],
  ["codex", "Codex CLI", "OpenAI CLI routed via Cloak Door"],
  ["hermes", "Hermes Agent", "Personal agent routed via Cloak Door"],
  ["grok-build", "Cursor / Grok Build", "Editor agent routed via Cloak Door"],
  ["opencode", "OpenCode", "OpenAI-compatible localhost coding agent"],
  ["aider", "Aider", "Terminal pair programmer over 127.0.0.1"],
  ["continue", "Continue", "IDE assistant routed via Cloak Door"],
  ["cline", "Cline", "Autonomous editor agent with local approval"],
].map(([id, label, detail]) => ({ id, label, detail }));
const RISK_LABELS: Record<RiskTier, string> = {
  readOnly: "Read-only", mutating: "Mutating", highRisk: "High risk", secretBearing: "Secret detected",
};
const DEFAULT_SCHEMA =
  '{"type":"object","required":["summary","confidence"],'
  + '"properties":{"summary":{"type":"string","minLength":1},'
  + '"confidence":{"type":"number","minimum":0,"maximum":1}},"additionalProperties":false}';

const fmtPrice = (i?: number | null, o?: number | null) =>
  typeof i === "number" && Number.isFinite(i) && typeof o === "number" && Number.isFinite(o)
    ? `$${i.toFixed(2)} in / $${o.toFixed(2)} out per 1M` : "Pricing unknown";
const fmtCtx = (n?: number | null) =>
  typeof n === "number" && n > 0 ? (n >= 1000 ? `${Math.round(n / 1000)}k ctx` : `${n} ctx`) : null;
const filterBy = <T,>(items: T[], query: string, textOf: (x: T) => string) => {
  const q = query.trim().toLowerCase();
  return !q ? items : items.filter((x) => textOf(x).toLowerCase().includes(q));
};

function Btn({ children, onClick, primary = false, disabled = false, warn = false }: {
  children: ReactNode, onClick: () => void, primary?: boolean, disabled?: boolean, warn?: boolean,
}) {
  const cls = primary ? "cloak-btn-primary" : `cloak-btn-secondary${warn ? " text-warn" : ""}`;
  return (
    <button type="button" disabled={disabled} onClick={onClick} className={`${cls} inline-flex items-center gap-1.5`}>
      {children}
    </button>
  );
}

function PillBar<T extends string | null>({ options, value, onChange, ariaLabel }: {
  options: ReadonlyArray<[T, string]>, value: T, onChange: (v: T) => void, ariaLabel: string,
}) {
  return (
    <div className="flex flex-wrap gap-1.5" role="group" aria-label={ariaLabel}>
      {options.map(([key, label]) => (
        <button key={label} type="button" aria-pressed={value === key} onClick={() => onChange(key)}
          className={`rounded-full px-2.5 py-0.5 text-[11.5px] font-medium cursor-pointer ${
            value === key ? "bg-cta text-cta-text" : "border border-strong bg-card text-sec hover:bg-hover"
          }`}>{label}</button>
      ))}
    </div>
  );
}

function Field({ label, ariaLabel, value, onChange, placeholder, rows, mono = false }: {
  label: string, ariaLabel: string, value: string, onChange: (v: string) => void,
  placeholder?: string, rows?: number, mono?: boolean,
}) {
  const cls = `cloak-input w-full ${mono ? "font-mono-cloak text-[11.5px]" : "text-[12px]"}`;
  return (
    <label className="space-y-1 text-[12px]">
      <span className="block font-medium text-sec">{label}</span>
      {rows ? (
        <textarea aria-label={ariaLabel} rows={rows} value={value} onChange={(e) => onChange(e.target.value)} className={cls} />
      ) : (
        <input aria-label={ariaLabel} value={value} onChange={(e) => onChange(e.target.value)}
          placeholder={placeholder} className={cls} />
      )}
    </label>
  );
}

function SelectField<T extends string>({ label, value, options, onChange }: {
  label: string, value: T, options: Array<[T, string]>, onChange: (v: T) => void,
}) {
  return (
    <label className="space-y-1 text-[12px]">
      <span className="block font-medium text-sec">{label}</span>
      <select aria-label={label} value={value} onChange={(e) => onChange(e.target.value as T)} className="cloak-input w-full text-[12px]">
        {options.map(([k, txt]) => <option key={k} value={k}>{txt}</option>)}
      </select>
    </label>
  );
}

function FilterList<T>({
  total, filtered, query, onQuery, placeholder, ariaLabel, emptyText, noMatchText, clearLabel,
  onClear, alwaysSearch = false, renderItem,
}: {
  total: number, filtered: T[], query: string, onQuery: (v: string) => void,
  placeholder: string, ariaLabel: string, emptyText: string, noMatchText: string,
  clearLabel: string, onClear: () => void, alwaysSearch?: boolean, renderItem: (item: T) => ReactNode,
}) {
  if (total === 0) return <p className="text-[12px] text-sec">{emptyText}</p>;
  return (
    <div className="space-y-2">
      {(alwaysSearch || total > 5) && (
        <div className="flex flex-wrap items-center gap-2">
          <input type="search" aria-label={ariaLabel} value={query} onChange={(e) => onQuery(e.target.value)}
            placeholder={placeholder} className="cloak-input min-w-[180px] flex-1 text-[12px]" />
          <span className="text-[12px] text-sec tabular-nums">
            {filtered.length === total ? `${total}` : `${filtered.length} of ${total}`}
          </span>
        </div>
      )}
      {filtered.length === 0 ? (
        <div className="flex flex-wrap items-center justify-between gap-2">
          <p className="text-[12px] text-sec">{noMatchText}</p>
          <Btn onClick={onClear}>{clearLabel}</Btn>
        </div>
      ) : (
        <div className={filtered.length > 5 ? "max-h-[340px] space-y-2 overflow-y-auto pr-1" : "space-y-2"}>
          {filtered.map(renderItem)}
        </div>
      )}
    </div>
  );
}

function CapField({ label, ariaLabel, value, onChange, inputRef, type = "text", width = "w-[86px]" }: {
  label: string, ariaLabel: string, value: string | number, onChange: (v: string) => void,
  inputRef?: React.RefObject<HTMLInputElement | null>, type?: string, width?: string,
}) {
  return (
    <label className="space-y-1 text-[12px]">
      <span className="block text-sec">{label}</span>
      <input ref={inputRef} type={type} min={type === "number" ? 1 : undefined} max={type === "number" ? 16 : undefined}
        aria-label={ariaLabel} value={value} onChange={(e) => onChange(e.target.value)}
        className={`cloak-input ${width} font-mono-cloak text-[12px]`} />
    </label>
  );
}

export function PearlView({ state, phase3Status, onOpenGeneral, onStartTor, onAnnounce }: {
  state: AppStateSnapshot, phase3Status: Phase3RuntimeStatusDto | null,
  onOpenGeneral: () => void, onStartTor: () => void, onAnnounce: (msg: string) => void,
}) {
  const [snap, setSnap] = useState<SnapshotDto | null>(null);
  const [keyDraft, setKeyDraft] = useState("");
  const [replacingKey, setReplacingKey] = useState(false);
  const [residencyDraft, setResidencyDraft] = useState<Residency>("global");
  const [customUrlDraft, setCustomUrlDraft] = useState("");
  const keyInputRef = useRef<HTMLInputElement | null>(null);
  const dailyCapInputRef = useRef<HTMLInputElement | null>(null);
  const refreshGenRef = useRef(0);
  const snapshotSeqRef = useRef(0);
  const activeRunIdRef = useRef<string | null>(null);
  const previewGenRef = useRef(0);
  const editingCustomRef = useRef(false);
  const editingLimitsRef = useRef(false);
  const utcDayRef = useRef(new Date().toISOString().slice(0, 10));

  const [pg, setPg] = useState({
    mode: "text" as OutputMode, sys: "You are a concise, precise assistant.", prompt: "",
    text: "", reasoning: "", tools: [] as Array<{ name: string, arguments: string }>,
    status: null as string | null, preview: null as PreviewDto | null,
    candidate: '{"summary": "Ready", "confidence": 0.92}', schema: DEFAULT_SCHEMA,
    validation: null as ValidationResult | null,
    toolName: "write_file", toolArgs: '{"path":"notes.md","content":"Draft output"}',
  });
  const patchPg = (p: Partial<typeof pg>) => setPg((prev) => ({ ...prev, ...p }));
  const [queries, setQueries] = useState({ model: "", cap: null as Capability | null, approval: "", receipt: "" });
  const [limits, setLimits] = useState({ daily: "25.00", session: "0.00", perReq: "2.00", conc: 4 });
  const [approvals, setApprovals] = useState<ToolItem[]>([]);
  const approvalsRef = useRef<ToolItem[]>([]);
  const updateApprovals = useCallback((fn: (prev: ToolItem[]) => ToolItem[]) => {
    const next = fn(approvalsRef.current);
    approvalsRef.current = next;
    setApprovals(next);
  }, []);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [uiFlags, setUiFlags] = useState({ toolsOpen: true, agentsOpen: true, confirmClear: false });

  const applySnapshot = useCallback((next: SnapshotDto, syncRes = true, syncLim = false) => {
    setSnap(next);
    const pr = next.state.profile;
    if (syncRes || !editingCustomRef.current) {
      setResidencyDraft(pr.residency);
      setCustomUrlDraft(pr.customBaseUrl ?? "");
      editingCustomRef.current = false;
    }
    if (syncLim || !editingLimitsRef.current) {
      setLimits({
        daily: (pr.dailySpendCapMicroUsd / 1_000_000).toFixed(2),
        session: ((pr.sessionSpendCapMicroUsd ?? 0) / 1_000_000).toFixed(2),
        perReq: (pr.perRequestCapMicroUsd / 1_000_000).toFixed(2),
        conc: Math.max(1, Math.min(16, pr.maxConcurrency || 4)),
      });
      editingLimitsRef.current = false;
    }
  }, []);

  const cancelActiveRun = useCallback((nextStatus?: string, clearPreview = false) => {
    const had = activeRunIdRef.current !== null;
    activeRunIdRef.current = null;
    previewGenRef.current += 1;
    if (clearPreview) setPg((p) => ({ ...p, preview: null }));
    if (had) {
      void cloakIpc.pearlAction("cancel_prompt").catch(() => {});
      if (nextStatus) setPg((p) => (p.status === "streaming" ? { ...p, status: nextStatus } : p));
    }
  }, []);

  const loadAct = useAsyncAction(async () => {
    const seq = ++snapshotSeqRef.current;
    const res = await cloakIpc.pearlAction<SnapshotDto>("load_state");
    if (seq === snapshotSeqRef.current) {
      if (res.offlineSessionEnforced) cancelActiveRun("client_stopped");
      applySnapshot(res, false, false);
    }
  });

  useEffect(() => {
    if (state.offlineSessionEnforced || state.securityProfile !== "privateCloud") {
      cancelActiveRun("client_stopped");
    }
    void loadAct.run();
  }, [state.securityProfile, state.offlineSessionEnforced, state.pearlTor, phase3Status?.torState, cancelActiveRun]);

  useEffect(() => {
    let alive = true;
    const unsubs: Array<() => void> = [];
    const sub = (p: Promise<() => void>) =>
      void p.then((fn) => (alive ? unsubs.push(fn) : fn())).catch(() => {});
    sub(cloakIpc.onPearlStateUpdated(() => {
      if (alive) void loadAct.run();
    }));
    sub(cloakIpc.onPearlStream((ev) => {
      if (!alive || !ev.runId || ev.runId !== activeRunIdRef.current) return;
      if (ev.kind === "delta" && ev.delta) setPg((p) => ({ ...p, text: p.text + ev.delta }));
      if (ev.kind === "reasoning" && ev.delta) setPg((p) => ({ ...p, reasoning: p.reasoning + ev.delta }));
      if (ev.kind === "done" && ev.status) setPg((p) => ({ ...p, status: ev.status ?? p.status }));
    }));
    const onFocus = () => void loadAct.run();
    window.addEventListener("focus", onFocus);
    const timer = window.setInterval(() => {
      const today = new Date().toISOString().slice(0, 10);
      if (today !== utcDayRef.current) {
        utcDayRef.current = today;
        void loadAct.run();
      }
    }, 30_000);
    return () => {
      alive = false;
      cancelActiveRun();
      unsubs.forEach((fn) => fn());
      window.removeEventListener("focus", onFocus);
      window.clearInterval(timer);
    };
  }, [cancelActiveRun]);

  const profile = snap?.state.profile;
  const torRunning = Boolean(phase3Status?.torState === "running" || snap?.torRunning);
  const offline = Boolean(state.offlineSessionEnforced || snap?.offlineSessionEnforced);
  const allowed = !offline && state.securityProfile === "privateCloud";
  const ownerAuth = state.platform === "linux" ? "System Auth"
    : state.platform === "windows" ? "Windows Hello" : "Touch ID";
  const codingAgents = snap?.codingAgents?.length ? snap.codingAgents : FALLBACK_AGENTS;

  const busyAct = useAsyncAction(async (fn: () => Promise<void>) => {
    setError(null);
    await fn();
  });

  const refreshModelsAct = useAsyncAction(async () => {
    setError(null);
    setNotice(null);
    const myGen = ++refreshGenRef.current;
    const seq = ++snapshotSeqRef.current;
    const res = await cloakIpc.pearlAction<SnapshotDto>("refresh_models");
    if (myGen !== refreshGenRef.current || res.stale) return;
    if (seq === snapshotSeqRef.current) applySnapshot(res, false, false);
    const n = res.state.cachedCatalog?.models.length ?? 0;
    const msg = `Loaded ${n} live Pearl ${n === 1 ? "model" : "models"}${res.latencyMs ? ` in ${res.latencyMs} ms` : ""}.`;
    setNotice(msg);
    onAnnounce(msg);
  });

  const saveProfileAct = useAsyncAction(async (patch: Partial<ProfileDto>) => {
    if (!profile) return;
    setError(null);
    setNotice(null);
    const syncRes = patch.residency !== undefined || patch.customBaseUrl !== undefined;
    const syncLim = patch.dailySpendCapMicroUsd !== undefined || patch.sessionSpendCapMicroUsd !== undefined
      || patch.perRequestCapMicroUsd !== undefined || patch.maxConcurrency !== undefined;
    if (syncRes) {
      refreshGenRef.current += 1;
      cancelActiveRun("client_stopped", true);
    }
    const seq = ++snapshotSeqRef.current;
    const res = await cloakIpc.pearlAction<SnapshotDto>("save_profile", { patch });
    if (seq === snapshotSeqRef.current) applySnapshot(res, syncRes, syncLim);
    setNotice(`Saved Pearl policy (${RESIDENCY_META[res.state.profile.residency].label}).`);
  });

  const sendPromptAct = useAsyncAction(async () => {
    setError(null);
    setNotice(null);
    const runId = `pearl-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
    activeRunIdRef.current = runId;
    patchPg({ text: "", reasoning: "", tools: [], status: "streaming" });
    let res: TurnDto;
    try {
      res = await cloakIpc.pearlAction<TurnDto>("send_prompt", {
        runId, modelId: profile?.selectedModelId ?? undefined, systemPrompt: pg.sys, userPrompt: pg.prompt,
        outputMode: pg.mode, schemaText: pg.mode === "validatedJson" ? pg.schema : undefined, viaTor: Boolean(profile?.viaTor),
      });
    } catch (err) {
      if (activeRunIdRef.current === runId) {
        activeRunIdRef.current = null;
        patchPg({ status: "failed" });
      }
      throw err;
    }
    if (activeRunIdRef.current !== runId) return;
    activeRunIdRef.current = null;
    patchPg({
      text: res.text, reasoning: res.reasoning, tools: res.toolCalls ?? [], status: res.status,
      ...(res.validation ? { validation: res.validation } : {}),
    });
    if (res.error) setError(res.error);
    if (res.snapshot) applySnapshot(res.snapshot, false, false);
    if (res.status === "completed") {
      setNotice(`Completed via ${res.servedHost ?? "Pearl"}${res.privacyMaskedCount ? ` · ${res.privacyMaskedCount} masked` : ""}.`);
    }
  });

  const runSnap = (action: string, params: Record<string, unknown> | undefined, msgFn: (r: SnapshotDto) => string) =>
    void busyAct.run(async () => {
      setNotice(null);
      const seq = ++snapshotSeqRef.current;
      const res = await cloakIpc.pearlAction<SnapshotDto>(action, params);
      if (seq === snapshotSeqRef.current) applySnapshot(res, false, false);
      const msg = msgFn(res);
      setNotice(msg);
      onAnnounce(msg);
    });

  const saveKey = (nextKey: string | null) => void busyAct.run(async () => {
    setNotice(null);
    refreshGenRef.current += 1;
    cancelActiveRun("client_stopped", true);
    await cloakIpc.setProviderApiKey("pearl", nextKey);
    setKeyDraft("");
    const seq = ++snapshotSeqRef.current;
    const res = await cloakIpc.pearlAction<SnapshotDto>("load_state");
    if (seq === snapshotSeqRef.current) applySnapshot(res, false, false);
    const msg = nextKey ? "Saved Pearl API key in encrypted credential vault." : "Removed Pearl API key.";
    setNotice(msg);
    onAnnounce(msg);
  });

  const handleResidencyChange = (next: Residency) => {
    setError(null);
    setNotice(null);
    setResidencyDraft(next);
    if (next === "enterpriseCustom") {
      editingCustomRef.current = true;
      return;
    }
    editingCustomRef.current = false;
    void saveProfileAct.run({ residency: next }).catch((e) => setError(errText(e)));
  };

  const applyCustomResidency = () => {
    const trimmed = customUrlDraft.trim();
    if (!trimmed) {
      setError("Enter an explicit HTTPS base URL before saving Enterprise Custom residency.");
      return;
    }
    void saveProfileAct.run({ residency: "enterpriseCustom", customBaseUrl: trimmed }).catch((e) => setError(errText(e)));
  };

  const cancelCustomResidencyDraft = () => {
    editingCustomRef.current = false;
    setResidencyDraft(profile?.residency ?? "global");
    setCustomUrlDraft(profile?.customBaseUrl ?? "");
    setError(null);
  };

  const runPreview = () => void busyAct.run(async () => {
    const pGen = ++previewGenRef.current;
    const preview = await cloakIpc.pearlAction<PreviewDto>("preview_egress", {
      modelId: profile?.selectedModelId ?? undefined, systemPrompt: pg.sys, userPrompt: pg.prompt.trim() || "Preview prompt check",
    });
    if (pGen === previewGenRef.current) patchPg({ preview });
  });

  const runValidate = () => void busyAct.run(async () => {
    let parsedSchema: unknown;
    try {
      parsedSchema = JSON.parse(pg.schema);
    } catch {
      setError("JSON Schema must be valid JSON.");
      return;
    }
    patchPg({
      validation: await cloakIpc.pearlAction<ValidationResult>("validate_json", { candidate: pg.candidate, schema: parsedSchema }),
    });
  });

  const runGate = (name?: string, args?: string) => void busyAct.run(async () => {
    const gate = await cloakIpc.pearlAction<{
      toolName: string, canonicalArgsJson: string, riskTier: RiskTier, decision: { decision: string, reason?: string },
    }>("gate_tool_call", { name: name ?? pg.toolName, arguments: args ?? pg.toolArgs });
    const status: ToolStatus = gate.decision.decision === "autoAllowedReadOnly"
      ? "approved" : gate.decision.decision === "blocked" ? "blocked" : "pendingApproval";
    updateApprovals((prev) => [{
      id: `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
      toolName: gate.toolName, canonicalArgsJson: gate.canonicalArgsJson, riskTier: gate.riskTier,
      reason: gate.decision.reason ?? `Classified as ${RISK_LABELS[gate.riskTier]}.`, status,
    }, ...prev].slice(0, 50));
  });

  const approveTool = (item: ToolItem) => void busyAct.run(async () => {
    setNotice(null);
    await cloakIpc.pearlAction("approve_tool_call", { toolName: item.toolName, riskLabel: RISK_LABELS[item.riskTier] });
    const stillPending = approvalsRef.current.some((x) => x.id === item.id && x.status === "pendingApproval");
    if (!stillPending) return;
    updateApprovals((prev) =>
      prev.map((x) => (x.id === item.id && x.status === "pendingApproval" ? { ...x, status: "approved" } : x)),
    );
    setNotice(`Approved '${item.toolName}' after ${ownerAuth} verification.`);
  });

  const saveLimits = () => {
    const daily = parseUsdToMicro(limits.daily);
    const session = parseUsdToMicro(limits.session);
    const perReq = parseUsdToMicro(limits.perReq);
    if (daily === null || session === null || perReq === null) {
      setError("Enter valid non-negative USD limits (use 0 to disable).");
      return;
    }
    void saveProfileAct.run({
      dailySpendCapMicroUsd: daily, sessionSpendCapMicroUsd: session,
      perRequestCapMicroUsd: perReq, maxConcurrency: limits.conc,
    }).catch((e) => setError(errText(e)));
  };

  const exportReceiptsJson = () => {
    const list = snap?.state.recentReceipts ?? [];
    if (list.length === 0) return;
    const url = URL.createObjectURL(new Blob([JSON.stringify(list, null, 2)], { type: "application/json" }));
    const a = Object.assign(document.createElement("a"), { href: url, download: "cloak-pearl-receipts.json" });
    a.click();
    URL.revokeObjectURL(url);
    setNotice(`Exported ${list.length} redacted ${list.length === 1 ? "receipt" : "receipts"}.`);
  };

  const models = snap?.state.cachedCatalog?.models ?? [];
  const filteredModels = useMemo(() =>
    filterBy(models, queries.model, (m) => `${m.id} ${m.ownedBy ?? ""}`)
      .filter((m) => queries.cap === null || m.capabilities.includes(queries.cap)),
  [models, queries.model, queries.cap]);
  const filteredApprovals = useMemo(() =>
    filterBy(approvals, queries.approval, (it) =>
      `${it.toolName} ${it.reason} ${RISK_LABELS[it.riskTier]} ${it.canonicalArgsJson}`),
  [approvals, queries.approval]);
  const receipts = snap?.state.recentReceipts ?? [];
  const filteredReceipts = useMemo(() =>
    filterBy(receipts, queries.receipt, (r) => `${r.modelId} ${r.endpointHost} ${r.status} ${r.redactedSummary}`),
  [receipts, queries.receipt]);

  const activeRes = profile?.residency ?? "global";
  const activeEndpoint = activeRes === "enterpriseCustom"
    ? (profile?.customBaseUrl || "Not configured") : RESIDENCY_META[activeRes].endpoint;
  const activePosture = profile?.storePrompts ?? "unknownUserDeclared";
  const spent = snap?.spentTodayMicroUsd ?? 0;
  const sessionSpent = snap?.sessionEffectiveMicroUsd ?? snap?.sessionSpentMicroUsd ?? 0;
  const sessionCap = profile?.sessionSpendCapMicroUsd ?? 0;
  const inFlight = snap?.inFlightReservedMicroUsd ?? 0;
  const cap = profile?.dailySpendCapMicroUsd ?? 25_000_000;
  const progressPct = cap > 0 ? Math.min(100, Math.round((spent / cap) * 100)) : 0;
  const tel = snap?.telemetry;
  const activeErr = error || loadAct.error || busyAct.error || saveProfileAct.error
    || refreshModelsAct.error || sendPromptAct.error;
  const err401 = Boolean(activeErr && /\[pearl_unauthorized\]|401/i.test(activeErr));
  const err402 = Boolean(activeErr && /\[pearl_credit_exhausted\]|402/i.test(activeErr));
  const errRes = Boolean(activeErr && /\[pearl_residency_mismatch\]/i.test(activeErr));
  const rState = snap?.readiness?.state ?? (!allowed
    ? (offline ? "offline_blocked" : "profile_blocked")
    : !snap?.hasApiKey ? "api_key_missing" : models.length === 0 ? "catalog_empty" : "ready");
  const torBlocked = Boolean(profile?.viaTor) && !torRunning;
  const focusKeyInput = () => {
    setReplacingKey(true);
    setTimeout(() => keyInputRef.current?.focus(), 0);
  };
  const g = (title: string, body: string, actions?: ReactNode) => ({ title, body, actions });
  const guide = (() => {
    if (offline) return g("Strict Offline Session is active",
      "Pearl cloud requests paused. Local JSON validation, Privacy preview, and tool gate still work.",
      <Btn onClick={onOpenGeneral}>Preferences…</Btn>);
    if (state.securityProfile !== "privateCloud") return g("Pearl requires Cloud allowed",
      "Pearl uses a persistent account API key and is blocked under your current Security Profile.",
      <Btn onClick={onOpenGeneral}>Connections…</Btn>);
    if (!snap?.hasApiKey) return g("Connect your Pearl account",
      "1. Create an account & API key at platform.pearlresearch.ai (prepaid USD). 2. Paste your sk-prl-infapi-… key below.",
      <div className="flex flex-wrap gap-2">
        <OutsideLink href={DASHBOARD_URL} label="Get Pearl Key" name="Get Pearl key" />
        <Btn primary onClick={focusKeyInput}>Enter Key</Btn>
      </div>);
    if (err401) return g("Pearl rejected your API key (HTTP 401)",
      "Replace your saved key below or create a fresh API key at platform.pearlresearch.ai.",
      <div className="flex flex-wrap gap-2">
        <Btn primary onClick={focusKeyInput}>Replace Key</Btn>
        <OutsideLink href={DASHBOARD_URL} label="Pearl Keys" name="Pearl keys" />
      </div>);
    if (err402) return g("Pearl prepaid credits exhausted (HTTP 402)",
      "Top up USD credits at platform.pearlresearch.ai, then click Re-test /models.",
      <div className="flex flex-wrap gap-2">
        <OutsideLink href={DASHBOARD_URL} label="Top Up Credits" name="Top up Pearl" />
        <Btn primary disabled={refreshModelsAct.busy} onClick={() => void refreshModelsAct.run()}>Re-test /models</Btn>
      </div>);
    if (rState === "residency_invalid" || errRes) return g("Enterprise Custom URL needs a valid HTTPS endpoint",
      snap?.readiness?.nextStep ?? "Enter a valid public HTTPS URL below or switch back to Global.",
      <Btn primary disabled={saveProfileAct.busy} onClick={() => handleResidencyChange("global")}>Use Global</Btn>);
    if (torBlocked) return g("Tor is stopped",
      "Pearl pauses instead of switching to direct HTTPS silently.",
      <div className="flex flex-wrap gap-2">
        <Btn primary onClick={onStartTor}>Start Tor</Btn>
        <Btn disabled={saveProfileAct.busy} onClick={() => void saveProfileAct.run({ viaTor: false })}>Use Direct HTTPS</Btn>
      </div>);
    if (rState === "catalog_empty") return g("Load Pearl’s live model catalog",
      "Your key is saved. Fetch GET /models to list live models on your endpoint.",
      <Btn primary disabled={refreshModelsAct.busy} onClick={() => void refreshModelsAct.run()}>Refresh Models</Btn>);
    if (rState === "model_unselected" || rState === "model_not_in_catalog") return g(
      rState === "model_not_in_catalog" ? "Selected model is unavailable" : "Select a Pearl model below",
      snap?.readiness?.nextStep ?? "Choose an available model below (zero silent fallback).");
    if (rState === "spend_cap_reached") return g("Local daily spend cap reached",
      snap?.readiness?.nextStep ?? "Raise your local Daily Cap below or wait for UTC midnight.",
      <Btn onClick={() => dailyCapInputRef.current?.focus()}>Adjust Daily Cap</Btn>);
    return null;
  })();

  const statusPill = !allowed ? "Paused"
    : err401 ? "Auth error (401)" : err402 ? "Credit exhausted (402)"
      : snap?.hasApiKey ? (models.length > 0 ? `${models.length} models` : "Key saved") : "Not configured";
  const setLim = (key: keyof typeof limits) => (val: string) => {
    editingLimitsRef.current = true;
    setLimits((prev) => ({
      ...prev, [key]: key === "conc" ? Math.max(1, Math.min(16, Number(val) || 1)) : val,
    }));
  };
  const setQ = <K extends keyof typeof queries>(key: K) => (val: (typeof queries)[K]) =>
    setQueries((prev) => ({ ...prev, [key]: val }));
  const refreshBtnDisabled = !snap?.hasApiKey || !allowed || refreshModelsAct.busy || torBlocked;

  return (
    <div className="space-y-4 select-text">
      <SectionCard
        title={<span className="inline-flex items-center gap-2"><IntegrationLogo id="pearl" className="h-4 w-4 shrink-0" /><span>Pearl Inference Platform</span></span>}
        subtitle={`${POSTURE_META[activePosture].honesty} · Endpoint: ${activeEndpoint}`}
        actions={
          <div className="flex flex-wrap items-center gap-2">
            <StatusPill tone={err401 || err402 ? "red" : snap?.hasApiKey && allowed && models.length > 0 ? "green" : "neutral"}>
              {statusPill}
            </StatusPill>
            <OutsideLink href={DASHBOARD_URL} label="Top Up Credits" name="Open Pearl dashboard" />
            <Btn primary disabled={refreshBtnDisabled} onClick={() => void refreshModelsAct.run()}>
              <RefreshCw aria-hidden="true" className={`h-3.5 w-3.5 ${refreshModelsAct.busy ? "animate-spin" : ""}`} />
              {refreshModelsAct.busy ? "Refreshing…" : "Refresh Models"}
            </Btn>
          </div>
        }
      >
        <MetricStrip items={[
          {
            label: "Residency & Transport", value: RESIDENCY_META[activeRes].label, tone: profile?.viaTor ? "ok" : "info",
            sub: `${profile?.viaTor ? "Tor · TLS 1.3" : "Direct HTTPS · TLS 1.3"} · `
              + `${tel?.verifiedReceiptCount ?? 0}/${tel?.totalReceiptCount ?? 0} verified`,
          },
          {
            label: "Latency & Cache", value: tel?.avgLatencyMs ? `${tel.avgLatencyMs} ms avg` : "No turns yet", mono: true,
            sub: tel?.cacheHitPct != null
              ? `${tel.cacheHitPct}% cache hit (${tel.cachedTokensSaved} tok)` : "Prefix-stable cache ready",
          },
          {
            label: "Today / Session", value: `${formatMicroUsd(spent)} · ${formatMicroUsd(sessionSpent)}`, mono: true,
            sub: cap === 0 ? "No local cap" : `Daily cap ${formatMicroUsd(cap)}`,
          },
          {
            label: "vs Local AI ($0.00)", value: `${tel?.totalPrivacyMasked ?? 0} masked`, tone: "ok",
            sub: "Privacy Shield + Local AI $0.00 baseline",
          },
        ]} />
        {guide && <AlertBanner tone="warn" title={guide.title} actions={guide.actions}>{guide.body}</AlertBanner>}
        {snap?.state.quarantinedCorruptPath && (
          <AlertBanner tone="warn" title="Corrupt Pearl state file quarantined">
            Preserved at <code className="font-mono-cloak">{snap.state.quarantinedCorruptPath}</code>.
          </AlertBanner>
        )}
        {activeErr && (
          <p role="alert" className="flex items-start gap-1.5 text-[12px] text-warn">
            <AlertTriangle aria-hidden="true" className="mt-0.5 h-3.5 w-3.5 shrink-0" /><span>{activeErr}</span>
          </p>
        )}
        {notice && !activeErr && (
          <p role="status" className="flex items-start gap-1.5 text-[12px] text-ok">
            <CheckCircle2 aria-hidden="true" className="mt-0.5 h-3.5 w-3.5 shrink-0" /><span>{notice}</span>
          </p>
        )}
        <div className="grid gap-3 md:grid-cols-2">
          <SubtlePanel className="space-y-2.5">
            <div className="flex items-center justify-between gap-2">
              <span className="inline-flex items-center gap-1.5 text-[12.5px] font-semibold">
                <KeyRound aria-hidden="true" className="h-3.5 w-3.5" />Pearl API Key
              </span>
              <span className="text-[11.5px] text-sec">{snap?.hasApiKey ? "Saved in vault" : "Not saved"}</span>
            </div>
            {snap?.hasApiKey && !replacingKey && keyDraft === "" ? (
              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button" onClick={() => void refreshModelsAct.run()} className="cloak-btn-secondary"
                  disabled={!allowed || refreshModelsAct.busy || (Boolean(profile?.viaTor) && !torRunning)}>Test /models</button>
                <Btn disabled={busyAct.busy} onClick={focusKeyInput}>Replace</Btn>
                <Btn warn disabled={busyAct.busy} onClick={() => saveKey(null)}>Remove Key</Btn>
              </div>
            ) : (
              <div className="flex flex-wrap items-center gap-2">
                <input
                  ref={keyInputRef} type="password" aria-label="Pearl API key" value={keyDraft}
                  onChange={(e) => setKeyDraft(e.target.value)} placeholder="sk-prl-infapi-…"
                  className="cloak-input min-w-[160px] flex-1 font-mono-cloak text-[12px]"
                />
                <Btn primary disabled={busyAct.busy || keyDraft.trim() === ""} onClick={() => {
                  setReplacingKey(false);
                  saveKey(keyDraft.trim());
                }}>Save Key</Btn>
                {replacingKey && (
                  <Btn onClick={() => {
                    setReplacingKey(false);
                    setKeyDraft("");
                  }}>Cancel</Btn>
                )}
              </div>
            )}
            <p className="text-[11.5px] text-muted">Prepaid USD credits via Stripe at platform.pearlresearch.ai (HTTP 402 stop).</p>
          </SubtlePanel>

          <SubtlePanel className="space-y-2.5">
            <div className="grid gap-2 sm:grid-cols-2">
              <SelectField
                label="Residency Endpoint" value={residencyDraft} onChange={handleResidencyChange}
                options={(Object.keys(RESIDENCY_META) as Residency[]).map((k) => [k, RESIDENCY_META[k].label])}
              />
              <SelectField
                label="Store Prompts Posture" value={activePosture}
                onChange={(storePrompts) => void saveProfileAct.run({ storePrompts })}
                options={(Object.keys(POSTURE_META) as StorePrompts[]).map((k) => [k, POSTURE_META[k].picker])}
              />
            </div>
            {residencyDraft === "enterpriseCustom" && (
              <div className="space-y-1.5">
                <div className="flex flex-wrap items-center gap-2">
                  <input
                    type="url" aria-label="Enterprise Custom HTTPS Base URL" value={customUrlDraft}
                    onChange={(e) => {
                      editingCustomRef.current = true;
                      setCustomUrlDraft(e.target.value);
                    }}
                    placeholder="https://inference.example.com/v1"
                    className="cloak-input min-w-[180px] flex-1 font-mono-cloak text-[12px]"
                  />
                  <Btn primary disabled={saveProfileAct.busy} onClick={applyCustomResidency}>Save Custom URL</Btn>
                  {(activeRes !== "enterpriseCustom" || customUrlDraft.trim() !== (profile?.customBaseUrl ?? "")) && (
                    <Btn disabled={saveProfileAct.busy} onClick={cancelCustomResidencyDraft}>Cancel</Btn>
                  )}
                </div>
                {activeRes !== "enterpriseCustom" && (
                  <p className="text-[11px] text-muted">Active endpoint remains {RESIDENCY_META[activeRes].label} until saved.</p>
                )}
              </div>
            )}
            <ToggleRow
              title="Route Pearl requests through Tor (blocks requests if Tor is stopped)"
              checked={Boolean(profile?.viaTor)} onChange={(viaTor) => void saveProfileAct.run({ viaTor })}
            />
          </SubtlePanel>
        </div>
      </SectionCard>

      <SectionCard
        title="Dynamic Model Catalog (GET /models)"
        subtitle={snap?.state.cachedCatalog
          ? `Origin: ${snap.state.cachedCatalog.endpointOrigin} · Updated ${formatDateTime(snap.state.cachedCatalog.fetchedAt)}`
          : "Zero hardcoded models — save a key and refresh live models."}
      >
        <PillBar options={CAP_FILTERS} value={queries.cap} onChange={setQ("cap")} ariaLabel="Filter models by capability" />
        <FilterList
          total={models.length} filtered={filteredModels} query={queries.model} onQuery={setQ("model")}
          placeholder="Filter live /models catalog…" ariaLabel="Filter Pearl models"
          emptyText="No models cached yet. Save a Pearl API key and select Refresh Models."
          noMatchText={queries.cap !== null ? "No models match the active filters." : `No models match “${queries.model.trim()}”.`}
          clearLabel="Clear filters" alwaysSearch
          onClear={() => setQueries((p) => ({ ...p, model: "", cap: null }))}
          renderItem={(m) => {
            const sel = profile?.selectedModelId === m.id;
            const meta = [
              fmtPrice(m.inputUsdPerMtok, m.outputUsdPerMtok), fmtCtx(m.contextWindow), m.quantization, ...m.capabilities,
            ].filter(Boolean).join(" · ");
            return (
              <SubtlePanel
                key={m.id}
                className={`flex flex-wrap items-center justify-between gap-2 [content-visibility:auto] ${
                  sel ? "border-[var(--accent)]" : ""
                }`}
              >
                <div className="min-w-0 flex-1 space-y-0.5">
                  <div className="truncate font-mono-cloak text-[12.5px] font-semibold" title={m.id}>{m.id}</div>
                  <div className="text-[11.5px] text-sec tabular-nums [overflow-wrap:anywhere]">{meta}</div>
                </div>
                <Btn primary={sel} disabled={sel || saveProfileAct.busy} onClick={() => void saveProfileAct.run({ selectedModelId: m.id })}>
                  {sel ? "Selected" : "Select"}
                </Btn>
              </SubtlePanel>
            );
          }}
        />
      </SectionCard>

      <SectionCard
        title="Live Streaming Playground, Privacy Preview & Local Schema Validator"
        subtitle={`Model: ${profile?.selectedModelId ?? "Select a model above"} · Local Privacy Shield & offline JSON Schema ($0)`}
      >
        <PillBar options={OUTPUT_MODES} value={pg.mode} onChange={(mode) => patchPg({ mode })} ariaLabel="Output mode" />
        <div className="grid gap-2.5 md:grid-cols-2">
          <Field label="System Prompt (prefix-cached)" ariaLabel="System Prompt" value={pg.sys} onChange={(sys) => patchPg({ sys })} />
          <Field
            label="Prompt" ariaLabel="Pearl Prompt" value={pg.prompt} onChange={(prompt) => patchPg({ prompt })}
            placeholder="Ask Pearl — secrets blocked and PII masked locally first…"
          />
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Btn disabled={busyAct.busy} onClick={runPreview}>
            <Eye aria-hidden="true" className="h-3.5 w-3.5" />Preview Redaction &amp; Cost ($0)
          </Btn>
          {sendPromptAct.busy ? (
            <Btn warn onClick={() => void cloakIpc.pearlAction("cancel_prompt").catch(() => {})}>
              <Square aria-hidden="true" className="h-3.5 w-3.5" />Stop
            </Btn>
          ) : (
            <Btn
              primary disabled={!allowed || !snap?.hasApiKey || !profile?.selectedModelId || pg.prompt.trim() === "" || torBlocked}
              onClick={() => void sendPromptAct.run()}
            >
              <Play aria-hidden="true" className="h-3.5 w-3.5" />Send via Pearl
            </Btn>
          )}
          {pg.status && (
            <StatusPill tone={pg.status === "completed" ? "green" : pg.status === "failed" ? "red" : "neutral"}>
              {pg.status}
            </StatusPill>
          )}
        </div>
        {pg.preview && (
          <SubtlePanel className="space-y-1.5 text-[12px]">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className={pg.preview.allowed ? "font-semibold text-ok" : "font-semibold text-warn"}>
                {pg.preview.allowed
                  ? `Ready · ${pg.preview.maskedPiiCount} PII masked locally`
                  : `Blocked secrets: ${pg.preview.blockedSecrets.join(", ")}`}
              </span>
              <span className="font-mono-cloak text-[11.5px] text-sec">
                {pg.preview.residencyHost} · {pg.preview.transportLabel} · Est.{" "}
                {pg.preview.estimatedMicroUsd != null ? formatMicroUsd(pg.preview.estimatedMicroUsd) : "—"} (Local AI $0.00)
                {pg.preview.estimatedCachedSavingsPct ? ` · ${pg.preview.estimatedCachedSavingsPct}% cache` : ""}
              </span>
            </div>
            <pre className="max-h-24 overflow-auto rounded bg-card p-2 font-mono-cloak text-[11px]">{pg.preview.previewPrompt}</pre>
          </SubtlePanel>
        )}
        {(pg.text || pg.reasoning) && (
          <SubtlePanel className="space-y-2">
            {pg.reasoning && (
              <details className="text-[11.5px] text-sec">
                <summary className="cursor-pointer font-medium">Reasoning trace</summary>
                <pre className="mt-1 max-h-32 overflow-auto whitespace-pre-wrap rounded bg-card p-2 font-mono-cloak text-[11px]">
                  {pg.reasoning}
                </pre>
              </details>
            )}
            <pre className="max-h-60 overflow-auto whitespace-pre-wrap font-mono-cloak text-[12px]">{pg.text || "Streaming…"}</pre>
            {pg.tools.length > 0 && (
              <div className="flex flex-wrap gap-2 pt-1">
                {pg.tools.map((tc, i) => (
                  <Btn key={`${tc.name}-${i}`} onClick={() => {
                    setUiFlags((f) => ({ ...f, toolsOpen: true }));
                    runGate(tc.name, tc.arguments);
                  }}>Gate tool call: {tc.name}</Btn>
                ))}
              </div>
            )}
          </SubtlePanel>
        )}
        <div className="grid gap-3 border-t border-hairline pt-3 md:grid-cols-2">
          <Field
            label="Local JSON Candidate ($0 offline)" ariaLabel="JSON Candidate"
            value={pg.candidate} onChange={(candidate) => patchPg({ candidate })} rows={3} mono
          />
          <Field
            label="JSON Schema (Validated by Cloak)" ariaLabel="JSON Schema"
            value={pg.schema} onChange={(schema) => patchPg({ schema })} rows={3} mono
          />
        </div>
        <div className="flex flex-wrap items-center gap-2.5">
          <Btn disabled={busyAct.busy} onClick={runValidate}>
            <ShieldCheck aria-hidden="true" className="h-3.5 w-3.5" />Validate JSON Locally
          </Btn>
          {pg.validation && (
            <StatusPill tone={pg.validation.valid ? "green" : "red"}>
              {pg.validation.valid
                ? `Valid · Validated by ${pg.validation.validatedBy}`
                : `Invalid (${pg.validation.errors.length}) · Validated by ${pg.validation.validatedBy}`}
            </StatusPill>
          )}
        </div>
        {pg.validation && pg.validation.errors.length > 0 && (
          <ul className="space-y-1 font-mono-cloak text-[11.5px] text-warn">
            {pg.validation.errors.slice(0, 6).map((err, i) => (
              <li key={i}>{typeof err === "string" ? err : `${err.path ?? "$"}: ${err.message ?? ""}`}</li>
            ))}
          </ul>
        )}
      </SectionCard>

      <Disclosure
        title="Safe Tool-Call Gate & Approval Queue"
        subtitle={`${approvals.length} queued · Mutating & high-risk calls require ${ownerAuth}`}
        open={uiFlags.toolsOpen} onToggle={() => setUiFlags((f) => ({ ...f, toolsOpen: !f.toolsOpen }))}
      >
        <div className="space-y-3 pt-2">
          <div className="flex flex-wrap items-center gap-2">
            <input
              aria-label="Tool name" value={pg.toolName} onChange={(e) => patchPg({ toolName: e.target.value })}
              placeholder="Tool name" className="cloak-input w-[150px] font-mono-cloak text-[12px]"
            />
            <input
              aria-label="JSON tool arguments" value={pg.toolArgs} onChange={(e) => patchPg({ toolArgs: e.target.value })}
              placeholder="JSON arguments" className="cloak-input min-w-[180px] flex-1 font-mono-cloak text-[12px]"
            />
            <Btn disabled={busyAct.busy} onClick={() => runGate()}>Check Gate</Btn>
          </div>
          <FilterList
            total={approvals.length} filtered={filteredApprovals} query={queries.approval} onQuery={setQ("approval")}
            placeholder="Filter queued approvals…" ariaLabel="Filter tool approvals"
            emptyText={`Read-only auto-allows; secret-bearing blocks; mutating requires ${ownerAuth}.`}
            noMatchText={`No tool approvals match “${queries.approval.trim()}”.`} clearLabel="Clear filter"
            onClear={() => setQ("approval")("")}
            renderItem={(item) => (
              <SubtlePanel key={item.id} className="space-y-1.5 [content-visibility:auto]">
                <div className="flex flex-wrap items-center justify-between gap-2 text-[12px]">
                  <span className="font-mono-cloak font-semibold">{item.toolName}</span>
                  <span className="text-sec">
                    {RISK_LABELS[item.riskTier]} · {item.status === "pendingApproval" ? "Needs approval" : item.status}
                  </span>
                </div>
                <p className="text-[12px] text-sec">{item.reason}</p>
                <pre className="max-h-24 overflow-auto rounded-[6px] bg-card p-2 font-mono-cloak text-[11px]">{item.canonicalArgsJson}</pre>
                {item.status === "pendingApproval" && (
                  <div className="flex flex-wrap gap-2">
                    <Btn primary disabled={busyAct.busy} onClick={() => approveTool(item)}>
                      <Lock aria-hidden="true" className="h-3.5 w-3.5" />Approve ({ownerAuth})
                    </Btn>
                    <Btn onClick={() => updateApprovals((p) => p.map((x) => (x.id === item.id ? { ...x, status: "denied" } : x)))}>
                      Deny
                    </Btn>
                  </div>
                )}
              </SubtlePanel>
            )}
          />
        </div>
      </Disclosure>

      <Disclosure
        title="1-Click Coding Agent Localhost Wiring (8 Flagship Agents)"
        subtitle={`Agents route to ${snap?.doorAddress ?? "http://127.0.0.1:8742/v1"} with isolated cloak-… passes`}
        open={uiFlags.agentsOpen} onToggle={() => setUiFlags((f) => ({ ...f, agentsOpen: !f.agentsOpen }))}
      >
        <div className="space-y-2 pt-2">
          {codingAgents.map((agent) => {
            const wired = Boolean(snap?.wiredAgents.includes(agent.id));
            const installed = Boolean(snap?.detectedAgents?.includes(agent.id));
            return (
              <SubtlePanel key={agent.id} className="flex flex-wrap items-center justify-between gap-2">
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2 text-[13px] font-medium">
                    <Sparkles aria-hidden="true" className="h-3.5 w-3.5 text-sec" />
                    <span>{agent.label}</span>
                    {installed && <span className="text-[11px] text-sec">Installed</span>}
                    {wired && <span className="text-[11.5px] font-medium text-ok">Wired</span>}
                  </div>
                  <p className="text-[12px] text-sec">{agent.detail}</p>
                </div>
                <Btn
                  primary={!wired} disabled={busyAct.busy}
                  onClick={() => runSnap(wired ? "unwire_agent" : "wire_agent", { toolId: agent.id }, (r) =>
                    wired ? `Disconnected ${agent.label}.` : `Wired ${agent.label} to ${r.doorAddress}.`)}
                >{wired ? "Disconnect" : "Connect via Cloak"}</Btn>
              </SubtlePanel>
            );
          })}
          <p className="text-[11.5px] text-muted">Your Pearl API key never leaves Cloak&apos;s encrypted credential store.</p>
        </div>
      </Disclosure>

      <SectionCard
        title="Spend Guardrails & Verified Audit Receipts"
        subtitle="Local caps are advisory; Pearl enforces prepaid USD credits authoritatively (HTTP 402)."
      >
        <div className="space-y-2">
          <div className="flex flex-wrap items-center justify-between gap-2 text-[12.5px]">
            <span className="font-medium">Estimated Today / Session</span>
            <span className="font-mono-cloak tabular-nums">
              {cap === 0 ? `${formatMicroUsd(spent)} spent today · No local cap` : `${formatMicroUsd(spent)} / ${formatMicroUsd(cap)}`}
              {inFlight > 0 ? ` (incl. ${formatMicroUsd(inFlight)} in-flight)` : ""}
              {` · Session ${formatMicroUsd(sessionSpent)}${sessionCap > 0 ? ` / ${formatMicroUsd(sessionCap)}` : ""}`}
            </span>
          </div>
          {cap > 0 && (
            <div
              className="h-2 w-full overflow-hidden rounded-full bg-subtle" role="progressbar"
              aria-valuenow={progressPct} aria-valuemin={0} aria-valuemax={100} aria-label="Estimated daily Pearl spend"
            >
              <div
                className={`h-full transition-all ${progressPct >= 80 ? "bg-warn" : "bg-[var(--accent)]"}`}
                style={{ width: `${progressPct}%` }}
              />
            </div>
          )}
        </div>
        <div className="flex flex-wrap items-end gap-2.5">
          <CapField label="Daily Cap ($)" ariaLabel="Daily spend cap in USD" value={limits.daily}
            inputRef={dailyCapInputRef} onChange={setLim("daily")} />
          <CapField label="Session Cap ($)" ariaLabel="Session spend cap in USD" value={limits.session} onChange={setLim("session")} />
          <CapField label="Per-Req ($)" ariaLabel="Per-request spend cap in USD" value={limits.perReq} onChange={setLim("perReq")} />
          <CapField label="Concurrency" ariaLabel="Max concurrent Pearl requests" type="number" width="w-[72px]"
            value={limits.conc} onChange={setLim("conc")} />
          <Btn disabled={saveProfileAct.busy} onClick={saveLimits}>Save Limits</Btn>
          <Btn
            disabled={busyAct.busy || sessionSpent === 0}
            onClick={() => runSnap("reset_session_spend", undefined, () => "Reset Pearl session spend to $0.00.")}
          >
            <RotateCcw aria-hidden="true" className="h-3.5 w-3.5" />Reset Session
          </Btn>
          <div className="ms-auto flex flex-wrap gap-2">
            <Btn disabled={receipts.length === 0} onClick={exportReceiptsJson}>
              <Download aria-hidden="true" className="h-3.5 w-3.5" />Export Redacted JSON
            </Btn>
            {uiFlags.confirmClear && receipts.length > 0 ? (
              <>
                <Btn primary disabled={busyAct.busy} onClick={() => {
                  setUiFlags((f) => ({ ...f, confirmClear: false }));
                  runSnap("clear_receipts", undefined, (r) => `Cleared ${r.removedCount ?? 0} receipts (daily spend preserved).`);
                }}>Confirm Clear</Btn>
                <Btn disabled={busyAct.busy} onClick={() => setUiFlags((f) => ({ ...f, confirmClear: false }))}>Cancel</Btn>
              </>
            ) : (
              <Btn warn disabled={receipts.length === 0 || busyAct.busy}
                onClick={() => setUiFlags((f) => ({ ...f, confirmClear: true }))}>
                <Trash2 aria-hidden="true" className="h-3.5 w-3.5" />Clear Receipts
              </Btn>
            )}
          </div>
        </div>
        <FilterList
          total={receipts.length} filtered={filteredReceipts} query={queries.receipt} onQuery={setQ("receipt")}
          placeholder="Filter receipts by model, host, or status…" ariaLabel="Filter Pearl receipts"
          emptyText="No Pearl receipts recorded yet." noMatchText={`No receipts match “${queries.receipt.trim()}”.`}
          clearLabel="Clear filter" onClear={() => setQ("receipt")("")}
          renderItem={(r) => {
            const ver = snap?.receiptVerifications?.[r.id];
            const verified = ver?.residencyVerified ?? false;
            const transport = ver?.transportLabel ?? (r.viaTor ? "Tor · TLS 1.3" : "Direct HTTPS · TLS 1.3");
            const est = r.estimatedMicroUsd != null ? formatMicroUsd(r.estimatedMicroUsd) : "—";
            return (
              <SubtlePanel key={r.id} className="space-y-1 [content-visibility:auto]">
                <div className="flex flex-wrap items-center justify-between gap-2 text-[12px]">
                  <span className="truncate font-mono-cloak font-medium" title={r.modelId}>{r.modelId}</span>
                  <span className="font-mono-cloak tabular-nums">{est}</span>
                </div>
                <div className="flex flex-wrap items-center gap-2 text-[11.5px] text-sec">
                  <span>{r.clientStopped ? "Client stopped" : r.partialStream ? "Partial stream" : r.status}</span>
                  <span className={verified ? "font-medium text-ok" : "font-medium text-warn"}>
                    {verified ? "Verified" : "Host mismatch"} · {transport}
                  </span>
                  <span className="font-mono-cloak">{r.endpointHost}</span>
                  {r.latencyMs ? <span className="tabular-nums">{r.latencyMs} ms</span> : null}
                  {r.privacyMaskedCount ? <span>{r.privacyMaskedCount} masked</span> : null}
                  <span>{formatDateTime(r.timestamp)}</span>
                </div>
                <p className="text-[11.5px] text-muted">{r.redactedSummary}</p>
              </SubtlePanel>
            );
          }}
        />
      </SectionCard>
    </div>
  );
}
