import { useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import { CheckCircle2, Lock, ShieldCheck } from "lucide-react";
import type {
  OrbioGatewayModelDto, OrbioInfraToolSpecDto, OrbioPrivateModelDto, OrbioPrivateTextResultDto,
  OrbioSuiteStatusDto, OrbioToolSpecDto, OrbioVerificationReceiptDto, SecurityProfile,
} from "../types/cloak";
import { cloakIpc, plural } from "../lib/ipc";
import { errText, formatInt } from "../lib/format";
import { useKeyedAsync } from "../lib/hooks";
import { ConfirmModal, Modal, SegmentedControl, StatusPill } from "./Controls";
import { OutsideLink } from "./Feedback";
import { CloudProviderLogo } from "./ProviderLogos";
import { AlertBanner, FilterableList, ItemRow, KvList, PaginatedList, RefreshButton, SectionCard, StatusNote, SubtlePanel, TechDetailsDisclosure, TechnicalErrorBanner, ToggleRow } from "./primitives";
import { InlineTorBanner } from "./NetworkTrafficSigil";

type OrbioSubTab = "incognito" | "gateway" | "tools" | "infra";
type ServingProvider = "phala" | "near" | "orbio-private";
type RunOrbio = <R>(label: string, action: string, params?: Record<string, unknown>) => Promise<R | null>;

const PAGE_STEP = 20, MAX_PROMPT_CHARS = 32_000;
const SERVING_PROVIDERS = [
  { id: "phala", label: "Phala · Attested Gateway", defaultModel: "deepseek/deepseek-v3.2", note: "Gateway verification and signed receipt checked locally. Key custody is not independently verified." },
  { id: "near", label: "NEAR · Model Enclave", defaultModel: "deepseek-ai/DeepSeek-V4.1-Flash-1017", note: "Model server hardware verification checked locally. Key custody is not independently verified." },
  { id: "orbio-private", label: "Orbio-Private · Pinned Enclave", defaultModel: "orbio/deepseek-v4.1-flash-uncensored", note: "Orbio-operated enclave with pinned software checks. Key custody is not independently verified." },
] as const;
const PERMISSION_UPGRADES = [["tools", "+ Tools", ["tools"]], ["social", "+ Social", ["tools", "social"]], ["infra", "+ Infra", ["tools", "infra"]]] as const;
const INFRA_ACKS = [["expiry", "I accept funded workspaces may be deleted upon expiry."], ["nonAbortable", "I accept local cancel does not stop remote resources."]] as const;
const CATALOG_SPECS = {
  tools: {
    intro: "External tools run outside encrypted servers. Publishing tools require social permission and your explicit confirmation.",
    defaultName: "web.search", defaultArgs: '{"query": ""}', placeholder: "Tool name", filter: "Filter hosted tools…",
    loadLabel: "Load Tools", loadBusy: "Loading hosted tools…", listAction: "list_tools", callAction: "call_tool", runLabel: "Run Tool", jsonErr: "Tool arguments must be valid JSON.",
  },
  infra: {
    intro: "Manage E2B sandboxes, Vercel deploys, Fly.io servers, Supabase DBs, and AgentMail inboxes. Paid changes save a safety key before sending so they are never retried accidentally.",
    defaultName: "infra.status", defaultArgs: "{}", placeholder: "Infra tool", filter: "Filter infra operations…",
    loadLabel: "Load Infra", loadBusy: "Loading infra tools…", listAction: "list_infra_tools", callAction: "call_infra", runLabel: "Run Action", jsonErr: "Infra arguments must be valid JSON.",
  },
} as const;

const USD_FMT = new Intl.NumberFormat(undefined, { style: "currency", currency: "USD" });
const formatBalanceUsd = (val: number | null | undefined) => val == null ? "Checking…" : Number.isFinite(val) ? USD_FMT.format(val) : "Unavailable";

function OrbioCatalogRunner<T extends { name: string; description: string }>({
  mode, items, onLoaded, runAction, onError, loadDisabled, runDisabled, extraParams,
  renderBadge, runDisabledFor, runTitleFor, footerLeft, children,
}: {
  mode: keyof typeof CATALOG_SPECS; items: readonly T[]; onLoaded: (next: T[]) => void; runAction: RunOrbio;
  onError: (msg: string) => void; loadDisabled: boolean; runDisabled: boolean; extraParams: Record<string, unknown>;
  renderBadge: (item: T) => ReactNode; runDisabledFor?: (sel: T | undefined) => boolean;
  runTitleFor?: (sel: T | undefined) => string | undefined; footerLeft?: ReactNode; children?: ReactNode;
}) {
  const spec = CATALOG_SPECS[mode];
  const [name, setName] = useState<string>(spec.defaultName), [args, setArgs] = useState<string>(spec.defaultArgs), [output, setOutput] = useState<string | null>(null);
  const selected = useMemo(() => items.find((t) => t.name === name), [items, name]);

  const handleRun = () => {
    let parsed: unknown;
    try { parsed = JSON.parse(args); } catch { onError(spec.jsonErr); return; }
    void runAction<{ result: unknown; chargeNotice?: string | null }>(`Running ${name}…`, spec.callAction, { toolName: name, arguments: parsed, ...extraParams }).then((res) => {
      if (!res) return;
      const body = JSON.stringify(res.result, null, 2);
      setOutput(res.chargeNotice ? `${body}\n\n[${res.chargeNotice}]` : body);
    });
  };

  return (
    <div className="space-y-3 text-[12px]">
      <p className="text-sec [overflow-wrap:anywhere]">{spec.intro}</p>
      <div className="flex flex-wrap gap-2">
        <input value={name} onChange={(e) => setName(e.target.value)} className="cloak-input min-w-0 flex-1 font-mono-cloak" placeholder={spec.placeholder} />
        <button type="button" disabled={loadDisabled} className="cloak-btn-secondary shrink-0" onClick={() => void runAction<T[]>(spec.loadBusy, spec.listAction).then((next) => { if (next) onLoaded(next); })}>{spec.loadLabel}</button>
      </div>
      {items.length > 0 && (
        <div className="space-y-2">
          <FilterableList items={items} step={PAGE_STEP} placeholder={spec.filter} listClassName="max-h-40 overflow-y-auto space-y-1" match={(t, q) => t.name.toLowerCase().includes(q) || t.description.toLowerCase().includes(q)} renderItem={(t) => (
            <button key={t.name} type="button" onClick={() => setName(t.name)} className={`flex w-full items-center justify-between gap-2 rounded border px-2.5 py-1.5 text-start text-[11.5px] cursor-pointer ${name === t.name ? "border-strong bg-hover font-medium" : "border-hairline bg-card"}`}>
              <span title={t.name} className="min-w-0 flex-1 truncate font-mono-cloak">{t.name}</span>{renderBadge(t)}
            </button>
          )} />
          {selected?.description && <p className="text-[11.5px] text-sec [overflow-wrap:anywhere]">{selected.description}</p>}
        </div>
      )}
      <textarea rows={3} value={args} onChange={(e) => setArgs(e.target.value)} className="cloak-input w-full font-mono-cloak text-[11.5px]" />
      {children}
      <div className={`flex flex-wrap items-center gap-2 ${footerLeft ? "justify-between" : "justify-end"}`}>
        {footerLeft}
        <button type="button" disabled={runDisabled || Boolean(runDisabledFor?.(selected))} title={runTitleFor?.(selected)} className="cloak-btn-primary shrink-0" onClick={handleRun}>{spec.runLabel}</button>
      </div>
      {output && <pre className="max-h-40 overflow-auto rounded border border-hairline bg-card p-2.5 text-[11px] font-mono-cloak whitespace-pre-wrap [overflow-wrap:anywhere] select-text">{output}</pre>}
    </div>
  );
}

export function OrbioSection({ profile, orbioTor = false, torRunning = false, torBusy = false, onToggleOrbioTor, onStartTor, onAnnounce }: {
  profile: SecurityProfile; orbioTor?: boolean; torRunning?: boolean; torBusy?: boolean;
  onToggleOrbioTor?: (next: boolean) => void; onStartTor?: () => void; onAnnounce: (msg: string) => void;
}) {
  const [tab, setTab] = useState<OrbioSubTab>("incognito"), [suite, setSuite] = useState<OrbioSuiteStatusDto | null>(null);
  const [priv, setPriv] = useState({ provider: "phala" as ServingProvider, model: "deepseek/deepseek-v3.2", prompt: "", maxTokens: "1024" });
  const [catalogs, setCatalogs] = useState<{ priv: OrbioPrivateModelDto[]; gw: OrbioGatewayModelDto[]; tools: OrbioToolSpecDto[]; infra: OrbioInfraToolSpecDto[] }>({ priv: [], gw: [], tools: [], infra: [] });
  const [lastResult, setLastResult] = useState<OrbioPrivateTextResultDto | null>(null), [inspectReceipt, setInspectReceipt] = useState<OrbioVerificationReceiptDto | null>(null);
  const [toolPublishConfirmed, setToolPublishConfirmed] = useState(false), [infraAck, setInfraAck] = useState({ expiry: false, nonAbortable: false });
  const [disconnect, setDisconnect] = useState({ open: false, revoke: false });
  const act = useKeyedAsync(), { busyKey: busy, error, setError } = act;

  const refresh = useCallback(async () => {
    try {
      const st = await cloakIpc.orbioAction<OrbioSuiteStatusDto & { lastOauthError?: string }>("status");
      setSuite(st);
      if (st.lastOauthError) setError(st.lastOauthError);
    } catch (e) { setError(errText(e)); }
  }, [setError]);
  useEffect(() => { void refresh(); }, [refresh, profile]);

  const runAction: RunOrbio = (label, action, params) =>
    act.run(label, async () => { try { return await cloakIpc.orbioAction(action, params); } finally { await refresh(); } }).then((r) => (r ?? null) as never);

  const conn = suite?.connection, connected = conn?.state === "connected", uncertain = conn?.state === "refreshUncertain", revoked = conn?.state === "revoked", torBlocked = orbioTor && !torRunning;
  const grantedScopes = conn?.grantedScopes ?? [], providerMeta = SERVING_PROVIDERS.find((p) => p.id === priv.provider) ?? SERVING_PROVIDERS[0];
  const providerPrivateModels = useMemo(() => catalogs.priv.filter((m) => m.provider === priv.provider), [catalogs.priv, priv.provider]);
  const parsedMaxTokens = priv.maxTokens.trim() === "" ? undefined : Number(priv.maxTokens.trim());
  const maxTokensInvalid = parsedMaxTokens !== undefined && (!Number.isInteger(parsedMaxTokens) || parsedMaxTokens <= 0 || parsedMaxTokens > 262_144);
  const recentReceipts = suite?.recentReceipts ?? [];
  const helperTip = torBlocked ? "Start Tor or disable Orbio Tor routing first." : !suite?.incognitoWorkerReady ? "Orbio offline verification helper is missing." : undefined;

  return (
    <SectionCard title="Orbio" icon={<CloudProviderLogo id="orbio" className="h-4 w-4 shrink-0" />} className="p-5 space-y-4" subtitle="Encrypted private text, standard cloud models, hosted tools, and managed servers through your Orbio account."
      badge={<StatusPill tone={connected ? "green" : (uncertain || revoked) ? "amber" : "neutral"}>{connected ? "Connected" : revoked ? "Revoked" : uncertain ? "Reconnect Needed" : "Not Connected"}</StatusPill>}
      actions={<OutsideLink href="https://www.orbio.so" label="Open Orbio" />}>
      {(uncertain || revoked) && (
        <AlertBanner tone="warn" title={revoked ? "Orbio session signed out on server" : "Orbio session needs reconnection"}>
          <p className="text-[12px] [overflow-wrap:anywhere]">{conn?.uncertainReason ?? (revoked ? "Reconnect your Orbio account to sign in again." : "Reconnect your Orbio account to refresh your sign-in session safely.")}</p>
        </AlertBanner>
      )}

      <SubtlePanel className="p-3.5 space-y-2.5">
        <ItemRow className="p-0" primary={connected ? (
          <span className="inline-flex flex-wrap items-center gap-x-2 tabular-nums">
            <span className="font-semibold">Balance: {formatBalanceUsd(conn?.keyInfo?.balanceUsd)}</span>
            {conn?.keyInfo?.appFeeBps != null && Number.isFinite(conn.keyInfo.appFeeBps) && conn.keyInfo.appFeeBps > 0 && <span className="font-normal text-muted">· App fee {(conn.keyInfo.appFeeBps / 100).toFixed(2)}%</span>}
          </span>
        ) : <span className="font-normal text-sec text-[12px]">Sign in with your Orbio account in your browser. Credentials stay encrypted on this device.</span>}
          actions={connected ? (<>
            <RefreshButton busy={Boolean(busy)} disabled={torBlocked} onClick={() => void runAction("Refreshing balance…", "refresh_key_info")} />
            <button type="button" disabled={Boolean(busy)} className="cloak-btn-secondary shrink-0" onClick={() => setDisconnect({ open: true, revoke: false })}>Disconnect</button>
          </>) : (
            <button type="button" disabled={Boolean(busy) || profile !== "privateCloud" || torBlocked} className="cloak-btn-primary shrink-0" onClick={() => void runAction("Opening Orbio sign-in…", "start_oauth")}>{uncertain || revoked ? "Reconnect Orbio…" : "Connect Orbio…"}</button>
          )} />
        {connected ? (
          <div className="space-y-1.5 text-[11.5px]">
            <p className="text-muted">Permissions: <span className="text-sec [overflow-wrap:anywhere]">{grantedScopes.length === 0 ? "Basic" : grantedScopes.join(" · ")}</span></p>
            <div className="flex flex-wrap items-center gap-1.5">
              {PERMISSION_UPGRADES.filter(([scope]) => !grantedScopes.includes(scope)).map(([scope, label, extraScopes]) => (
                <button key={scope} type="button" disabled={Boolean(busy) || torBlocked} className="cloak-btn-secondary text-[11px] py-0.5 px-2 shrink-0" onClick={() => void runAction("Upgrading permissions…", "start_oauth", { extraScopes: [...extraScopes] })}>{label}</button>
              ))}
            </div>
          </div>
        ) : (
          <TechDetailsDisclosure>
            <p className="text-[11.5px] text-sec [overflow-wrap:anywhere]">Uses public OAuth 2.1 PKCE (S256) client <code className="font-mono-cloak break-all">orbio_app_5lT7ZcfV-CrUUIpb8hw2-w</code>. Refresh tokens stay inside Cloak&apos;s encrypted local store.</p>
          </TechDetailsDisclosure>
        )}
        {onToggleOrbioTor && <ToggleRow bordered title="Route Orbio through Tor" description="Off by default (Direct HTTPS). Turn on to route Orbio sign-in, Private Text, Standard Cloud, and tools over Tor." disabled={profile !== "privateCloud"} checked={orbioTor} onChange={onToggleOrbioTor} />}
      </SubtlePanel>

      {onStartTor && profile === "privateCloud" && (orbioTor || (error?.toLowerCase().includes("tor") ?? false)) && (
        <InlineTorBanner message="Orbio Tor routing is enabled, but Tor is currently stopped." running={torRunning} starting={torBusy} onStart={onStartTor} />
      )}
      {busy && <p className="text-[12px] text-sec [overflow-wrap:anywhere]">{busy}</p>}
      <TechnicalErrorBanner error={error} />

      <SegmentedControl<OrbioSubTab> ariaLabel="Orbio features" value={tab} onChange={setTab} options={[
        { value: "incognito", label: "Private Text" }, { value: "gateway", label: "Standard Cloud" },
        { value: "tools", label: catalogs.tools.length > 0 ? `Tools (${formatInt(catalogs.tools.length)})` : "Tools" },
        { value: "infra", label: catalogs.infra.length > 0 ? `Managed Infra (${formatInt(catalogs.infra.length)})` : "Managed Infra" },
      ]} />

      {tab === "incognito" && (
        <div className="space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2 text-[12px]">
            <span className="text-sec">Offline verification helper:</span>
            {suite?.incognitoWorkerReady ? <span className="inline-flex items-center gap-1 font-medium text-ok"><ShieldCheck className="h-3.5 w-3.5" aria-hidden="true" />Ready</span> : <StatusPill tone="amber" icon={<Lock className="h-3 w-3" />}>Helper missing</StatusPill>}
          </div>
          <div className="grid gap-2 sm:grid-cols-2">
            <select value={priv.provider} className="cloak-input min-w-0 w-full" onChange={(e) => { const next = e.target.value as ServingProvider; setPriv((p) => ({ ...p, provider: next, model: SERVING_PROVIDERS.find((x) => x.id === next)?.defaultModel ?? p.model })); }}>
              {SERVING_PROVIDERS.map((p) => <option key={p.id} value={p.id}>{p.label}</option>)}
            </select>
            <div className="flex flex-wrap gap-1.5 min-w-0">
              <input value={priv.model} onChange={(e) => setPriv((p) => ({ ...p, model: e.target.value }))} className="cloak-input min-w-0 flex-1 font-mono-cloak text-[12px]" placeholder="Model ID" />
              <button type="button" disabled={Boolean(busy) || torBlocked} className="cloak-btn-secondary shrink-0" onClick={() => void runAction<OrbioPrivateModelDto[]>("Fetching private models…", "list_private_models").then((m) => { if (m) setCatalogs((c) => ({ ...c, priv: m })); })}>Models</button>
              <button type="button" disabled={Boolean(busy) || torBlocked || !connected || !suite?.incognitoWorkerReady} title={helperTip} className="cloak-btn-secondary shrink-0" onClick={() => void runAction("Checking server verification…", "doctor", { provider: priv.provider, model: priv.model }).then((r) => { if (r) onAnnounce(`Orbio verified ${priv.provider}`); })}>Test Connection</button>
            </div>
          </div>
          <p className="text-[11.5px] text-sec [overflow-wrap:anywhere]">{providerMeta.note}</p>
          {catalogs.priv.length > 0 && (providerPrivateModels.length === 0
            ? <p className="text-[11.5px] text-muted">No live private models returned for {priv.provider}. Enter a model ID above or switch providers.</p>
            : <select value={priv.model} onChange={(e) => setPriv((p) => ({ ...p, model: e.target.value }))} className="cloak-input min-w-0 w-full text-[12px]">
                {!providerPrivateModels.slice(0, 100).some((m) => m.id === priv.model) && priv.model && <option value={priv.model}>{priv.model} (custom)</option>}
                {providerPrivateModels.slice(0, 100).map((m) => <option key={m.id} value={m.id}>{m.id}</option>)}
              </select>)}
          <div className="space-y-1">
            <textarea rows={4} maxLength={MAX_PROMPT_CHARS} value={priv.prompt} onChange={(e) => setPriv((p) => ({ ...p, prompt: e.target.value }))} placeholder="Enter a single text prompt for encrypted private inference…" className="cloak-input w-full text-[12.5px]" />
            <div className="flex justify-end text-[10.5px] text-muted tabular-nums">{formatInt(priv.prompt.length)} / {formatInt(MAX_PROMPT_CHARS)}</div>
          </div>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="text-[11px] text-muted">Single prompt · no streaming · no tools · never falls back silently</span>
            <div className="flex flex-wrap items-center gap-2">
              <input value={priv.maxTokens} onChange={(e) => setPriv((p) => ({ ...p, maxTokens: e.target.value }))} className="cloak-input min-w-[5.5rem] w-24 text-[12px] tabular-nums" aria-label="Max tokens" placeholder="1024" />
              <button type="button" disabled={!connected || !suite?.incognitoWorkerReady || !priv.prompt.trim() || maxTokensInvalid || Boolean(busy) || torBlocked} title={helperTip} className="cloak-btn-primary shrink-0" onClick={() => void runAction<OrbioPrivateTextResultDto>("Checking server → Encrypting → Sending → Verifying…", "run_private_text", { provider: priv.provider, model: priv.model, prompt: priv.prompt, maxTokens: parsedMaxTokens }).then((r) => { if (r) setLastResult(r); })}>Send Private Text</button>
            </div>
          </div>
          <StatusNote error={maxTokensInvalid ? "Max tokens must be a positive whole number (up to 262,144)." : null} className="text-[11.5px]" />
          {lastResult && (
            <SubtlePanel className="space-y-2">
              <ItemRow className="p-0" primary={<span className="inline-flex items-center gap-1.5 font-semibold text-ok"><CheckCircle2 className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />Verified · Serving provider: {lastResult.provider}</span>} actions={<button type="button" className="cloak-btn-secondary shrink-0 text-[11px] py-0.5 px-2" onClick={() => setInspectReceipt(lastResult.receipt)}>View verification details</button>} />
              <p className="max-h-64 overflow-y-auto text-[12.5px] whitespace-pre-wrap [overflow-wrap:anywhere] select-text">{lastResult.text}</p>
            </SubtlePanel>
          )}
        </div>
      )}

      {tab === "gateway" && (
        <div className="space-y-3 text-[12px]">
          <p className="text-sec [overflow-wrap:anywhere]">Standard OpenAI and Anthropic cloud models billed to your Orbio balance. Prompts and replies are visible in plaintext to Orbio and the model host (not independently verified).</p>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="tabular-nums">Loaded: {plural(catalogs.gw.length, "model", "models")}</span>
            <RefreshButton busy={Boolean(busy)} disabled={torBlocked} label="Refresh Model List" onClick={() => void runAction<OrbioGatewayModelDto[]>("Loading cloud models…", "list_gateway_models").then((m) => { if (m) setCatalogs((c) => ({ ...c, gw: m })); })} />
          </div>
          <FilterableList items={catalogs.gw} step={PAGE_STEP} showCount placeholder="Filter models by ID or name…" emptyMatchText="No cloud models match your filter." listClassName="max-h-56 overflow-y-auto space-y-1" match={(m, q) => m.id.toLowerCase().includes(q) || m.name.toLowerCase().includes(q)} renderItem={(m) => (
            <div key={m.id} className="flex items-center justify-between gap-2 rounded border border-hairline bg-card px-2.5 py-1.5 font-mono-cloak text-[11px]">
              <span title={m.id} className="min-w-0 flex-1 truncate">{m.id}</span>
              <span className="shrink-0 whitespace-nowrap text-muted">{[m.supportsTools && "tools", m.supportsVision && "vision"].filter(Boolean).join(" · ")}</span>
            </div>
          )} />
        </div>
      )}

      <div className={tab === "tools" ? undefined : "hidden"}>
        <OrbioCatalogRunner mode="tools" items={catalogs.tools} onLoaded={(tools) => setCatalogs((c) => ({ ...c, tools }))} runAction={runAction} onError={setError} loadDisabled={Boolean(busy) || torBlocked} runDisabled={!connected || Boolean(busy) || torBlocked} extraParams={{ publishConfirmed: toolPublishConfirmed }}
          renderBadge={(t) => t.requiresPublishConsent && <StatusPill tone="amber">Publish</StatusPill>}
          footerLeft={<label className="inline-flex items-center gap-1.5 text-[11.5px]"><input type="checkbox" checked={toolPublishConfirmed} onChange={(e) => setToolPublishConfirmed(e.target.checked)} />Confirm public social publish</label>} />
      </div>

      <div className={tab === "infra" ? undefined : "hidden"}>
        <OrbioCatalogRunner mode="infra" items={catalogs.infra} onLoaded={(infra) => setCatalogs((c) => ({ ...c, infra }))} runAction={runAction} onError={setError} loadDisabled={!connected || Boolean(busy) || torBlocked} runDisabled={!connected || Boolean(busy) || torBlocked}
          extraParams={{ expiryDeletionAccepted: infraAck.expiry, nonAbortableAccepted: infraAck.nonAbortable }}
          renderBadge={(t) => t.mutatesRemoteState ? <StatusPill tone="amber">Funded</StatusPill> : <span className="shrink-0 text-[11px] text-muted">Read-only</span>}
          runDisabledFor={(sel) => (sel?.mutatesRemoteState ?? true) && !(infraAck.expiry && infraAck.nonAbortable)}
          runTitleFor={(sel) => torBlocked ? "Start Tor or disable Orbio Tor routing first." : (sel?.mutatesRemoteState ?? true) && !(infraAck.expiry && infraAck.nonAbortable) ? "Check both funded-resource acknowledgments above first." : undefined}>
          <div className="space-y-1 text-[11.5px]">
            {INFRA_ACKS.map(([key, label]) => <label key={key} className="flex items-start gap-1.5"><input type="checkbox" className="mt-0.5 shrink-0" checked={infraAck[key]} onChange={(e) => setInfraAck((p) => ({ ...p, [key]: e.target.checked }))} /><span>{label}</span></label>)}
          </div>
        </OrbioCatalogRunner>
      </div>

      {recentReceipts.length > 0 && (
        <SubtlePanel className="p-3.5 space-y-2">
          <p className="text-[12.5px] font-semibold tabular-nums">Recent Verification Receipts ({formatInt(recentReceipts.length)})</p>
          <PaginatedList items={recentReceipts} step={6} as="div" className="max-h-56 overflow-y-auto space-y-1.5" renderItem={(r) => (
            <ItemRow key={r.operationId} className="rounded-[7px] border border-hairline bg-card px-2.5 py-2" primary={`${r.servingProvider} · ${r.model}`} secondary={r.outcome === "evidenceVerified" ? `Verified · ${plural(r.attestationChecks.length, "check", "checks")}` : (r.chargeNotice ?? "Unverified / Charge status pending")} actions={<button type="button" className="cloak-btn-secondary shrink-0 text-[11px] py-0.5 px-2" onClick={() => setInspectReceipt(r)}>Inspect…</button>} />
          )} />
        </SubtlePanel>
      )}

      <ConfirmModal open={disconnect.open} title="Disconnect Orbio?" confirmLabel="Disconnect" busy={Boolean(busy)} danger={disconnect.revoke && !torBlocked} onClose={() => setDisconnect((p) => ({ ...p, open: false }))}
        onConfirm={() => { const revokeRemote = disconnect.revoke && !torBlocked; setDisconnect((p) => ({ ...p, open: false })); void runAction(revokeRemote ? "Revoking on Orbio…" : "Disconnecting…", revokeRemote ? "revoke_upstream" : "disconnect_local").then(() => onAnnounce(revokeRemote ? "Orbio access revoked and disconnected" : "Orbio disconnected on this device")); }}
        body={<div className="space-y-3 text-[12.5px]">
          <p className="text-sec">Removes your saved Orbio credentials from this device.</p>
          <label className="flex items-start gap-2 cursor-pointer">
            <input type="checkbox" className="mt-0.5 shrink-0" disabled={torBlocked} checked={disconnect.revoke && !torBlocked} onChange={(e) => setDisconnect((p) => ({ ...p, revoke: e.target.checked }))} />
            <span><span className="font-medium text-ink">Also revoke access on Orbio</span><span className="block text-[11.5px] text-sec">{torBlocked ? "Start Tor or disable Orbio Tor routing to revoke on Orbio's servers." : "Ends this Cloak session on Orbio's servers too."}</span></span>
          </label>
        </div>} />

      {inspectReceipt && (
        <Modal open title="Verification Details" subtitle={`${inspectReceipt.servingProvider} · ${inspectReceipt.model}`} onClose={() => setInspectReceipt(null)}>
          <div className="space-y-3 text-[12px] [overflow-wrap:anywhere]">
            <KvList rows={[
              { label: "Key custody", value: inspectReceipt.scope.keyCustodyAppraised ? "Independently verified" : "Not independently verified (provider manages enclave keys)" },
              { label: "Software pinned", value: inspectReceipt.scope.composePinned ? "Yes" : "No" },
              { label: "Billing status", value: `${inspectReceipt.costStatus}${inspectReceipt.chargeNotice ? ` · ${inspectReceipt.chargeNotice}` : ""}` },
            ]} />
            <p className="text-sec [overflow-wrap:anywhere]">{inspectReceipt.scope.honestyNote}</p>
            <TechDetailsDisclosure key={inspectReceipt.operationId}
              rows={[["Protocol", inspectReceipt.protocol], ["Upstream evidence", inspectReceipt.scope.upstreamEvidence], ["Key source", inspectReceipt.scope.keySource], ["Key custody appraised", String(inspectReceipt.scope.keyCustodyAppraised)]]}
              codeBlock={inspectReceipt.attestationChecks.length > 0 || inspectReceipt.receiptChecks.length > 0 ? [...inspectReceipt.attestationChecks, ...inspectReceipt.receiptChecks].join("\n") : undefined} />
          </div>
        </Modal>
      )}
    </SectionCard>
  );
}
