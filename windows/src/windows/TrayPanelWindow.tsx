import { useEffect, useEffectEvent, useState } from "react";
import {
  ArrowDownCircle, Briefcase, Cable, Check, ChevronDown, ChevronRight, Compass, Copy, CreditCard, Laptop,
  Lock, MemoryStick, MessageSquare, Play, Power, Settings, ShieldAlert,
} from "lucide-react";
import {
  DOOR_ROUTE_META, firstStop, formatMicroUsd, liveActiveGrants, modelFixTitle, type ActivityEntryDto,
  type AppStateSnapshot, type ConnectedAppDto, type GgufCatalogSnapshotDto,
  type ManagedLlamaStatusDto, type PermissionGrant, type Phase3RuntimeStatusDto,
  type PinnedAppDto, type StopPart,
} from "../types/cloak";
import { cloakIpc, isTauriRuntime, type TrayScreen } from "../lib/ipc";
import { downloadWord, errText } from "../lib/format";
import { useAppVersion, useAsyncAction, useCopyText, useGuardedAsync, useSeqGuard, useTauriEvent, useWindowFocus, useWindowKeydown, useWindowReady } from "../lib/hooks";
import { useModelDownloads } from "../lib/localModels";
import { runPhase3DaemonOp } from "../lib/phase3Daemon";
import { resolveConnectedAppsPill, resolveIncognitoHero, resolveTrayModelSlot, type TrayTone } from "../lib/trayPanelState";
import { CloakTileLogo } from "../components/BrandMark";
import { StatusPill, Switch } from "../components/Controls";
import { AlertBanner, ModelProgressStrip, PaginatedList } from "../components/primitives";

const CARD = "rounded-[10px] border border-hairline bg-subtle";
const GLANCE_TONE = { red: "cloak-tone-err", amber: "cloak-tone-warn", green: "cloak-tone-ok", neutral: "bg-subtle border-hairline" } as const;
const DOT_TONE: Record<TrayTone, string> = { ready: "bg-ok", attention: "bg-warn", working: "bg-info", off: "bg-muted" };

const spendLine = (s: AppStateSnapshot) => {
  const { spentTodayMicroUsd: spent, reservedMicroUsd: pending } = s.spendSnapshot, { enabled, dailyLimitMicroUsd: lim } = s.spendPolicy;
  return spent <= 0 && pending <= 0 ? null : `Today: ${formatMicroUsd(spent)}${enabled && lim > 0 ? ` of ${formatMicroUsd(lim)}` : ""}${pending > 0 ? ` · ${formatMicroUsd(pending)} pending` : ""}`;
};

const ActionRow = ({ icon: Icon, title, subtitle, pill, dot, iconTone, onClick }: {
  icon: typeof MessageSquare; title: string; subtitle?: string; pill?: { text: string; tone: "green" | "amber" } | null; dot?: boolean; iconTone?: string; onClick: () => void;
}) => (
  <button type="button" onClick={onClick} className="group flex min-h-8 w-full items-center gap-2.5 rounded-[8px] px-2 py-1 text-left text-[12.5px] font-medium text-ink cursor-pointer transition-colors hover:bg-hover active:scale-[0.99]">
    <Icon aria-hidden="true" className={`h-3.5 w-3.5 shrink-0 ${iconTone ?? "text-sec group-hover:text-ink"}`} />
    <span className="min-w-0 flex-1">
      <span className="block truncate" title={title}>{title}</span>
      {subtitle && <span className="block truncate text-[10.5px] font-normal text-sec" title={subtitle}>{subtitle}</span>}
    </span>
    {dot && <span aria-hidden="true" className="h-1.5 w-1.5 shrink-0 rounded-full bg-info" />}
    {pill && <StatusPill tone={pill.tone}>{pill.text}</StatusPill>}
    {(pill || subtitle) && <ChevronRight aria-hidden="true" className="h-3 w-3 shrink-0 text-muted" />}
  </button>
);

function useTrayRead<T>(read: () => Promise<T>, apply: (result: T) => void) {
  return useGuardedAsync(async (isCurrent) => {
    const result = await read();
    if (isCurrent()) apply(result);
  });
}

