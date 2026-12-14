import { useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import { CheckCircle2, Lock, RefreshCw, ShieldCheck } from "lucide-react";
import type {
  OrbioGatewayModelDto, OrbioInfraToolSpecDto, OrbioPrivateModelDto, OrbioPrivateTextResultDto,
  OrbioSuiteStatusDto, OrbioToolSpecDto, OrbioVerificationReceiptDto, SecurityProfile,
} from "../types/cloak";
import { cloakIpc, plural } from "../lib/ipc";
import { errText, formatInt } from "../lib/format";
import { useFilteredPage, useKeyedAsync } from "../lib/hooks";
import { Disclosure, Modal, SegmentedControl, StatusPill } from "./Controls";
import { OutsideLink } from "./Feedback";
import { AlertBanner, SectionCard, ShowMoreFooter, SubtlePanel, TechnicalErrorBanner, ToggleRow } from "./primitives";
import { InlineTorBanner } from "./NetworkTrafficSigil";

type OrbioSubTab = "incognito" | "gateway" | "tools" | "infra";

const PAGE_STEP = 20;
const MAX_PROMPT_CHARS = 32_000;

const SERVING_PROVIDERS = [
  { id: "phala", label: "Phala · Attested Gateway", defaultModel: "deepseek/deepseek-v3.2", note: "Gateway verification and signed receipt checked locally. Key custody is not independently verified." },
  { id: "near", label: "NEAR · Model Enclave", defaultModel: "deepseek-ai/DeepSeek-V4.1-Flash-1017", note: "Model server hardware verification checked locally. Key custody is not independently verified." },
  { id: "orbio-private", label: "Orbio-Private · Pinned Enclave", defaultModel: "orbio/deepseek-v4.1-flash-uncensored", note: "Orbio-operated enclave with pinned software checks. Key custody is not independently verified." },
] as const;

const USD_FMT = new Intl.NumberFormat(undefined, { style: "currency", currency: "USD" });
function formatBalanceUsd(val: number | null | undefined): string {
  if (val == null) return "Checking…";
  if (!Number.isFinite(val)) return "Unavailable";
  return USD_FMT.format(val);
}

function OrbioCatalogRunner<T extends { name: string; description: string }>({
  intro, name, setName, namePlaceholder, loadLabel, loadDisabled, onLoad, items, filterPlaceholder,
  renderBadge, args, setArgs, output, children,
}: {
  intro: ReactNode; name: string; setName: (v: string) => void; namePlaceholder: string; loadLabel: string;
  loadDisabled: boolean; onLoad: () => void; items: readonly T[]; filterPlaceholder: string;
  renderBadge: (item: T) => ReactNode; args: string; setArgs: (v: string) => void; output: string | null; children: ReactNode;
}) {
  const page = useFilteredPage(items, (t, q) => t.name.toLowerCase().includes(q) || t.description.toLowerCase().includes(q), PAGE_STEP);
  const selected = useMemo(() => items.find((t) => t.name === name), [items, name]);
  return (
    <div className="space-y-3 text-[12px]">
      <p className="text-sec [overflow-wrap:anywhere]">{intro}</p>
      <div className="flex flex-wrap gap-2">
        <input value={name} onChange={(e) => setName(e.target.value)} className="cloak-input min-w-0 flex-1 font-mono-cloak" placeholder={namePlaceholder} />
        <button type="button" disabled={loadDisabled} className="cloak-btn-secondary shrink-0" onClick={() => { page.resetPage(); onLoad(); }}>{loadLabel}</button>
      </div>
      {items.length > 0 && (
        <div className="space-y-2">
          <input value={page.query} onChange={(e) => page.setQuery(e.target.value)} placeholder={filterPlaceholder} className="cloak-input w-full text-[12px]" />
          <div className="max-h-40 overflow-y-auto space-y-1">
            {page.filtered.slice(0, page.shown).map((t) => (
              <button key={t.name} type="button" onClick={() => setName(t.name)} className={`flex w-full items-center justify-between gap-2 rounded border px-2.5 py-1.5 text-start text-[11.5px] cursor-pointer ${name === t.name ? "border-strong bg-hover font-medium" : "border-hairline bg-card"}`}>
                <span title={t.name} className="min-w-0 flex-1 truncate font-mono-cloak">{t.name}</span>
                {renderBadge(t)}
              </button>
            ))}
          </div>
          <ShowMoreFooter shown={page.shown} total={page.filtered.length} step={PAGE_STEP} onMore={page.showMore} />
          {selected?.description && <p className="text-[11.5px] text-sec [overflow-wrap:anywhere]">{selected.description}</p>}
        </div>
      )}
      <textarea rows={3} value={args} onChange={(e) => setArgs(e.target.value)} className="cloak-input w-full font-mono-cloak text-[11.5px]" />
      {children}
      {output && <pre className="max-h-40 overflow-auto rounded border border-hairline bg-card p-2.5 text-[11px] font-mono-cloak whitespace-pre-wrap [overflow-wrap:anywhere] select-text">{output}</pre>}
    </div>
  );
}

export function OrbioSection({
  profile, orbioTor = false, torRunning = false, torBusy = false, onToggleOrbioTor, onStartTor, onAnnounce,
}: {
  profile: SecurityProfile; orbioTor?: boolean; torRunning?: boolean; torBusy?: boolean;
  onToggleOrbioTor?: (next: boolean) => void; onStartTor?: () => void;
  onOpenWebsite?: () => void;
  onAnnounce: (msg: string) => void;
}) {
  const [tab, setTab] = useState<OrbioSubTab>("incognito");
  const [suite, setSuite] = useState<OrbioSuiteStatusDto | null>(null);
  const act = useKeyedAsync();
  const { busyKey: busy, error, setError } = act;
  const [provider, setProvider] = useState<"phala" | "near" | "orbio-private">("phala");
  const [model, setModel] = useState("deepseek/deepseek-v3.2");
  const [prompt, setPrompt] = useState("");
  const [maxTokens, setMaxTokens] = useState("1024");
  const [privateModels, setPrivateModels] = useState<OrbioPrivateModelDto[]>([]);
  const [gatewayModels, setGatewayModels] = useState<OrbioGatewayModelDto[]>([]);
  const [tools, setTools] = useState<OrbioToolSpecDto[]>([]);
  const [infraTools, setInfraTools] = useState<OrbioInfraToolSpecDto[]>([]);
  const [receiptsShown, setReceiptsShown] = useState(6);
  const [lastResult, setLastResult] = useState<OrbioPrivateTextResultDto | null>(null);
  const [inspectReceipt, setInspectReceipt] = useState<OrbioVerificationReceiptDto | null>(null);
  const [showReceiptTech, setShowReceiptTech] = useState(false);
  const [showOauthTech, setShowOauthTech] = useState(false);
  const [toolName, setToolName] = useState("web.search");
  const [toolArgs, setToolArgs] = useState('{"query": ""}');
  const [toolPublishConfirmed, setToolPublishConfirmed] = useState(false);
  const [toolOutput, setToolOutput] = useState<string | null>(null);
  const [infraName, setInfraName] = useState("infra.status");
  const [infraArgs, setInfraArgs] = useState("{}");
  const [infraExpiryAccepted, setInfraExpiryAccepted] = useState(false);
  const [infraNonAbortableAccepted, setInfraNonAbortableAccepted] = useState(false);
  const [infraOutput, setInfraOutput] = useState<string | null>(null);
  const [disconnectOpen, setDisconnectOpen] = useState(false);
  const [alsoRevokeUpstream, setAlsoRevokeUpstream] = useState(false);

  const refresh = useCallback(async () => {
    try {
      const st = await cloakIpc.orbioAction<OrbioSuiteStatusDto & { lastOauthError?: string }>("status");
      setSuite(st);
      if (st.lastOauthError) setError(st.lastOauthError);
    } catch (e) {
      setError(errText(e));
    }
  }, [setError]);

  useEffect(() => { void refresh(); }, [refresh, profile]);

  const runAction = <R,>(label: string, action: string, params?: Record<string, unknown>): Promise<R | null> =>
    act.run(label, async () => {
      try { return await cloakIpc.orbioAction<R>(action, params); }
      finally { await refresh(); }
    }).then((r) => r ?? null);

  const conn = suite?.connection;
  const connected = conn?.state === "connected", uncertain = conn?.state === "refreshUncertain", revoked = conn?.state === "revoked", torBlocked = orbioTor && !torRunning;
  const providerMeta = SERVING_PROVIDERS.find((p) => p.id === provider) ?? SERVING_PROVIDERS[0];

  const providerPrivateModels = useMemo(() => privateModels.filter((m) => m.provider === provider), [privateModels, provider]);
  const gwPage = useFilteredPage(gatewayModels, (m, q) => m.id.toLowerCase().includes(q) || m.name.toLowerCase().includes(q), PAGE_STEP);
  const selectedInfraMeta = useMemo(() => infraTools.find((t) => t.name === infraName), [infraTools, infraName]);

  const parsedMaxTokens = maxTokens.trim() === "" ? undefined : Number(maxTokens.trim());
  const maxTokensInvalid = parsedMaxTokens !== undefined && (!Number.isInteger(parsedMaxTokens) || parsedMaxTokens <= 0 || parsedMaxTokens > 262_144);
  const recentReceipts = suite?.recentReceipts ?? [];

  const openReceipt = (r: OrbioVerificationReceiptDto) => { setShowReceiptTech(false); setInspectReceipt(r); };

  return (
    <SectionCard
      title="Orbio"
      subtitle="Encrypted private text, standard cloud models, hosted tools, and managed servers through your Orbio account."
      badge={
        <StatusPill tone={connected ? "green" : (uncertain || revoked) ? "amber" : "neutral"}>
          {connected ? "Connected" : revoked ? "Revoked" : uncertain ? "Reconnect Needed" : "Not Connected"}
        </StatusPill>
      }
      actions={<OutsideLink href="https://www.orbio.so" label="Open Orbio" />}
      className="p-5 space-y-4"
    >

      {(uncertain || revoked) && (
        <AlertBanner tone="warn" title={revoked ? "Orbio session signed out on server" : "Orbio session needs reconnection"}>
          <p className="text-[12px] [overflow-wrap:anywhere]">
            {conn?.uncertainReason ?? (revoked ? "Reconnect your Orbio account to sign in again." : "Reconnect your Orbio account to refresh your sign-in session safely.")}
          </p>
        </AlertBanner>
      )}

      <SubtlePanel className="p-3.5 space-y-2.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="min-w-0 text-[12.5px] space-y-0.5">
            {connected ? (
              <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5 tabular-nums">
                <span className="font-semibold">Balance: {formatBalanceUsd(conn?.keyInfo?.balanceUsd)}</span>
                {conn?.keyInfo?.appFeeBps != null && Number.isFinite(conn.keyInfo.appFeeBps) && conn.keyInfo.appFeeBps > 0 && (
                  <span className="text-muted">· App fee {(conn.keyInfo.appFeeBps / 100).toFixed(2)}%</span>
                )}
              </div>
            ) : (
              <p className="text-sec text-[12px] [overflow-wrap:anywhere]">
                Sign in with your Orbio account in your browser. Credentials stay encrypted on this device.
              </p>
            )}
          </div>
          <div className="flex flex-wrap items-center gap-1.5">
            {connected ? (
              <>
                <button type="button" disabled={Boolean(busy) || torBlocked} className="cloak-btn-secondary shrink-0 inline-flex items-center gap-1" onClick={() => void runAction("Refreshing balance…", "refresh_key_info")}>
                  <RefreshCw className={`h-3 w-3 shrink-0 ${busy ? "animate-spin" : ""}`} />Refresh
                </button>
                <button type="button" disabled={Boolean(busy)} className="cloak-btn-secondary shrink-0" onClick={() => { setAlsoRevokeUpstream(false); setDisconnectOpen(true); }}>Disconnect</button>
              </>
            ) : (
              <button type="button" disabled={Boolean(busy) || profile !== "privateCloud" || torBlocked} className="cloak-btn-primary shrink-0" onClick={() => void runAction("Opening Orbio sign-in…", "start_oauth")}>
                {uncertain || revoked ? "Reconnect Orbio…" : "Connect Orbio…"}
              </button>
            )}
          </div>
        </div>

        {connected && (
          <div className="space-y-1.5 text-[11.5px]">
            <div className="flex flex-wrap items-center gap-1.5 text-muted">
              <span className="shrink-0">Permissions:</span>
              <span className="text-sec [overflow-wrap:anywhere]">{(conn?.grantedScopes ?? []).length === 0 ? "Basic" : (conn?.grantedScopes ?? []).join(" · ")}</span>
            </div>
            <div className="flex flex-wrap items-center gap-1.5">
              {!(conn?.grantedScopes ?? []).includes("tools") && <button type="button" disabled={Boolean(busy) || torBlocked} className="cloak-btn-secondary text-[11px] py-0.5 px-2 shrink-0" onClick={() => void runAction("Upgrading permissions…", "start_oauth", { extraScopes: ["tools"] })}>+ Tools</button>}
              {!(conn?.grantedScopes ?? []).includes("social") && <button type="button" disabled={Boolean(busy) || torBlocked} className="cloak-btn-secondary text-[11px] py-0.5 px-2 shrink-0" onClick={() => void runAction("Upgrading permissions…", "start_oauth", { extraScopes: ["tools", "social"] })}>+ Social</button>}
              {!(conn?.grantedScopes ?? []).includes("infra") && <button type="button" disabled={Boolean(busy) || torBlocked} className="cloak-btn-secondary text-[11px] py-0.5 px-2 shrink-0" onClick={() => void runAction("Upgrading permissions…", "start_oauth", { extraScopes: ["tools", "infra"] })}>+ Infra</button>}
            </div>
          </div>
        )}
        {!connected && (
          <Disclosure title="Technical details" open={showOauthTech} onToggle={() => setShowOauthTech((v) => !v)}>
            <p className="text-[11.5px] text-sec [overflow-wrap:anywhere]">Uses public OAuth 2.1 PKCE (S256) client <code className="font-mono-cloak break-all">orbio_app_5lT7ZcfV-CrUUIpb8hw2-w</code>. Refresh tokens stay inside Cloak&apos;s encrypted local store.</p>
          </Disclosure>
        )}
        {onToggleOrbioTor && (
          <ToggleRow bordered title="Route Orbio through Tor" description="Off by default (Direct HTTPS). Turn on to route Orbio sign-in, Private Text, Standard Cloud, and tools over Tor." disabled={profile !== "privateCloud"} checked={orbioTor} onChange={onToggleOrbioTor} />
        )}
      </SubtlePanel>

      {onStartTor && profile === "privateCloud" && (orbioTor || (error?.toLowerCase().includes("tor") ?? false)) && (
        <InlineTorBanner message="Orbio Tor routing is enabled, but Tor is currently stopped." running={torRunning} starting={torBusy} onStart={onStartTor} />
      )}
      {busy && <p className="text-[12px] text-sec [overflow-wrap:anywhere]">{busy}</p>}
      <TechnicalErrorBanner error={error} />

      <SegmentedControl<OrbioSubTab>
        ariaLabel="Orbio features"
        value={tab}
        onChange={setTab}
        options={[
          { value: "incognito", label: "Private Text" },
          { value: "gateway", label: "Standard Cloud" },
          { value: "tools", label: tools.length > 0 ? `Tools (${formatInt(tools.length)})` : "Tools" },
          { value: "infra", label: infraTools.length > 0 ? `Managed Infra (${formatInt(infraTools.length)})` : "Managed Infra" },
        ]}
      />

      {tab === "incognito" && (
        <div className="space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2 text-[12px]">
            <span className="text-sec">Offline verification helper:</span>
            {suite?.incognitoWorkerReady
              ? <span className="inline-flex items-center gap-1 font-medium text-ok"><ShieldCheck className="h-3.5 w-3.5" aria-hidden="true" />Ready</span>
              : <StatusPill tone="amber" icon={<Lock className="h-3 w-3" />}>Helper missing</StatusPill>}
          </div>
          <div className="grid gap-2 sm:grid-cols-2">
            <select value={provider} onChange={(e) => { const next = e.target.value as "phala" | "near" | "orbio-private"; setProvider(next); setModel(SERVING_PROVIDERS.find((p) => p.id === next)?.defaultModel ?? model); }} className="cloak-input min-w-0 w-full">
              {SERVING_PROVIDERS.map((p) => <option key={p.id} value={p.id}>{p.label}</option>)}
            </select>
            <div className="flex flex-wrap gap-1.5 min-w-0">
              <input value={model} onChange={(e) => setModel(e.target.value)} className="cloak-input min-w-0 flex-1 font-mono-cloak text-[12px]" placeholder="Model ID" />
              <button type="button" disabled={Boolean(busy) || torBlocked} className="cloak-btn-secondary shrink-0" onClick={() => void runAction<OrbioPrivateModelDto[]>("Fetching private models…", "list_private_models").then((m) => { if (m) setPrivateModels(m); })}>Models</button>
              <button type="button" disabled={Boolean(busy) || torBlocked || !connected || !suite?.incognitoWorkerReady} title={torBlocked ? "Start Tor or disable Orbio Tor routing first." : !suite?.incognitoWorkerReady ? "Orbio offline verification helper is missing." : undefined} className="cloak-btn-secondary shrink-0" onClick={() => void runAction("Checking server verification…", "doctor", { provider, model }).then((r) => { if (r) onAnnounce(`Orbio verified ${provider}`); })}>Test Connection</button>
            </div>
          </div>
          <p className="text-[11.5px] text-sec [overflow-wrap:anywhere]">{providerMeta.note}</p>
          {privateModels.length > 0 && (
            providerPrivateModels.length === 0 ? (
              <p className="text-[11.5px] text-muted">No live private models returned for {provider}. Enter a model ID above or switch providers.</p>
            ) : (
              <select value={model} onChange={(e) => setModel(e.target.value)} className="cloak-input min-w-0 w-full text-[12px]">
                {!providerPrivateModels.slice(0, 100).some((m) => m.id === model) && model && <option value={model}>{model} (custom)</option>}
                {providerPrivateModels.slice(0, 100).map((m) => <option key={m.id} value={m.id}>{m.id}</option>)}
              </select>
            )
          )}
          <div className="space-y-1">
            <textarea rows={4} maxLength={MAX_PROMPT_CHARS} value={prompt} onChange={(e) => setPrompt(e.target.value)} placeholder="Enter a single text prompt for encrypted private inference…" className="cloak-input w-full text-[12.5px]" />
            <div className="flex justify-end text-[10.5px] text-muted tabular-nums">{formatInt(prompt.length)} / {formatInt(MAX_PROMPT_CHARS)}</div>
          </div>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="text-[11px] text-muted">Single prompt · no streaming · no tools · never falls back silently</span>
            <div className="flex flex-wrap items-center gap-2">
              <input value={maxTokens} onChange={(e) => setMaxTokens(e.target.value)} className="cloak-input min-w-[5.5rem] w-24 text-[12px] tabular-nums" aria-label="Max tokens" placeholder="1024" />
              <button type="button" disabled={!connected || !suite?.incognitoWorkerReady || !prompt.trim() || maxTokensInvalid || Boolean(busy) || torBlocked} title={torBlocked ? "Start Tor or disable Orbio Tor routing first." : !suite?.incognitoWorkerReady ? "Orbio offline verification helper is missing." : undefined} className="cloak-btn-primary shrink-0" onClick={() => void runAction<OrbioPrivateTextResultDto>("Checking server → Encrypting → Sending → Verifying…", "run_private_text", { provider, model, prompt, maxTokens: parsedMaxTokens }).then((r) => { if (r) setLastResult(r); })}>
                Send Private Text
              </button>
            </div>
          </div>
          {maxTokensInvalid && <p role="alert" className="text-[11.5px] text-err">Max tokens must be a positive whole number (up to 262,144).</p>}
          {lastResult && (
            <div className="rounded-[8px] border border-hairline bg-subtle p-3 space-y-2">
              <div className="flex flex-wrap items-center justify-between gap-2 text-[12px]">
                <span className="inline-flex min-w-0 items-center gap-1.5 font-semibold text-ok">
                  <CheckCircle2 className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                  <span className="[overflow-wrap:anywhere]">Verified · Serving provider: {lastResult.provider}</span>
                </span>
                <button type="button" className="cloak-btn-secondary shrink-0 text-[11px] py-0.5 px-2" onClick={() => openReceipt(lastResult.receipt)}>View verification details</button>
              </div>
              <div className="max-h-64 overflow-y-auto">
                <p className="text-[12.5px] whitespace-pre-wrap [overflow-wrap:anywhere] select-text">{lastResult.text}</p>
              </div>
            </div>
          )}
        </div>
      )}

      {tab === "gateway" && (
        <div className="space-y-3 text-[12px]">
          <p className="text-sec [overflow-wrap:anywhere]">Standard OpenAI and Anthropic cloud models billed to your Orbio balance. Prompts and replies are visible in plaintext to Orbio and the model host (not independently verified).</p>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="tabular-nums">Loaded: {plural(gatewayModels.length, "model", "models")}</span>
            <button type="button" disabled={Boolean(busy) || torBlocked} className="cloak-btn-secondary shrink-0" onClick={() => void runAction<OrbioGatewayModelDto[]>("Loading cloud models…", "list_gateway_models").then((m) => { if (m) { setGatewayModels(m); gwPage.resetPage(); } })}>Refresh Model List</button>
          </div>
          {gatewayModels.length > 0 && (
            <div className="space-y-2">
              <input value={gwPage.query} onChange={(e) => gwPage.setQuery(e.target.value)} placeholder="Filter models by ID or name…" className="cloak-input w-full text-[12px]" />
              <p className="text-[11px] text-muted tabular-nums">Showing {formatInt(Math.min(gwPage.shown, gwPage.filtered.length))} of {formatInt(gwPage.filtered.length)}</p>
              {gwPage.filtered.length === 0 ? (
                <p className="text-[12px] text-muted">No cloud models match &ldquo;{gwPage.query}&rdquo;.</p>
              ) : (
                <ul className="max-h-56 overflow-y-auto space-y-1">
                  {gwPage.filtered.slice(0, gwPage.shown).map((m) => (
                    <li key={m.id} className="flex items-center justify-between gap-2 rounded border border-hairline bg-card px-2.5 py-1.5 font-mono-cloak text-[11px]">
                      <span title={m.id} className="min-w-0 flex-1 truncate">{m.id}</span>
                      <span className="shrink-0 whitespace-nowrap text-muted">{[m.supportsTools && "tools", m.supportsVision && "vision"].filter(Boolean).join(" · ")}</span>
                    </li>
                  ))}
                </ul>
              )}
              <ShowMoreFooter shown={gwPage.shown} total={gwPage.filtered.length} step={PAGE_STEP} onMore={gwPage.showMore} />
            </div>
          )}
        </div>
      )}

      {tab === "tools" && (
        <OrbioCatalogRunner
          intro="External tools run outside encrypted servers. Publishing tools require social permission and your explicit confirmation."
          name={toolName} setName={setToolName} namePlaceholder="Tool name" loadLabel="Load Tools" loadDisabled={Boolean(busy) || torBlocked}
          onLoad={() => void runAction<OrbioToolSpecDto[]>("Loading hosted tools…", "list_tools").then((t) => { if (t) setTools(t); })}
          items={tools} filterPlaceholder="Filter hosted tools…" renderBadge={(t) => t.requiresPublishConsent && <StatusPill tone="amber">Publish</StatusPill>}
          args={toolArgs} setArgs={setToolArgs} output={toolOutput}
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <label className="inline-flex items-center gap-1.5 text-[11.5px]"><input type="checkbox" checked={toolPublishConfirmed} onChange={(e) => setToolPublishConfirmed(e.target.checked)} />Confirm public social publish</label>
            <button type="button" disabled={!connected || Boolean(busy) || torBlocked} className="cloak-btn-primary shrink-0" onClick={() => { try { const parsed = JSON.parse(toolArgs); void runAction<{ result: unknown }>(`Running ${toolName}…`, "call_tool", { toolName, arguments: parsed, publishConfirmed: toolPublishConfirmed }).then((r) => { if (r) setToolOutput(JSON.stringify(r.result, null, 2)); }); } catch { setError("Tool arguments must be valid JSON."); } }}>Run Tool</button>
          </div>
        </OrbioCatalogRunner>
      )}

      {tab === "infra" && (
        <OrbioCatalogRunner
          intro="Manage E2B sandboxes, Vercel deploys, Fly.io servers, Supabase DBs, and AgentMail inboxes. Paid changes save a safety key before sending so they are never retried accidentally."
          name={infraName} setName={setInfraName} namePlaceholder="Infra tool" loadLabel="Load Infra" loadDisabled={!connected || Boolean(busy) || torBlocked}
          onLoad={() => void runAction<OrbioInfraToolSpecDto[]>("Loading infra tools…", "list_infra_tools").then((t) => { if (t) setInfraTools(t); })}
          items={infraTools} filterPlaceholder="Filter infra operations…" renderBadge={(t) => t.mutatesRemoteState ? <StatusPill tone="amber">Funded</StatusPill> : <span className="shrink-0 text-[11px] text-muted">Read-only</span>}
          args={infraArgs} setArgs={setInfraArgs} output={infraOutput}
        >
          <div className="space-y-1 text-[11.5px]">
            <label className="flex items-start gap-1.5"><input type="checkbox" className="mt-0.5 shrink-0" checked={infraExpiryAccepted} onChange={(e) => setInfraExpiryAccepted(e.target.checked)} /><span>I accept funded workspaces may be deleted upon expiry.</span></label>
            <label className="flex items-start gap-1.5"><input type="checkbox" className="mt-0.5 shrink-0" checked={infraNonAbortableAccepted} onChange={(e) => setInfraNonAbortableAccepted(e.target.checked)} /><span>I accept local cancel does not stop remote resources.</span></label>
          </div>
          <div className="flex justify-end">
            <button type="button" disabled={!connected || Boolean(busy) || torBlocked || ((selectedInfraMeta?.mutatesRemoteState ?? true) && !(infraExpiryAccepted && infraNonAbortableAccepted))} title={torBlocked ? "Start Tor or disable Orbio Tor routing first." : (selectedInfraMeta?.mutatesRemoteState ?? true) && !(infraExpiryAccepted && infraNonAbortableAccepted) ? "Check both funded-resource acknowledgments above first." : undefined} className="cloak-btn-primary shrink-0" onClick={() => { try { const parsed = JSON.parse(infraArgs); void runAction<{ result: unknown; chargeNotice?: string | null }>(`Running ${infraName}…`, "call_infra", { toolName: infraName, arguments: parsed, expiryDeletionAccepted: infraExpiryAccepted, nonAbortableAccepted: infraNonAbortableAccepted }).then((r) => { if (r) setInfraOutput(JSON.stringify(r.result, null, 2) + (r.chargeNotice ? `\n\n[${r.chargeNotice}]` : "")); }); } catch { setError("Infra arguments must be valid JSON."); } }}>Run Action</button>
          </div>
        </OrbioCatalogRunner>
      )}

      {recentReceipts.length > 0 && (
        <SubtlePanel className="p-3.5 space-y-2">
          <p className="text-[12.5px] font-semibold tabular-nums">Recent Verification Receipts ({formatInt(recentReceipts.length)})</p>
          <div className="max-h-56 overflow-y-auto space-y-1.5">
            {recentReceipts.slice(0, receiptsShown).map((r) => (
              <div key={r.operationId} className="flex flex-wrap items-center justify-between gap-2 rounded-[7px] border border-hairline bg-card px-2.5 py-2 text-[11.5px]">
                <div className="min-w-0 flex-1 space-y-0.5">
                  <p title={`${r.servingProvider} · ${r.model}`} className="font-medium truncate">{r.servingProvider} · {r.model}</p>
                  <p className="text-[11px] text-sec [overflow-wrap:anywhere]">
                    {r.outcome === "evidenceVerified"
                      ? `Verified · ${plural(r.attestationChecks.length, "check", "checks")}`
                      : (r.chargeNotice ?? "Unverified / Charge status pending")}
                  </p>
                </div>
                <button type="button" className="cloak-btn-secondary shrink-0 text-[11px] py-0.5 px-2" onClick={() => openReceipt(r)}>Inspect…</button>
              </div>
            ))}
          </div>
          <ShowMoreFooter shown={receiptsShown} total={recentReceipts.length} step={PAGE_STEP} onMore={() => setReceiptsShown((n) => n + PAGE_STEP)} />
        </SubtlePanel>
      )}

      <Modal open={disconnectOpen} title="Disconnect Orbio?" onClose={() => setDisconnectOpen(false)} maxWidth="max-w-md">
        <div className="space-y-4 text-[12.5px]">
          <p className="text-sec">Removes your saved Orbio credentials from this device.</p>
          <label className="flex items-start gap-2 cursor-pointer">
            <input type="checkbox" className="mt-0.5 shrink-0" disabled={torBlocked} checked={alsoRevokeUpstream && !torBlocked} onChange={(e) => setAlsoRevokeUpstream(e.target.checked)} />
            <span>
              <span className="font-medium text-ink">Also revoke access on Orbio</span>
              <span className="block text-[11.5px] text-sec">{torBlocked ? "Start Tor or disable Orbio Tor routing to revoke on Orbio's servers." : "Ends this Cloak session on Orbio's servers too."}</span>
            </span>
          </label>
          <div className="flex justify-end gap-2">
            <button type="button" disabled={Boolean(busy)} className="cloak-btn-secondary" onClick={() => setDisconnectOpen(false)}>Cancel</button>
            <button type="button" disabled={Boolean(busy)} className={alsoRevokeUpstream && !torBlocked ? "cloak-btn-danger" : "cloak-btn-primary"} onClick={() => {
              const revokeRemote = alsoRevokeUpstream && !torBlocked;
              setDisconnectOpen(false);
              void runAction(revokeRemote ? "Revoking on Orbio…" : "Disconnecting…", revokeRemote ? "revoke_upstream" : "disconnect_local")
                .then(() => onAnnounce(revokeRemote ? "Orbio access revoked and disconnected" : "Orbio disconnected on this device"));
            }}>Disconnect</button>
          </div>
        </div>
      </Modal>

      {inspectReceipt && (
        <Modal open title="Verification Details" subtitle={`${inspectReceipt.servingProvider} · ${inspectReceipt.model}`} onClose={() => setInspectReceipt(null)}>
          <div className="space-y-3 text-[12px] [overflow-wrap:anywhere]">
            <p><strong>Key custody:</strong> {inspectReceipt.scope.keyCustodyAppraised ? "Independently verified" : "Not independently verified (provider manages enclave keys)"}</p>
            <p><strong>Software pinned:</strong> {inspectReceipt.scope.composePinned ? "Yes" : "No"}</p>
            <p><strong>Billing status:</strong> {inspectReceipt.costStatus}{inspectReceipt.chargeNotice ? ` · ${inspectReceipt.chargeNotice}` : ""}</p>
            <p className="text-sec [overflow-wrap:anywhere]">{inspectReceipt.scope.honestyNote}</p>
            <Disclosure title="Technical details" open={showReceiptTech} onToggle={() => setShowReceiptTech((v) => !v)}>
              <div className="space-y-1.5 text-[11.5px]">
                <p><strong>Protocol:</strong> {inspectReceipt.protocol}</p>
                <p><strong>Upstream evidence:</strong> <code className="font-mono-cloak break-all">{inspectReceipt.scope.upstreamEvidence}</code></p>
                <p><strong>Key source:</strong> <code className="font-mono-cloak break-all">{inspectReceipt.scope.keySource}</code></p>
                <p><strong>Key custody appraised:</strong> {inspectReceipt.scope.keyCustodyAppraised ? "true" : "false"}</p>
                {(inspectReceipt.attestationChecks.length > 0 || inspectReceipt.receiptChecks.length > 0) && (
                  <pre className="max-h-48 overflow-auto rounded border border-hairline bg-card p-2.5 text-[11px] font-mono-cloak whitespace-pre-wrap [overflow-wrap:anywhere] select-text">
                    {[...inspectReceipt.attestationChecks, ...inspectReceipt.receiptChecks].join("\n")}
                  </pre>
                )}
              </div>
            </Disclosure>
          </div>
        </Modal>
      )}
    </SectionCard>
  );
}