export function TrayPanelWindow() {
  const [state, setState] = useState<AppStateSnapshot | null>(null), [apps, setApps] = useState<ConnectedAppDto[]>([]), [grants, setGrants] = useState<PermissionGrant[]>([]);
  const [pinned, setPinned] = useState<PinnedAppDto[]>([]), [activity, setActivity] = useState<ActivityEntryDto[]>([]), [phase3, setPhase3] = useState<Phase3RuntimeStatusDto | null>(null);
  const [llama, setLlama] = useState<ManagedLlamaStatusDto | null>(null), [catalog, setCatalog] = useState<GgufCatalogSnapshotDto | null>(null);
  const [choosingFor, setChoosingFor] = useState<string | null>(null), [problem, setProblem] = useState<string | null>(null), [showEndpoints, setShowEndpoints] = useState(false);
  const version = useAppVersion("0.11.6"), stateSeq = useSeqGuard(), { copiedKey, copy: copyText } = useCopyText();
  const [stateError, setStateError] = useState<string | null>(null);
  const [pauseTarget, setPauseTarget] = useState(false);

  const fail = (e: unknown) => setProblem(errText(e)), run = <T,>(p: Promise<T>, onOk?: (v: T) => void) => { setProblem(null); p.then(onOk, fail); };
  function acceptState(next: AppStateSnapshot) {
    stateSeq.invalidate();
    setStateError(null);
    setState(next);
  }
  async function readState() {
    const seq = stateSeq.next();
    setStateError(null);
    try {
      const next = await cloakIpc.getAppState();
      if (stateSeq.isCurrent(seq)) acceptState(next);
    } catch (error) {
      if (!stateSeq.isCurrent(seq)) return;
      setState(null);
      setStateError(errText(error) || "Status unavailable");
    }
  }
  const savePause = useGuardedAsync(async (isCurrent, paused: boolean) => {
    const seq = stateSeq.next();
    setPauseTarget(paused);
    try {
      const next = await cloakIpc.updateSettings({ doorPaused: paused });
      if (stateSeq.isCurrent(seq)) acceptState(next);
    } catch (error) {
      // A failed disk write can still change the running service.
      if (isCurrent()) {
        setState(null);
        void readState();
      }
      throw error;
    }
  });
  const connections = useTrayRead(
    () => Promise.all([cloakIpc.listConnectedApps(), cloakIpc.listPermissionGrants(), cloakIpc.getPinnedApps()]),
    ([connected, permissions, pins]) => { setApps(connected); setGrants(permissions); setPinned(pins); },
  );
  const recent = useTrayRead(cloakIpc.listRecentActivity, setActivity);
  const runtime = useTrayRead(cloakIpc.getPhase3RuntimeStatus, setPhase3);
  const managed = useTrayRead(cloakIpc.getManagedLlamaStatus, setLlama);
  const catalogRead = useTrayRead(cloakIpc.listGgufCatalog, setCatalog);
  const details = [connections, recent, runtime, managed, catalogRead];
  const failedDetails = details.filter((read) => read.error !== null);
  const refresh = useEffectEvent(() => {
    if (!savePause.busy) void readState();
    for (const read of details) void read.run();
  });
  const dismiss = async () => { setChoosingFor(null); setShowEndpoints(false); if (isTauriRuntime()) await cloakIpc.hideUtilityWindow("traypanel"); };

  const onListenerReady = useWindowReady("traypanel", 5, cloakIpc.windowReady);
  useTauriEvent(cloakIpc.onStateChanged, acceptState, onListenerReady);
  useTauriEvent(cloakIpc.onAppsChanged, connections.run, onListenerReady);
  useTauriEvent(cloakIpc.onActivityChanged, recent.run, onListenerReady);
  useTauriEvent(cloakIpc.onTorChanged, runtime.run, onListenerReady);
  const { downloads } = useModelDownloads(catalog, undefined, onListenerReady);
  useEffect(() => { if (choosingFor && !pinned.some((a) => a.id === choosingFor && a.cloud.kind === "chooseProvider")) setChoosingFor(null); }, [choosingFor, pinned]);
  useEffect(() => {
    if (isTauriRuntime()) refresh();
    return stateSeq.invalidate;
  }, [stateSeq]);
  useWindowFocus(refresh, () => { setChoosingFor(null); setShowEndpoints(false); });
  useWindowKeydown((e) => { if (e.key === "Escape") { e.preventDefault(); void dismiss(); } });

  const openMain = (screen: TrayScreen) => { dismiss().then(() => cloakIpc.openMainWindow(screen)).catch(fail); };
  const phase3Act = useAsyncAction(async (part: StopPart, action: "start" | "stop" = "start") => {
    setProblem(null);
    const res = await runPhase3DaemonOp(part, action);
    if (res.status) setPhase3(res.status);
    if (res.failed && !(part === "tor" ? res.status?.torStop : res.status?.vmStop)) setProblem(res.message);
  });
  const copyFlash = (key: string, text: string) => { void copyText(text, undefined, key); };

  const baseUrl = state ? `http://127.0.0.1:${state.doorPort}` : "", openaiUrl = `${baseUrl}/v1`, mcpUrl = `${baseUrl}/v1/context/mcp`;
  const torRunning = phase3?.torState === "running", torBooting = phase3?.torState === "bootstrapping" || phase3?.torState === "starting";
  const attention = phase3 ? firstStop(phase3) : null, modelStop = llama?.stop ?? null;
  const models = catalog?.models ?? [];
  const active = Object.values(downloads);
  const modelNames = Object.fromEntries(models.flatMap((m) => (m.unfiltered ? [[m.id, m.name], [m.unfiltered.id, "Unfiltered"]] : [[m.id, m.name]])));
  const runningModel = llama?.running ? (models.find((m) => m.id === llama.modelId) ?? null) : null;
  const modelDownloading = modelStop !== null && active.some((d) => d.modelId === modelStop.modelId);
  const cloudAllowed = state !== null && state.securityProfile !== "localOnly" && !state.offlineSessionEnforced, spent = state ? spendLine(state) : null, blockedEntry = activity.find((e) => e.status === "blocked");
  const liveGrants = state ? liveActiveGrants(grants, apps, state.doorPaused).length : 0;
  const connectionLabel = state?.doorPaused ? "External app requests blocked"
    : connections.error !== null ? "App count unavailable"
    : connections.busy ? "Checking apps…"
    : `${apps.length} ${apps.length === 1 ? "app" : "apps"} connected`;
  const hero = state && resolveIncognitoHero({
    doorPaused: state.doorPaused,
    doorState: state.door.state,
    port: state.doorPort,
    torRunning,
    torStarting: torBooting,
    needsAttention: attention !== null,
  });
  const statusLabel = !hero ? (stateError ? "Status unavailable" : "Loading…")
    : hero.tone === "off" ? "Endpoint closed"
    : hero.isOn && state?.door.state === "refused" && state.door.refusal.kind === "address" ? "Address unavailable"
    : hero.statusLabel;
  const modelSlot = resolveTrayModelSlot({
    running: Boolean(llama?.running),
    runningModelName: llama?.modelName,
    workingMemoryGb: runningModel?.workingMemoryGb ?? null,
    catalogLoaded: catalog !== null && llama !== null && state !== null,
    installedModelCount: models.filter((m) => m.installed).length,
    hasActiveDownload: active.length > 0,
    hasExternalLocalServer: Boolean(state?.localServerUrl?.trim()),
    hasModelStop: modelStop !== null,
  });
  const appsPill = resolveConnectedAppsPill(Boolean(state?.doorPaused), liveGrants);
  const availUpdate = state?.securityProfile === "privateCloud" && !state.offlineSessionEnforced && state.platform !== "linux" ? state.updateAvailable : null;
  const updateTitle = !state ? "Updates…" : state.platform === "linux" ? "Update Cloak Manually…"
    : availUpdate ? `Update Available v${availUpdate.replace(/^v/i, "")}` : "Check for Updates…";
  const allInfoCopy = `Cloak v${version}\nOpenAI: ${openaiUrl}\nAnthropic: ${baseUrl}\nContext MCP: ${mcpUrl}`;
  const copiedHost = copiedKey === "local-url";

  return (
    <div className="mx-auto flex h-full max-h-[600px] w-full max-w-[336px] flex-col overflow-hidden rounded-[14px] bg-card border border-strong shadow-[var(--shadow-float)]">
      <div className="min-h-0 flex-1 space-y-2 overflow-y-auto p-3">
        <div className={`space-y-2 rounded-[11px] border px-2.5 py-2 transition-colors ${showEndpoints ? "border-info/40 bg-info/10" : "border-hairline bg-subtle"}`}>
          <div className="flex w-full items-center gap-2">
            <button type="button" disabled={!hero} aria-expanded={!!hero && showEndpoints} onClick={() => setShowEndpoints((v) => !v)} title="Show Cloak Incognito endpoints and app configuration." className="flex min-w-0 flex-1 items-center gap-2.5 text-left cursor-pointer">
              <CloakTileLogo size={28} />
              <div className="min-w-0 flex-1">
                <p className="flex items-baseline gap-1.5 leading-tight">
                  <span className="truncate text-[13px] font-semibold text-ink">Cloak Incognito</span>
                  <span className="shrink-0 text-[10.5px] tabular-nums text-muted">v{version}</span>
                </p>
                <p className="mt-0.5 flex items-center gap-1.5 text-[11.5px]">
                  <span aria-hidden="true" className={`h-[7px] w-[7px] shrink-0 rounded-full ${DOT_TONE[hero?.tone ?? "off"]}`} />
                  <span role="status" className={`truncate ${hero?.tone === "attention" ? "text-warn" : "text-sec"}`}>{savePause.busy ? "Saving…" : statusLabel}</span>
                </p>
              </div>
            </button>
            {hero && <Switch
              checked={hero.isOn}
              disabled={!state || savePause.busy}
              label="Cloak Incognito"
              onChange={(on) => void savePause.run(!on)}
            />}
          </div>
          {stateError && <AlertBanner tone="err" title="Couldn’t load Incognito" actions={
            <button type="button" className="cloak-btn-secondary" onClick={() => void readState()}>Retry status</button>
          }><p dir="auto">{stateError}</p></AlertBanner>}
          {savePause.error !== null && <AlertBanner tone="err" title={pauseTarget ? "Couldn’t save pause" : "Couldn’t save resume"} actions={hero &&
            <button type="button" className="cloak-btn-secondary" onClick={() => void savePause.run(pauseTarget)}>{pauseTarget ? "Retry pause" : "Retry resume"}</button>
          }><p dir="auto">{savePause.error}</p><p dir="auto">{hero ? "The switch shows the current session." : "The current setting is unknown."}</p></AlertBanner>}
          <div className="flex items-center gap-1.5 border-t border-hairline pt-1.5">
            {hero && <button type="button" onClick={() => copyFlash("local-url", baseUrl)} title={`Copy ${baseUrl}`} aria-label={`Copy Cloak Incognito address ${hero.hostDisplay}`} className="inline-flex min-w-0 items-center gap-1.5 rounded-[6px] px-1.5 py-0.5 text-[11.5px] cursor-pointer hover:bg-hover select-text">
              {copiedHost ? <Check aria-hidden="true" className="h-3 w-3 shrink-0 text-ok" /> : <Copy aria-hidden="true" className="h-3 w-3 shrink-0 text-sec" />}
              <code className={`font-mono-cloak whitespace-nowrap ${copiedHost ? "text-ok" : "text-ink"}`}>{copiedHost ? "Copied" : hero.hostDisplay}</code>
            </button>}
            <div className="min-w-0 flex-1" />
            <button type="button" disabled={!cloudAllowed || phase3Act.busy} onClick={() => void phase3Act.run("tor", torRunning || torBooting ? "stop" : "start")} aria-label="Toggle Tor" aria-pressed={torRunning} title={!cloudAllowed ? (state?.offlineSessionEnforced ? "Tor is disabled while Offline is on." : "Tor is disabled in Local PC only mode.") : torRunning ? "Tor running — click to stop Tor." : "Start Tor."} className={`inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-full border transition-colors ${torRunning ? "border-purple-400/60 bg-purple-500/20 text-purple-300" : "border-hairline bg-subtle text-sec hover:text-ink"} ${!cloudAllowed ? "opacity-40 cursor-not-allowed" : "cursor-pointer"}`}>
              <svg viewBox="0 0 16 16" className="h-3.5 w-3.5" fill="none" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M8 3.5Q7.2 1.8 5.8 1M8 3.5Q8.8 1.8 10.2 1M8 3.5C9.9 4.5 13.4 6.7 13.4 9.9C13.4 13.1 10.9 15 8 15C5.1 15 2.6 13.1 2.6 9.9C2.6 6.7 6.1 4.5 8 3.5ZM8 4C5 7.7 5 12.5 8 14.9M8 4C11 7.7 11 12.5 8 14.9" /></svg>
            </button>
            <button type="button" onClick={() => run(dismiss().then(() => cloakIpc.toggleCommandWheel()))} aria-label="Command Wheel" title="Open Cloak Command Wheel (Alt+Shift+Space)" className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-full text-sec cursor-pointer hover:bg-hover hover:text-ink">
              <Compass aria-hidden="true" className="h-3.5 w-3.5" />
            </button>
            {hero && <button type="button" aria-expanded={showEndpoints} aria-label={showEndpoints ? "Hide Cloak Incognito endpoints" : "Show Cloak Incognito endpoints"} title="Show local endpoints and configure connected apps." onClick={() => setShowEndpoints((v) => !v)} className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-full text-sec cursor-pointer hover:bg-hover hover:text-ink">
              {showEndpoints ? <ChevronDown aria-hidden="true" className="h-3.5 w-3.5" /> : <ChevronRight aria-hidden="true" className="h-3.5 w-3.5" />}
            </button>}
          </div>
        </div>

        {hero && showEndpoints && (
          <section aria-label="Cloak Incognito endpoints" className={`${CARD} space-y-1 p-2`}>
            {([["openai", "OpenAI", openaiUrl, `Copy OpenAI endpoint: ${openaiUrl}`], ["anthropic", "Anthropic", baseUrl, `Copy Anthropic endpoint: ${baseUrl}`], ["mcp", "Local Context", mcpUrl, `Copy Local Context MCP endpoint: ${mcpUrl}`]] as const).map(([k, lbl, val, tip]) => (
              <button key={k} type="button" onClick={() => copyFlash(k, val)} title={tip} className="flex w-full items-center gap-1.5 rounded-[6px] px-1.5 py-1 text-left text-[11px] cursor-pointer hover:bg-hover">
                {copiedKey === k ? <Check aria-hidden="true" className="h-3 w-3 shrink-0 text-ok" /> : <Copy aria-hidden="true" className="h-3 w-3 shrink-0 text-sec" />}
                <span className="w-[74px] shrink-0 font-semibold text-sec">{lbl}</span>
                <code className="font-mono-cloak min-w-0 flex-1 truncate text-ink">{val}</code>
              </button>
            ))}
            <div className="flex items-center justify-between gap-2 border-t border-hairline pt-1.5 px-1.5">
              <p className="min-w-0 truncate text-[10.5px] text-sec">{connectionLabel}</p>
              <div className="flex shrink-0 items-center gap-1">
                <button type="button" onClick={() => copyFlash("versions", allInfoCopy)} title="Copy version and Cloak Incognito endpoints." className="cloak-btn-secondary px-2 py-0.5 text-[11px]">{copiedKey === "versions" ? "Copied" : "Copy all"}</button>
                <button type="button" onClick={() => openMain("apps")} title="Set up coding agents and manage connected apps." className="cloak-btn-secondary px-2 py-0.5 text-[11px]">Configure…</button>
              </div>
            </div>
          </section>
        )}

        {modelSlot.kind === "loading" && (
          <section aria-label="Local model loading" className={`${CARD} flex min-h-11 items-center gap-2 px-3 py-1.5`}>
            <span aria-hidden="true" className="h-2 w-2 shrink-0 rounded-full bg-info animate-pulse motion-reduce:animate-none" />
            <div className="min-w-0 flex-1"><p className="truncate text-[12px] font-medium" title={modelSlot.name}>{modelSlot.name}</p><p className="truncate text-[11px] text-sec">Loading into memory…</p></div>
          </section>
        )}
        {modelSlot.kind === "loaded" && (
          <section aria-label="Loaded local model" className={`${CARD} flex min-h-11 items-center gap-2 px-3 py-1.5`}>
            <MemoryStick aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-ok" />
            <div className="min-w-0 flex-1"><p className="truncate text-[12px] font-medium" title={modelSlot.name}>{modelSlot.name}</p><p className="truncate text-[11px] tabular-nums text-sec">{modelSlot.detail}</p></div>
            <button type="button" onClick={() => run(cloakIpc.stopManagedLlama(), setLlama)} className="cloak-btn-secondary shrink-0">Unload</button>
          </section>
        )}
        {modelSlot.kind === "emptyNeedsFirstModel" && (
          <div className={`${CARD} p-1`}>
            <ActionRow icon={ArrowDownCircle} iconTone="text-info" title="Download your first local model" subtitle="Runs offline on this device" onClick={() => openMain("local-models")} />
          </div>
        )}

        {cloudAllowed && state?.trayCreditGlance && (
          <section aria-label="Cloud credit status" className={`flex flex-wrap items-start justify-between gap-2 rounded-[10px] border px-3 py-2 text-[11.5px] ${GLANCE_TONE[state.trayCreditGlance.tone] ?? GLANCE_TONE.neutral}`}>
            <div className="min-w-0 flex-1 space-y-0.5"><p className="font-semibold leading-snug break-words text-ink">{state.trayCreditGlance.headline}</p><p className="text-[11px] leading-snug break-words text-sec">{state.trayCreditGlance.detail}</p></div>
            {state.trayCreditGlance.actionLabel && <button type="button" onClick={() => openMain("cloud")} className="cloak-btn-secondary shrink-0 px-2 py-0.5 text-[11px]">{state.trayCreditGlance.actionLabel}</button>}
          </section>
        )}
        {pinned.length > 0 && (
          <section aria-labelledby="traypanel-pinned" className={`${CARD} px-3 py-1.5`}>
            <h2 id="traypanel-pinned" className="text-[11.5px] font-semibold leading-6 text-sec">Private Cloud</h2>
            <PaginatedList items={pinned} className="" footerClassName="pb-1.5 pt-1" renderItem={(app) => (
              <li key={app.id}>
                <div className="flex min-h-10 items-center gap-2 py-1">
                  <div className="min-w-0 flex-1"><p className="truncate text-[12.5px] font-medium" title={app.name}>{app.name}</p>{app.cloud.kind === "switch" && <p className="truncate text-[11px] text-sec" title={app.cloud.detail}>{app.cloud.detail}</p>}</div>
                  {app.cloud.kind === "switch" ? <Switch checked={app.cloud.enabled} disabled={!app.cloud.canSwitch} label={`Private cloud for ${app.name}`} onChange={(on) => run(cloakIpc.setPinnedAppCloud(app.id, on, null))} /> : <button type="button" aria-expanded={choosingFor === app.id} aria-label={`Choose a private cloud provider for ${app.name}`} onClick={() => setChoosingFor(choosingFor === app.id ? null : app.id)} className="cloak-btn-secondary shrink-0">{choosingFor === app.id ? "Cancel" : "Choose provider…"}</button>}
                </div>
                {app.cloud.kind === "chooseProvider" && choosingFor === app.id && <div className="flex flex-wrap gap-1.5 pb-2">{app.cloud.providers.map((route) => <button key={route} type="button" onClick={() => { setChoosingFor(null); run(cloakIpc.setPinnedAppCloud(app.id, true, route)); }} className="cloak-btn-secondary">{DOOR_ROUTE_META[route].shortLabel}</button>)}</div>}
              </li>
            )} />
          </section>
        )}
        {attention && (
          <AlertBanner tone="warn" title={attention.stop.title} actions={attention.stop.startAgain && <button type="button" disabled={phase3Act.busy} onClick={() => void phase3Act.run(attention.part)} className="cloak-btn-secondary inline-flex items-center gap-1.5"><Play aria-hidden="true" className="h-3 w-3" />{phase3Act.busy ? "Starting…" : "Start Again"}</button>}>
            <p className="text-sec">{attention.stop.remedy}</p>
          </AlertBanner>
        )}
        {modelStop && (
          <AlertBanner tone="warn" title={modelStop.title} actions={<button type="button" disabled={modelDownloading} onClick={() => run(cloakIpc.downloadGgufModel(modelStop.modelId).then(() => cloakIpc.getManagedLlamaStatus()), setLlama)} className="cloak-btn-secondary">{modelFixTitle(modelStop.fix, modelDownloading)}</button>}>
            <p className="text-sec">{modelStop.remedy}</p>
          </AlertBanner>
        )}
        {active.map((d) => (
          <section key={d.modelId} className={`${CARD} px-3 py-2`}>
            <ModelProgressStrip phase={d.phase} downloadedBytes={d.downloadedBytes} totalBytes={d.totalBytes} label={[downloadWord(d.phase), modelNames[d.modelId]].filter(Boolean).join(" ")} onCancel={() => run(cloakIpc.cancelGgufDownload(d.modelId))} />
          </section>
        ))}

        <nav aria-label="Cloak quick actions" className="border-t border-hairline pt-1.5 space-y-0.5">
          <ActionRow icon={MessageSquare} title="Open Chat" onClick={() => openMain("chat")} />
          <ActionRow icon={Laptop} title="Local" onClick={() => openMain("local")} />
          {cloudAllowed && <ActionRow icon={CreditCard} title="Cloud AI" onClick={() => openMain("cloud")} />}
          <ActionRow icon={Briefcase} title="Work" onClick={() => openMain("local-work")} />
          <ActionRow icon={Cable} title="Connected Apps" pill={appsPill} onClick={() => openMain("apps")} />
          <ActionRow icon={Lock} title="Private Funds" onClick={() => openMain("privateFunds")} />
        </nav>

        {spent && <p className="px-2 text-[11px] tabular-nums break-words text-sec">{spent}</p>}
        {blockedEntry && (() => { const blockedText = `Blocked ${blockedEntry.secretKinds[0] ?? "secret"} from ${blockedEntry.appName}`; return <section aria-label="Blocked secret alert" className={`${CARD} flex items-center gap-2 px-3 py-2`}><ShieldAlert aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-err" /><p className="min-w-0 flex-1 truncate text-[12px] font-medium" title={blockedText}>{blockedText}</p><button type="button" onClick={() => openMain("apps")} className="shrink-0 text-[11.5px] font-medium text-info cursor-pointer hover:underline">Inspect</button></section>; })()}

        <div className="border-t border-hairline pt-1.5 space-y-0.5">
          <ActionRow icon={ArrowDownCircle} iconTone={availUpdate ? "text-info" : undefined} dot={Boolean(availUpdate)} title={updateTitle} onClick={() => openMain("updates")} />
          <ActionRow icon={Settings} title="Settings…" onClick={() => openMain("settings")} />
          <ActionRow icon={Power} title="Quit Cloak" onClick={() => run(cloakIpc.quitApp())} />
        </div>
        {failedDetails.length > 0 && <AlertBanner tone="err" title="Some tray details couldn’t load" actions={
          <button type="button" className="cloak-btn-secondary" onClick={() => failedDetails.forEach((read) => void read.run())}>Retry details</button>
        }><p dir="auto">{failedDetails[0].error}</p></AlertBanner>}
        {problem && <p role="alert" title={problem} className="px-2 text-[11px] text-err [overflow-wrap:anywhere]">{problem}</p>}
      </div>
    </div>
  );
}
