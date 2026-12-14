import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { ArrowUpRight, BookOpen, CheckCircle2, Copy, Download, FileCode2, FolderOpen, FolderPlus, Gauge, HardDrive, Hash, Link2, MessageSquare, Pause, Pin, Play, RefreshCw, Search, Server, ShieldAlert, ShieldCheck, Square, Trash2, X } from "lucide-react";
import { FREE_MEMORY_OPTS, RESPONSE_EFFORT_META, formatRelativeTime, type AppStateSnapshot, type CrossSeedRepoMatchDto, type CrossSeedScanResultDto, type DiscoveredLocalServerDto, type DiscoveredModelRootDto, type EncryptedKvCacheStatusDto, type EvaluatedMatrixModelDto, type ExtendedEvalSummaryDto, type FreeMemory, type GgufCatalogSnapshotDto, type GgufModelStatusDto, type HfRepoInspectionDto, type HfSearchResponseDto, type LocalTorrentInspectDto, type ManagedLlamaStatusDto, type ModelArtifactDto, type ModelDownloadProgressEvent, type ModelShareStatusDto, type ModelUpdateInfoDto, type OfflineReadinessReportDto, type OpenFaceBrowseResponseDto, type OpenFaceSelectionDto, type OpenFaceSnapshotSyncDto, type PinnedArtifactStoreDto, type PirateFaceHomeDto, type PirateFaceLookupDto, type PlatformIsolationPostureDto, type ProfileComparisonReportDto, type RagFolderDto, type RagHitDto, type RagIndexSize, type ResponseEffort, type RewordingModelDto, type Sha256ProvenanceResponseDto, type UnfilteredAdapterDto, type UserModelOverridesReportDto } from "../types/cloak";
import { downloadWord, errText, formatBytes, formatBytesProgress, formatGbValue, formatGib, formatInt } from "../lib/format";
export { downloadWord, formatBytesProgress } from "../lib/format";
import { useKeyedAsync, usePolling, useTauriEvent } from "../lib/hooks";
import { cloakIpc, isTauriRuntime, pickFolderDialog, pickLocalFile, plural } from "../lib/ipc";
import { fileManagerLabel } from "../lib/platform";
import { MODEL_CANDIDATES, candidateResources } from "../lib/modelCandidates";
import { endangeredRescueHint, evaluateSwarmPosture, friendlySwarmError, groupGgufQuantOptions, seederClarityLabel, selectedDownloadBytes } from "../lib/swarmClient";
import { ConfirmModal, Disclosure, ExternalBrowserConfirmModal, Modal, SegmentedControl, StatusPill } from "../components/Controls";
import { OutsideLink } from "../components/Feedback";
import { AlertBanner, CollapsiblePills, ConfirmActionBar, CopyButton, FormRow, ProgressBar, SectionCard, ShowMoreFooter, SubtlePanel, ToggleRow } from "../components/primitives";

const STANDARD_SERVERS = ["Ollama", "LM Studio", "llama-server", "Splash", "Jan"];
const ROLE_LABELS: Record<string, string> = { everyday: "Everyday", fastSmall: "Fast & small", codingTools: "Coding & tools", specialist: "Specialist" };
const GGUF_BADGE: Record<string, string> = { vision: "Vision", audio: "Audio", embeddings: "Embeddings", decision: "Decision", speculative: "Speculative", moe: "MoE" };
const CHECK_OUTCOME: Record<string, string> = { passed: "Passed", failed: "Failed", skipped: "Skipped" };
const TRANSFER_PHASE: Record<string, string> = { checking: "Checking…", starting: "Starting…", downloading: "Downloading", verifying: "Verifying…", stopping: "Stopping…", seeding: "Sharing", completed: "Completed", failed: "Failed", cancelled: "Cancelled", stopped: "Stopped" };
const HEALTH_LABEL: Record<string, string> = { endangered: "Low availability", vulnerable: "Limited peers", healthy: "Available" };
const hostPort = (u: string) => { try { return new URL(u).host; } catch { return u; } };

const ProgressBarRow = ({ label, word, bytes, total, paused }: { label: string; word: string; bytes: number; total: number; paused: boolean }) => (
  <div className="flex min-w-0 w-full sm:min-w-[200px] flex-1 items-center gap-3 text-[11.5px] tabular-nums text-sec">
    <ProgressBar percent={(bytes / Math.max(total, 1)) * 100} label={label} tone={paused ? "warn" : "ok"} className="flex-1" />
    <span className="shrink-0">{word} · {formatBytesProgress(bytes, total)}</span>
  </div>
);
const InlineExternalLink = ({ href, text, label, className = "" }: { href: string; text: string; label?: string; className?: string }) => {
  const [confirmUrl, setConfirmUrl] = useState<string | null>(null);
  return <><a href={href} target="_blank" rel="noreferrer" aria-label={label} title={href} onClick={(e) => { if (/^https?:\/\//i.test(href)) { e.preventDefault(); setConfirmUrl(href); } }} className={`inline-flex items-center gap-0.5 text-[11px] text-sec underline-offset-2 hover:underline break-all ${className}`}>{text}<ArrowUpRight aria-hidden="true" className="h-3 w-3 shrink-0" /></a><ExternalBrowserConfirmModal url={confirmUrl} onClose={() => setConfirmUrl(null)} /></>;
};
const HfLink = ({ repo, label, className = "" }: { repo: string; label: string; className?: string }) => <InlineExternalLink href={`https://huggingface.co/${repo}`} text={repo} label={label} className={`font-mono-cloak ${className}`} />;
const PauseCancel = ({ name, onPause, onCancel }: { name: string; onPause: () => void; onCancel: () => void }) => (<><button type="button" aria-label={`Pause ${name}`} onClick={onPause} className="cloak-btn-secondary inline-flex items-center gap-1"><Pause aria-hidden="true" className="h-3 w-3" />Pause</button><button type="button" aria-label={`Cancel ${name}`} onClick={onCancel} className="cloak-btn-secondary inline-flex items-center gap-1"><X aria-hidden="true" className="h-3.5 w-3.5" />Cancel</button></>);
const SettingRow = ({ title, subtitle, children }: { title: string; subtitle: string; children: ReactNode }) => <div className="flex flex-wrap items-center justify-between gap-3"><div className="min-w-0 flex-1"><p className="text-[13px] font-medium">{title}</p><p className="mt-0.5 min-w-0 truncate text-[12px] text-sec" title={subtitle}>{subtitle}</p></div><div className="w-[300px] max-w-full">{children}</div></div>;

export function LocalModelsView({ state, localServers, onRefreshServers, onStateUpdated, onOpenLocalChat, onAnnounce, embedded = false }: {
  state: AppStateSnapshot; localServers: DiscoveredLocalServerDto[]; onRefreshServers: () => Promise<DiscoveredLocalServerDto[]>;
  onStateUpdated: (next: AppStateSnapshot) => void; onOpenLocalChat: () => void; onAnnounce: (msg: string) => void; embedded?: boolean;
}) {
  const [lastScannedAt, setLastScannedAt] = useState<string | null>(null), [disc, setDisc] = useState({ more: false, candidates: false, advanced: false });
  const [catalog, setCatalog] = useState<GgufCatalogSnapshotDto | null>(null), [loading, setLoading] = useState(true), [llama, setLlama] = useState<ManagedLlamaStatusDto | null>(null);
  const [progress, setProgress] = useState<Record<string, ModelDownloadProgressEvent>>({}), [cancelling, setCancelling] = useState<{ id: string; name: string } | null>(null);
  const [rewording, setRewording] = useState<RewordingModelDto | null>(null), [updates, setUpdates] = useState<Record<string, ModelUpdateInfoDto>>({});
  const [updateState, setUpdateState] = useState(""), checkSeq = useRef(0);
  const [matrixAdded, setMatrixAdded] = useState<EvaluatedMatrixModelDto[]>([]), [matrixMsg, setMatrixMsg] = useState<string | null>(null), autoCheckedRef = useRef(false);
  const [meta, setMeta] = useState<{ rec: string[]; pin: string[]; ovr: UserModelOverridesReportDto | null; kv: EncryptedKvCacheStatusDto | null }>({ rec: [], pin: [], ovr: null, kv: null });
  const catOp = useKeyedAsync(), srvOp = useKeyedAsync(), rewOp = useKeyedAsync();

  const refreshCatalog = useCallback(async () => {
    try {
      const [e, l] = await Promise.all([cloakIpc.getLocalModelsEnhanced(), cloakIpc.getManagedLlamaStatus()]);
      const activeSet = new Set(e.catalog.activeDownloads ?? []);
      setCatalog(e.catalog); setLlama(l); setMeta({ rec: e.recommendedModelIds ?? [], pin: e.pinnedModelIds ?? [], ovr: e.userOverrides ?? null, kv: e.kvCache ?? null });
      setProgress((prev) => {
        let changed = false; const next = { ...prev };
        for (const [id, ev] of Object.entries(prev)) {
          if (["complete", "paused", "cancelled", "failed"].includes(ev.phase) && activeSet.has(id)) { delete next[id]; changed = true; }
        }
        return changed ? next : prev;
      });
      catOp.clearError();
    } catch (err) { catOp.setError(errText(err)); } finally { setLoading(false); }
  }, []);
  const refreshRewording = useCallback(async () => { try { setRewording(await cloakIpc.getRewordingModel()); } catch (err) { rewOp.setError(errText(err)); } }, []);
  useEffect(() => { void Promise.all([onRefreshServers(), refreshCatalog(), refreshRewording()]).then(() => setLastScannedAt(new Date().toLocaleTimeString()), (e) => srvOp.setError(errText(e))); }, [onRefreshServers, refreshCatalog, refreshRewording]);
  useTauriEvent(cloakIpc.onModelDownloadProgress, (ev) => { setProgress((p) => ({ ...p, [ev.modelId]: ev })); if (ev.phase !== "downloading" && ev.phase !== "verifying") { void refreshRewording(); void refreshCatalog(); } });

  const allModels = (catalog?.models ?? []).filter((m) => m.installed || m.isUserOverride || m.filename.toLowerCase().endsWith(".gguf"));
  const pinSet = new Set(meta.pin), recSet = new Set(meta.rec), isPinned = (m: GgufModelStatusDto) => Boolean(m.pinned || pinSet.has(m.id));
  const fitsMem = (m: GgufModelStatusDto) => catalog?.memoryGb == null || catalog.memoryGb >= m.needsMemoryGb;
  const sortAvailable = (list: GgufModelStatusDto[]) => [...list].sort((a, b) => {
    const ap = a.id === "qwen4-35b-a3b-ud-q3" && fitsMem(a) ? 0 : 1, bp = b.id === "qwen4-35b-a3b-ud-q3" && fitsMem(b) ? 0 : 1;
    return ap - bp;
  });
  const installedModels = allModels.filter((m) => m.installed), availableAll = allModels.filter((m) => !m.installed);
  const availableMain = sortAvailable(availableAll.filter((m) => m.role !== "specialist" || isPinned(m)));
  const specialistModels = availableAll.filter((m) => m.role === "specialist" && !isPinned(m));
  const canCheckUpdates = state.securityProfile === "privateCloud" && !state.offlineSessionEnforced, activeDl = new Set<string>(catalog?.activeDownloads ?? []);
  const installedIds = installedModels.filter(m => !m.isUserOverride).map(m => m.id).sort().join("\n");
  useEffect(() => {
    setUpdates({});
    setUpdateState("");
    return () => { checkSeq.current++; };
  }, [canCheckUpdates, installedIds]);
  const runUpdateCheck = useCallback((announceResult: boolean) => {
    if (!canCheckUpdates || !installedIds) return;
    void catOp.run("updates", async () => {
      const seq = ++checkSeq.current;
      setUpdates({});
      setUpdateState("");
      const reports = await cloakIpc.checkLocalModelUpdates().catch(() => null);
      if (seq !== checkSeq.current) return;
      let text = "Check failed · Try again";
      if (reports) {
        const map: Record<string, ModelUpdateInfoDto> = {};
        for (const u of reports) if (u.updateAvailable) {
          map[u.modelId] = { ...u, deltaBytes: u.deltaBytes + (map[u.modelId]?.deltaBytes ?? 0) };
        }
        setUpdates(map);
        const count = Object.keys(map).length;
        const incomplete = !reports.length || reports.some(u => !u.upstreamSha256);
        text = count ? `Publisher changes (${count})` : incomplete ? "Check incomplete" : "No changes reported";
        if (incomplete) text += " · Some publisher file hashes unavailable";
      }
      setUpdateState(text);
      if (announceResult) onAnnounce(text);
    });
  }, [canCheckUpdates, installedIds, onAnnounce]);
  useEffect(() => {
    if (!loading && canCheckUpdates && installedIds && !autoCheckedRef.current) { autoCheckedRef.current = true; runUpdateCheck(false); }
  }, [loading, canCheckUpdates, installedIds, runUpdateCheck]);
  const refreshMatrixList = () => void catOp.run("matrix", async () => {
    const started = performance.now(), known = allModels.map((m) => m.id);
    setMatrixMsg(null);
    const res = await cloakIpc.refreshModelMatrix(known).catch(() => null);
    const elapsed = performance.now() - started;
    if (elapsed < 450) await new Promise((r) => window.setTimeout(r, 450 - elapsed));
    if (res) {
      const addedSet = new Set(res.addedModelIds);
      setMatrixAdded(res.resolution.allowedModels.filter(m => addedSet.has(m.model.id)));
    }
    const msg = res?.status === "offline" ? "Offline · Using local list"
      : res?.status === "upToDate" ? "List unchanged"
      : res?.status === "updated" ? "List updated" : "Refresh unavailable · Using local list";
    setMatrixMsg(msg);
    onAnnounce(msg);
  });
  for (const k of catOp.busyKeys) if (k.startsWith("dl:")) activeDl.add(k.slice(3));
  for (const [id, ev] of Object.entries(progress)) ev.phase === "downloading" || ev.phase === "verifying" ? activeDl.add(id) : ["complete", "paused", "cancelled", "failed"].includes(ev.phase) && activeDl.delete(id);
  const anyDownloading = allModels.some((m) => activeDl.has(m.id)), unfilteredModel = allModels.find((m) => m.unfiltered) ?? null;
  const builtInToStart = allModels.find((m) => m.recommended && m.installed) ?? allModels.find((m) => m.installed) ?? null, canUseBuiltIn = Boolean(llama?.running) || builtInToStart !== null;
  const llamaBusy = catOp.isBusy("llama"), kvBusy = catOp.isBusy("kv"), adapterBusy = catOp.isBusy("adapter");
  const llamaStop = llama?.stop ?? null, repairModel = llamaStop?.fix === "repair" && !catOp.isBusy(`dl:${llamaStop.modelId}`) ? (allModels.find((m) => m.id === llamaStop.modelId) ?? null) : null;

  const pauseById = (id: string, label: string, onErr: (e: string) => void) => void cloakIpc.pauseGgufDownload(id).then((ok) => ok && onAnnounce(`Paused ${label}`), (e) => onErr(errText(e)));
  const clearProg = (id: string) => setProgress((p) => { if (!(id in p)) return p; const n = { ...p }; delete n[id]; return n; });
  const downloadModel = (m: GgufModelStatusDto) => { clearProg(m.id); void catOp.run(`dl:${m.id}`, async () => { try { if ((await cloakIpc.downloadGgufModel(m.id)).installed) onAnnounce(`Downloaded and checked ${m.name}`); } finally { await refreshCatalog(); } }); };
  const downloadAdapter = (m: GgufModelStatusDto) => { if (m.unfiltered) clearProg(m.unfiltered.id); void catOp.run("adapter", async () => { try { if ((await cloakIpc.downloadUnfilteredAdapter(m.id)).installed) onAnnounce("Downloaded and checked the Unfiltered adapter"); } finally { await refreshCatalog(); } }); };
  const startLlama = (m: GgufModelStatusDto) => void catOp.run("llama", async () => { try { const st = await cloakIpc.startManagedLlama(m.id); setLlama(st); onStateUpdated(await cloakIpc.getAppState()); await onRefreshServers(); onAnnounce(st.summary); } catch (err) { const st = await cloakIpc.getManagedLlamaStatus(); setLlama(st); if (!st.stop) throw err; } });
  const stopLlama = () => void catOp.run("llama", async () => { setLlama(await cloakIpc.stopManagedLlama()); await onRefreshServers(); onAnnounce("Stopped the local model"); });

  const renderUnfiltered = (model: GgufModelStatusDto, a: UnfilteredAdapterDto) => {
    const active = adapterBusy || activeDl.has(a.id), prog = active ? progress[a.id] : undefined, bytes = prog?.downloadedBytes ?? a.downloadedBytes, size = formatBytes(a.totalBytes);
    const status = active ? `${downloadWord(prog?.phase)} · ${formatBytes(bytes)} of ${size}` : a.installed ? `Adapter downloaded · ${size}` : a.downloadedBytes > 0 ? `Paused · ${formatBytes(bytes)} of ${size}` : state.unfilteredLocal ? `Adapter needed · ${size}` : `${size} download`;
    return (
      <ToggleRow title="Unfiltered" checked={state.unfilteredLocal} description={<>Removes refusals, about 1.5% less accurate. Applies from its next start.<span className="block tabular-nums">{status} · <HfLink repo={a.repo} label="View the Unfiltered adapter on Hugging Face" /></span></>}
        badge={active ? <button type="button" aria-label="Pause the Unfiltered adapter" onClick={() => pauseById(a.id, "the Unfiltered adapter", catOp.setError)} className="cloak-btn-secondary inline-flex items-center gap-1"><Pause aria-hidden="true" className="h-3 w-3" />Pause</button> : state.unfilteredLocal && !a.installed ? <button type="button" aria-label={`${a.downloadedBytes > 0 ? "Continue" : "Download"} the Unfiltered adapter`} onClick={() => downloadAdapter(model)} className="cloak-btn-secondary inline-flex items-center gap-1.5"><Download aria-hidden="true" className="h-3.5 w-3.5" />{a.downloadedBytes > 0 ? "Continue" : "Download"}</button> : undefined}
        onChange={(on) => void catOp.run("unfiltered", async () => { onStateUpdated(await cloakIpc.updateSettings({ unfilteredLocal: on })); if (on && !a.installed && !adapterBusy) downloadAdapter(model); })} />
    );
  };

  const renderModelCard = (model: GgufModelStatusDto) => {
    const running = llama?.running && llama.modelId === model.id, selected = model.installed && state.localServerUrl === null && state.defaultModel === model.name;
    const downloading = activeDl.has(model.id), deleting = catOp.isBusy(`del:${model.id}`), prog = downloading ? progress[model.id] : undefined;
    const paused = !model.installed && !downloading && (Boolean(model.hasPartials) || model.downloadedBytes > 0), bytes = prog?.downloadedBytes ?? model.downloadedBytes, word = downloadWord(paused ? "paused" : prog?.phase);
    const pinned = isPinned(model), update = updates[model.id], ggufBadges = (model.ggufCapabilities ?? []).filter((c) => c in GGUF_BADGE);
    const deleteModel = () => void catOp.run(`del:${model.id}`, async () => { await cloakIpc.deleteGgufModel(model.id); setProgress((p) => { const n = { ...p }; delete n[model.id]; return n; }); await refreshCatalog(); onAnnounce(`Deleted ${model.name} from this PC`); });
    const chatWithModel = () => void catOp.run(`chat:${model.id}`, async () => { onStateUpdated(await cloakIpc.setLocalServer(null, model.name)); onAnnounce(`Using built-in model ${model.name}`); onOpenLocalChat(); });
    const runnable = Boolean(catalog?.llamaServerAvailable) && model.filename.toLowerCase().endsWith(".gguf");
    return (
      <div key={model.id} className={`rounded-[8px] p-3.5 space-y-2.5 border ${running || selected ? "bg-subtle border-strong" : "bg-card border-hairline"}`}>
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="min-w-0 flex-1 space-y-1">
            <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
              <span className="text-[11px] font-semibold uppercase tracking-[0.05em] text-muted">{ROLE_LABELS[model.role] ?? model.role}</span><span className="text-[13.5px] font-semibold [overflow-wrap:anywhere]" title={[model.quant, model.sha256Prefix ? `SHA-256: ${model.sha256Prefix}` : ""].filter(Boolean).join(" · ") || undefined}>{model.name}</span>
              {(model.recommended || model.hardwareRecommended || recSet.has(model.id)) && <span className="text-[11px] font-medium text-ok">Recommended</span>}{model.isUserOverride && <span className="rounded bg-subtle px-1.5 py-0.5 text-[10.5px] font-medium text-sec" title="From custom model list">Custom</span>}
              {update?.updateAvailable && <StatusPill tone="amber">Update available{update.deltaBytes > 0 && " · " + formatBytes(update.deltaBytes)}</StatusPill>}{catalog?.memoryGb != null && catalog.memoryGb < model.needsMemoryGb && <span className="inline-flex" title="Needs more memory than this PC has"><StatusPill tone="amber">Needs {formatGbValue(model.needsMemoryGb)} RAM</StatusPill></span>}{running && <StatusPill tone="green" icon={<CheckCircle2 aria-hidden="true" className="h-3 w-3" />}>Running</StatusPill>}
            </div>
            {!model.isUserOverride && <p className="text-[11.5px] text-sec [overflow-wrap:anywhere]" title={[model.quant, model.sha256Prefix ? `SHA-256: ${model.sha256Prefix}` : ""].filter(Boolean).join(" · ") || undefined}><HfLink repo={model.repo} label={`View ${model.name} on Hugging Face`} /></p>}
          </div>
          <div className="flex shrink-0 flex-wrap items-center gap-1.5">
            <button type="button" disabled={catOp.isBusy(`pin:${model.id}`)} aria-label={`${pinned ? "Unpin" : "Pin"} ${model.name}`} title={pinned ? "Unpin favorite" : "Pin to top"} onClick={() => void catOp.run(`pin:${model.id}`, async () => { const next = await cloakIpc.togglePinLocalModel(model.id); setMeta((p) => ({ ...p, pin: next })); onAnnounce(`${next.includes(model.id) ? "Pinned" : "Unpinned"} ${model.name}`); await refreshCatalog(); })} className={`cloak-btn-secondary inline-flex items-center gap-1 ${pinned ? "border-strong text-ink" : ""}`}><Pin aria-hidden="true" className="h-3 w-3" />{pinned ? "Pinned" : "Pin"}</button>
            {model.installed ? <>
              <button type="button" aria-label={`Chat with ${model.name}`} disabled={!runnable || catOp.isBusy(`chat:${model.id}`)} title={catalog?.llamaServerAvailable ? `Select ${model.name} and start a Local Chat.` : "Engine unavailable"} onClick={chatWithModel} className="cloak-btn-primary inline-flex items-center gap-1"><MessageSquare aria-hidden="true" className="h-3 w-3" />Chat</button>
              {running ? <button type="button" disabled={llamaBusy} onClick={stopLlama} className="cloak-btn-secondary inline-flex items-center gap-1"><Square aria-hidden="true" className="h-3 w-3" />Stop</button> : <button type="button" aria-label={`Start ${model.name}`} disabled={llamaBusy || !runnable} title={catalog?.llamaServerAvailable ? "Start this model in the background" : "Engine unavailable"} onClick={() => startLlama(model)} className="cloak-btn-secondary inline-flex items-center gap-1"><Play aria-hidden="true" className="h-3 w-3" />Start</button>}
              <button type="button" disabled={deleting || running} aria-label={`Delete ${model.name}`} title={running ? "Stop the model before deleting it" : "Delete from this PC"} onClick={deleteModel} className="cloak-btn-secondary inline-flex items-center gap-1"><Trash2 aria-hidden="true" className="h-3.5 w-3.5" />{deleting ? "Deleting…" : "Delete"}</button>
            </> : downloading ? (
              <PauseCancel name={model.name} onPause={() => pauseById(model.id, model.name, catOp.setError)} onCancel={() => setCancelling(model)} />
            ) : (
              <>
                <button type="button" aria-label={`${paused ? "Continue" : "Download"} ${model.name}`} disabled={anyDownloading} onClick={() => downloadModel(model)} className="cloak-btn-primary inline-flex items-center gap-1.5">
                  <Download aria-hidden="true" className="h-3.5 w-3.5" />{model.downloadedBytes > 0 ? "Continue" : "Download"}
                </button>
                {paused && <button type="button" disabled={deleting} aria-label={`Cancel ${model.name}`} onClick={deleteModel} className="cloak-btn-secondary inline-flex items-center gap-1"><Trash2 aria-hidden="true" className="h-3.5 w-3.5" />{deleting ? "Cancelling…" : "Cancel"}</button>}
              </>
            )}
          </div>
        </div>
        <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5 text-[11.5px]">
          {!model.installed && (downloading || paused) ? <ProgressBarRow label={`${word} ${model.name}`} word={word} bytes={bytes} total={model.totalBytes} paused={paused} /> : <div className="flex flex-wrap items-center gap-4 tabular-nums text-sec"><span className="inline-flex items-center gap-1"><HardDrive aria-hidden="true" className="h-3.5 w-3.5" />Download: <strong>{formatGbValue(model.downloadGb)}</strong></span><span>Memory: <strong>{formatGbValue(model.workingMemoryGb)}</strong></span><span>Tested context: <strong>{model.testedContext}</strong></span></div>}
          <div className="flex flex-wrap items-center gap-1.5">
            {ggufBadges.map((c) => <span key={`gguf-${c}`} className={`rounded-full px-2 py-0.5 text-[11px] font-medium ${c === "vision" || c === "audio" ? "bg-ok-bg text-ok" : "bg-subtle border border-hairline text-ink"}`}>{GGUF_BADGE[c]}</span>)}
            {model.hasVisionMmproj && !ggufBadges.includes("vision") && <span className="rounded-full bg-ok-bg px-2 py-0.5 text-[11px] font-medium text-ok">Vision</span>}
            {(() => { const shown = new Set([...ggufBadges.map((c) => GGUF_BADGE[c].toLowerCase()), ...(model.hasVisionMmproj ? ["vision"] : [])]); return <CollapsiblePills items={model.capabilities.filter((c) => !shown.has(c.trim().toLowerCase()))} limit={4} className="flex flex-wrap items-center gap-1.5" pillClassName="max-w-[200px] truncate rounded-full bg-hover px-2 py-0.5 text-[11px] font-medium text-sec" />; })()}
          </div>
        </div>
      </div>
    );
  };

  return (
    <div className={`${embedded ? "space-y-5" : "mx-auto max-w-[860px] space-y-5 pb-8"} select-text`}>
      {!embedded && <header className="space-y-1"><h1 className="text-[22px] font-semibold tracking-tight">Local Models</h1></header>}
      <SectionCard headingId="gguf-catalog-heading" title="Built-in Models"
        subtitle={[catalog?.gpuBackend ?? "Detecting GPU…", catalog?.memoryGb != null ? `${catalog.memoryGb} GB RAM` : null, catalog?.freeDiskBytes != null ? `${formatGib(catalog.freeDiskBytes)} free` : null, catalog?.llamaServerAvailable ? "Engine ready" : null].filter(Boolean).join(" · ")}
        badge={catalog && !catalog.llamaServerAvailable ? <StatusPill tone="amber">Engine unavailable</StatusPill> : undefined}
        className="p-5 space-y-4" actions={
        <button type="button" disabled={!canCheckUpdates || !installedIds || catOp.isBusy("updates")}
          title="Compare the publisher’s files on Hugging Face with the versions in this Cloak release."
          onClick={() => runUpdateCheck(true)} className="cloak-btn-secondary inline-flex items-center gap-1">
          <RefreshCw aria-hidden="true" className={`h-3 w-3 ${catOp.isBusy("updates") ? "animate-spin" : ""}`} />{catOp.isBusy("updates") ? "Checking…" : "Check Updates"}
        </button>
      }>
        {llama && (
          <SubtlePanel className="flex min-h-[54px] items-center justify-between gap-3 px-3.5 py-2.5 text-[12.5px]">
            <div className="flex items-center gap-2 min-w-0"><span aria-hidden="true" className={`h-2 w-2 shrink-0 rounded-full ${llamaStop ? "bg-warn" : llama.running ? "bg-ok" : "bg-muted"}`} />{llamaStop ? <p className="min-w-0 leading-4 line-clamp-2" title={`${llamaStop.title} ${llamaStop.remedy}`}><span className="font-medium">{llamaStop.title}</span> <span className="text-sec">{llamaStop.remedy}</span></p> : <span className="min-w-0 truncate" title={llama.summary}>{llama.summary}</span>}</div>
            <div className="flex shrink-0 items-center gap-2">
              {repairModel && (<><button type="button" onClick={() => void cloakIpc.showGgufModel(repairModel.id).catch((e) => catOp.setError(errText(e)))} className="cloak-btn-secondary shrink-0">Show in {fileManagerLabel(state.platform)}</button><button type="button" disabled={catOp.hasBusyPrefix("dl:")} onClick={() => downloadModel(repairModel)} className="cloak-btn-primary shrink-0">Repair Model</button></>)}
              {llama.running && <button type="button" disabled={llamaBusy} onClick={stopLlama} className="cloak-btn-secondary inline-flex shrink-0 items-center gap-1"><Square aria-hidden="true" className="h-3 w-3" />Stop Model</button>}
            </div>
          </SubtlePanel>
        )}
        <SettingRow title="Thinking Depth" subtitle={RESPONSE_EFFORT_META[state.responseEffort].detail}><SegmentedControl<ResponseEffort> ariaLabel="Thinking depth" value={state.responseEffort} onChange={(next) => void cloakIpc.updateSettings({ responseEffort: next }).then(onStateUpdated, (e) => catOp.setError(errText(e)))} options={(Object.keys(RESPONSE_EFFORT_META) as ResponseEffort[]).map((v) => ({ value: v, label: RESPONSE_EFFORT_META[v].title }))} /></SettingRow>
        <SettingRow title="Free Memory" subtitle="Unloads the model after idle time. Applies from its next start."><SegmentedControl<FreeMemory> ariaLabel="Free memory" value={state.freeMemory} onChange={(next) => void cloakIpc.updateSettings({ freeMemory: next }).then(onStateUpdated, (e) => catOp.setError(errText(e)))} options={FREE_MEMORY_OPTS} /></SettingRow>
        {unfilteredModel?.unfiltered && renderUnfiltered(unfilteredModel, unfilteredModel.unfiltered)}
        {catOp.error && <p role="alert" className="text-[12.5px] text-err">{catOp.error}</p>}
        {!canCheckUpdates && <p className="text-[11.5px] text-muted">Publisher checks require Cloud allowed with Strict Offline Session off.</p>}
        {canCheckUpdates && !loading && catalog && (updateState || !installedIds) && <p className="text-[12px] text-sec">{installedIds ? updateState : "No installed built-in models to check"}</p>}
        {loading ? <div className="space-y-2.5" aria-busy="true">{[1, 2, 3].map((k) => <div key={k} className="cloak-subtle h-[88px]" />)}</div> : (<>
          {installedModels.length > 0 && (
            <div className="space-y-2.5">
              <p className="text-[11.5px] font-semibold uppercase tracking-[0.05em] text-muted">Installed ({formatInt(installedModels.length)})</p>
              {[...installedModels].sort((a, b) => Number(isPinned(b)) - Number(isPinned(a))).map(renderModelCard)}
              <hr className="border-hairline" />
            </div>
          )}
          <div className="space-y-2.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <p className="text-[11.5px] font-semibold uppercase tracking-[0.05em] text-muted">Available to Install ({formatInt(availableMain.length)})</p>
              <div className="flex flex-wrap items-center gap-2">
                {matrixMsg && <span className="text-[11.5px] font-medium text-sec">{matrixMsg}</span>}
                <button type="button" disabled={catOp.isBusy("matrix")} onClick={refreshMatrixList} className="cloak-btn-secondary inline-flex items-center gap-1 py-0.5 px-2 text-[11.5px]">
                  <RefreshCw aria-hidden="true" className={`h-3 w-3 ${catOp.isBusy("matrix") ? "animate-spin" : ""}`} />{catOp.isBusy("matrix") ? "Refreshing…" : "Refresh List"}
                </button>
              </div>
            </div>
            {matrixAdded.map((item) => (
              <div key={`new-${item.model.id}`} className="rounded-[8px] border border-info/50 bg-info-bg/40 p-3 space-y-1">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex flex-wrap items-center gap-2"><span className="text-[11px] font-semibold uppercase text-ok">New</span><span className="text-[13px] font-semibold">{item.model.displayName}</span><span className="text-[11.5px] text-sec tabular-nums">{item.fitNote}</span></div>
                  <HfLink repo={item.model.repo} label={`View ${item.model.displayName} on Hugging Face`} className="text-[11.5px]" />
                </div>
                <p className="text-[12px] text-sec">{item.model.summary}</p>
              </div>
            ))}
            {availableMain.map(renderModelCard)}
          </div>
          {specialistModels.length > 0 && <Disclosure title="More models" subtitle={plural(specialistModels.length, "model", "models")} open={disc.more} onToggle={() => setDisc((p) => ({ ...p, more: !p.more }))}><div className="space-y-2.5">{specialistModels.map(renderModelCard)}</div></Disclosure>}
          <Disclosure title="Advanced · Custom Models & Memory Cache" subtitle={meta.ovr?.diagnostics.length ? plural(meta.ovr.diagnostics.length, "issue", "issues") : "Custom list & encrypted cache"} open={disc.advanced} onToggle={() => setDisc((p) => ({ ...p, advanced: !p.advanced }))}>
            <div className="space-y-3.5">
              <SubtlePanel className="space-y-2.5">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="min-w-0">
                    <p className="text-[13px] font-medium" title="models.user.toml">Custom Model List</p>
                    <p className="text-[11.5px] text-sec">Add your own local model files or adjust context and memory settings.</p>
                  </div>
                  <div className="flex items-center gap-1.5">
                    <button type="button" onClick={() => void refreshCatalog()} className="cloak-btn-secondary">Reload</button>
                    <button type="button" onClick={() => void catOp.run("ovr", async () => { const ovr = await cloakIpc.openUserModelOverrides(); setMeta((p) => ({ ...p, ovr })); onAnnounce("Opened custom model list"); })} className="cloak-btn-primary inline-flex items-center gap-1.5"><FileCode2 aria-hidden="true" className="h-3.5 w-3.5" />Edit Custom List</button>
                  </div>
                </div>
                {meta.ovr?.path && <div className="flex flex-wrap items-center justify-between gap-2"><p className="font-mono-cloak min-w-0 flex-1 truncate text-[11px] text-muted" title={meta.ovr.path}>{meta.ovr.path} · {plural(meta.ovr.overrides.length, "entry", "entries")}</p><CopyButton value={meta.ovr.path} label="Copy path" onAnnounce={onAnnounce} announceMsg="Copied custom model list path" className="cloak-btn-secondary py-0.5 px-2 text-[11px]" /></div>}
                {(meta.ovr?.diagnostics.length ?? 0) > 0 && <AlertBanner tone={meta.ovr!.diagnostics.some((d) => d.severity === "error") ? "err" : "warn"} title="Custom model list issues" icon={<ShieldAlert aria-hidden="true" className="h-4 w-4" />}><ul className="space-y-0.5 font-mono-cloak text-[11px] [overflow-wrap:anywhere]">{meta.ovr!.diagnostics.map((d, i) => <li key={`${d.line}-${d.key}-${i}`}>L{d.line} [{d.severity}] {d.key}: {d.message}</li>)}</ul></AlertBanner>}
              </SubtlePanel>
              {meta.kv && (
                <SubtlePanel className="space-y-2.5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="min-w-0">
                      <p className="text-[13px] font-medium" title="Encrypted KV prefix cache (XChaCha20-Poly1305)">Encrypted Memory Cache</p>
                      <p className="text-[11.5px] tabular-nums text-sec">Mode: <strong>{meta.kv.mode === "sealed" ? "Saved across restarts" : "Cleared on quit"}</strong> · {plural(meta.kv.entryCount, "cached prompt", "cached prompts")} · {formatBytes(meta.kv.usedBytes)} / {formatBytes(meta.kv.maxBytes)}</p>
                    </div>
                    <button type="button" disabled={kvBusy} onClick={() => void catOp.run("kv", async () => { const res = await cloakIpc.shredKvCache(); setMeta((p) => ({ ...p, kv: res.status })); onAnnounce(`Cleared ${plural(res.shreddedCount, "cached entry", "cached entries")}`); })} className="cloak-btn-secondary inline-flex items-center gap-1"><Trash2 aria-hidden="true" className="h-3.5 w-3.5" />{kvBusy ? "Clearing…" : "Clear Cache"}</button>
                  </div>
                  <ToggleRow title="Keep encrypted cache after restart" description="By default, cached prompt memory is wiped when you quit, delete a chat, or trigger Emergency Lock. Turn this on to keep it encrypted with your OS vault." checked={meta.kv.mode === "sealed"} disabled={kvBusy} onChange={(s) => void catOp.run("kv", async () => { const kv = await cloakIpc.setKvCachePersistent(s); setMeta((p) => ({ ...p, kv })); onAnnounce(s ? "Encrypted memory cache will persist across restarts" : "Encrypted memory cache will clear on quit"); })} bordered />
                </SubtlePanel>
              )}
            </div>
          </Disclosure>
          <Disclosure title="Candidates" subtitle={plural(MODEL_CANDIDATES.length, "model", "models")} open={disc.candidates} onToggle={() => setDisc((p) => ({ ...p, candidates: !p.candidates }))}>
            <ul className="space-y-3">{MODEL_CANDIDATES.map((m) => {
              const fits = catalog?.memoryGb == null || catalog.memoryGb >= m.needsMemoryGb;
              return (
                <li key={m.id} className={`space-y-0.5 ${fits ? "" : "opacity-78"}`}>
                  <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5">
                    <span className="text-[13px] font-medium [overflow-wrap:anywhere]">{m.name}</span>
                    <span className={`text-[11px] font-medium ${m.experimental ? "text-warn" : "text-muted"}`}>{m.experimental ? "Experimental" : "Under review"}</span>
                    {!fits && <span className="text-[11px] font-medium text-warn">Needs ≥{formatGbValue(m.needsMemoryGb)}</span>}
                    <HfLink repo={m.repo} label={`View ${m.repo} on Hugging Face`} className="ml-auto text-[12px]" />
                  </div>
                  <p className="text-[12px] tabular-nums text-sec">{m.role} · {candidateResources(m)} · {m.engine}</p>
                  <p className="text-[12px] text-muted">{m.evidence}</p>
                </li>
              );
            })}</ul>
            <p className="text-[12px] text-sec">Candidates are checked for task completion, speed, peak memory, loops and cancelling before they join Built-in Models. Cloak does not download or run them yet.</p>
          </Disclosure>
        </>)}
        {catalog?.modelsDir && <div className="flex flex-wrap items-center justify-between gap-2"><p className="font-mono-cloak text-[11px] min-w-0 flex-1 truncate text-muted" title={catalog.modelsDir}>Models folder: {catalog.modelsDir}</p><CopyButton value={catalog.modelsDir} label="Copy path" onAnnounce={onAnnounce} announceMsg="Copied models folder path" className="cloak-btn-secondary py-0.5 px-2 text-[11px]" /></div>}
      </SectionCard>

      <ModelStudioSection state={state} localServers={localServers} onStateUpdated={onStateUpdated} onAnnounce={onAnnounce} />

      <SectionCard headingId="rewriter-heading" title="Prompt Rewriter" className="p-5 space-y-4">
        {rewording && (() => {
          const underWay = rewOp.busy || rewording.state === "downloading", prog = underWay ? progress[rewording.id] : undefined;
          const paused = rewording.state === "notInstalled" && !underWay && rewording.downloadedBytes > 0, bytes = prog?.downloadedBytes ?? rewording.downloadedBytes, word = downloadWord(paused ? "paused" : prog?.phase);
          return (
            <div className="rounded-[8px] border border-hairline bg-card p-3.5 space-y-2.5">
              <div className="flex flex-wrap items-start justify-between gap-3">
                <div className="min-w-0 flex-1 space-y-1"><div className="flex flex-wrap items-center gap-2"><span className="text-[13.5px] font-semibold">{rewording.name}</span>{rewording.state === "installed" && <span className="text-[11.5px] font-medium text-ok">Ready</span>}</div>{rewording.blocked && <p className="text-[12px] text-sec">{rewording.blocked}</p>}</div>
                <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                  {underWay ? (
                    <PauseCancel name={rewording.name} onPause={() => pauseById(rewording.id, rewording.name, rewOp.setError)} onCancel={() => setCancelling(rewording)} />
                  ) : rewording.state === "notInstalled" && (
                    <button type="button" aria-label={`${paused ? "Continue" : "Download"} ${rewording.name}`} disabled={rewording.blocked !== null} className="cloak-btn-primary inline-flex items-center gap-1.5"
                      onClick={() => void rewOp.run("dl", async () => { try { const res = await cloakIpc.downloadRewordingModel(); setRewording(res); if (res.state === "installed") onAnnounce(`Downloaded and checked ${rewording.name}`); } catch (err) { await refreshRewording(); throw err; } })}>
                      <Download aria-hidden="true" className="h-3.5 w-3.5" />{paused ? "Continue" : "Download"}
                    </button>
                  )}
                </div>
              </div>
              {underWay || paused ? <ProgressBarRow label={`${word} ${rewording.name}`} word={word} bytes={bytes} total={rewording.totalBytes} paused={paused} /> : <div className="flex flex-wrap items-center gap-4 pt-0.5 text-[11.5px] tabular-nums text-sec"><span className="inline-flex items-center gap-1"><HardDrive aria-hidden="true" className="h-3.5 w-3.5" />Download: <strong>{formatBytes(rewording.totalBytes)}</strong></span><span>Memory: <strong>{formatGbValue(rewording.needsMemoryGb)}</strong></span></div>}
            </div>
          );
        })()}
        {rewOp.error && <p role="alert" className="text-[12.5px] text-err">{rewOp.error}</p>}
        <p className="text-[12px] text-sec">Rewords your messages on this PC before they go to zkAPI, Boundless or Venice. Not used for Local AI chats.</p>
      </SectionCard>

      <SectionCard headingId="loopback-heading" title="Local Servers" className="p-5 space-y-4" actions={<>
        {state.localServerUrl !== null && (
          <>
            {!canUseBuiltIn && <span className="text-[12px] text-muted">Download a model first</span>}
            <button type="button" disabled={!canUseBuiltIn || srvOp.isBusy("builtin") || llamaBusy} className="cloak-btn-secondary"
              onClick={() => void srvOp.run("builtin", async () => {
                try {
                  if (llama?.running && llama.modelName) { onStateUpdated(await cloakIpc.setLocalServer(null, llama.modelName)); onAnnounce(`Using built-in model ${llama.modelName}`); }
                  else if (builtInToStart) { setLlama(await cloakIpc.startManagedLlama(builtInToStart.id)); onStateUpdated(await cloakIpc.getAppState()); onAnnounce(`Using built-in model ${builtInToStart.name}`); }
                  await onRefreshServers();
                } catch (err) { const st = await cloakIpc.getManagedLlamaStatus(); setLlama(st); if (!st.stop) throw err; }
              })}>Use Built-in</button>
          </>
        )}
        <button type="button" disabled={srvOp.isBusy("scan")} className="cloak-btn-secondary inline-flex items-center gap-1.5" onClick={() => void srvOp.run("scan", async () => { const found = await onRefreshServers(); setLastScannedAt(new Date().toLocaleTimeString()); onAnnounce(found.length ? `Found ${plural(found.length, "local AI server", "local AI servers")}` : "No local AI servers found"); })}><RefreshCw aria-hidden="true" className={`h-3.5 w-3.5 ${srvOp.isBusy("scan") ? "animate-spin" : ""}`} />{srvOp.isBusy("scan") ? "Scanning…" : "Rescan"}</button>
      </>}>
        <p className="text-[12px] text-sec">Looks only on this PC, never your network or the internet. {lastScannedAt ? `Last scanned at ${lastScannedAt}.` : ""}</p>
        {srvOp.error && <p role="alert" className="text-[12.5px] text-err">{srvOp.error}</p>}
        {!localServers.length ? (
          <SubtlePanel className="p-4 space-y-2.5"><p className="text-[13px] font-medium">No local AI server found yet.</p><p className="text-[12px] text-sec">Start one of these apps, then click <strong>Rescan</strong> to use its models in Chat and Connected Apps for $0:</p><div className="flex flex-wrap gap-2 pt-0.5">{STANDARD_SERVERS.map((n) => <span key={n} className="inline-flex items-center rounded-[6px] border border-hairline bg-card px-2.5 py-1 text-[11.5px] font-medium">{n}</span>)}</div></SubtlePanel>
        ) : (
          <div className="space-y-2.5">{localServers.map((srv) => (
            <div key={`${srv.kind}-${srv.baseUrl}`} className={`rounded-[8px] border p-3.5 space-y-2.5 ${srv.active ? "bg-subtle border-strong" : "bg-card border-hairline"}`}>
              <div className="flex flex-wrap items-center justify-between gap-2"><div className="flex flex-wrap items-center gap-2"><Server aria-hidden="true" className="h-4 w-4 shrink-0 text-sec" /><span className="text-[13.5px] font-semibold">{srv.kind}</span><span className="text-[11.5px] font-medium text-ok">{srv.active ? "Active" : "Live"}</span>{srv.executionLocality !== "verifiedOnDevice" && <StatusPill tone="amber">External API · locality unverified</StatusPill>}<code className="font-mono-cloak tabular-nums rounded-[5px] border border-hairline bg-subtle px-2 py-0.5 text-[11.5px] text-sec">{hostPort(srv.baseUrl)}</code></div><span className="tabular-nums text-[11.5px] text-muted">{plural(srv.models.length, "model", "models")}</span></div>
              {srv.localityNote && <p className="text-[11.5px] text-sec">{srv.localityNote}</p>}
              {!srv.models.length ? <p className="text-[12px] text-muted">This server has no models loaded yet.</p> : (
                <div className="flex flex-wrap gap-2">{srv.models.map((m) => {
                  const active = srv.active && state.defaultModel === m, key = `${srv.baseUrl}::${m}`, busy = srvOp.isBusy(key);
                  return (
                    <div key={m} className={`inline-flex max-w-full min-w-0 items-center gap-2 rounded-[7px] border bg-card pl-2.5 pr-1.5 py-1 text-[12px] ${active ? "border-ok-border" : "border-hairline"}`}>
                      <code className="font-mono-cloak min-w-0 truncate" title={m}>{m}</code>
                      <button type="button" disabled={active || busy} className={`${active ? "cloak-btn-secondary" : "cloak-btn-primary"} shrink-0 py-0.5 px-2 text-[11px]`}
                        onClick={() => void srvOp.run(key, async () => { onStateUpdated(await cloakIpc.setLocalServer(srv.baseUrl, m)); await onRefreshServers(); onAnnounce(`Switched Local AI to ${m} on ${hostPort(srv.baseUrl)}`); })}>
                        {active ? "In use" : busy ? "Switching…" : "Use model"}
                      </button>
                    </div>
                  );
                })}</div>
              )}
            </div>
          ))}</div>
        )}
      </SectionCard>

      <ConfirmModal open={cancelling !== null} title="Cancel download?" confirmLabel="Cancel Download" cancelLabel="Keep Downloading" danger body="What has downloaded so far is deleted from this PC." onClose={() => setCancelling(null)} onConfirm={() => { const m = cancelling; setCancelling(null); if (m) void cloakIpc.cancelGgufDownload(m.id).then((ok) => ok && onAnnounce(`Cancelled ${m.name}`), (e) => catOp.setError(errText(e))); }} />
    </div>
  );
}

function ModelStudioSection({ state, localServers, onStateUpdated, onAnnounce }: {
  state: AppStateSnapshot; localServers: DiscoveredLocalServerDto[];
  onStateUpdated: (next: AppStateSnapshot) => void; onAnnounce: (msg: string) => void;
}) {
  const [repoInput, setRepoInput] = useState(""), [searchQuery, setSearchQuery] = useState("");
  const [inspection, setInspection] = useState<HfRepoInspectionDto | null>(null), [selectedCand, setSelectedCand] = useState<string>("");
  const [searchRes, setSearchRes] = useState<HfSearchResponseDto | null>(null), [pins, setPins] = useState<PinnedArtifactStoreDto | null>(null);
  const [posture, setPosture] = useState<PlatformIsolationPostureDto | null>(null), [readiness, setReadiness] = useState<OfflineReadinessReportDto | null>(null);
  const [extSummary, setExtSummary] = useState<Record<string, ExtendedEvalSummaryDto>>({});
  const [showImportRecipe, setShowImportRecipe] = useState(false), [recipeDraft, setRecipeDraft] = useState("");
  const [showCompare, setShowCompare] = useState(false), [comparePrompt, setComparePrompt] = useState("Summarize the trade-offs of running local quantized models in 3 bullet points.");
  const [baseId, setBaseId] = useState(""), [candId, setCandId] = useState(""), [comparison, setComparison] = useState<ProfileComparisonReportDto | null>(null);
  const [msg, setMsg] = useState<string | null>(null), op = useKeyedAsync();
  const offline = Boolean(state.offlineSessionEnforced), onlineAllowed = !offline && state.securityProfile !== "anonCloud";

  const refreshPins = useCallback(async () => { try { setPins(await cloakIpc.listPinnedModelArtifacts()); } catch { /* preview */ } }, []);
  useEffect(() => {
    void refreshPins();
    void cloakIpc.getPlatformIsolationPosture().then(setPosture).catch(() => undefined);
  }, [refreshPins]);

  const inspectRepo = (ref: string, preferred?: string | null) => {
    const trimmed = ref.trim();
    if (!trimmed || !onlineAllowed) return;
    void op.run("inspect", async () => {
      setMsg(null);
      const res = await cloakIpc.inspectHfGgufRepo(trimmed, preferred ?? null);
      setInspection(res); setSelectedCand(res.selectedCandidateId ?? "");
    });
  };
  const importLocal = async () => {
    op.clearError(); setMsg(null);
    const picked = await pickLocalFile("Import Local GGUF", ["gguf"]);
    if (!picked) return;
    await op.run("local", async () => {
      const art = await cloakIpc.inspectLocalGguf(picked);
      const store = await cloakIpc.pinModelArtifact(art);
      setPins(store); setMsg(`Pinned ${art.displayName} side-by-side (local file verified offline).`);
      onAnnounce(`Pinned ${art.displayName}`);
    });
  };
  const verdictClass = (s: string) => (s === "supported" ? "text-ok" : s === "unsupported" ? "text-sec" : "text-warn");
  const verdictLabel = (s: string) => ({ supported: "Supported", experimental: "Experimental", unsupported: "Unsupported", metadataIncomplete: "Metadata incomplete" }[s] ?? s);
  const activeSmokeServer = localServers.find((s) => s.active && s.models.length > 0) ?? localServers.find((s) => s.models.length > 0) ?? null;

  return (
    <SectionCard headingId="studio-heading" title="Import & Test Custom Models" className="p-5 space-y-4" actions={<>
      <button type="button" disabled={op.busy} onClick={() => void op.run("readiness", async () => { setReadiness(await cloakIpc.checkLocalOfflineReadiness("Local chat & notes", false, false)); })} className="cloak-btn-secondary inline-flex items-center gap-1.5">
        <ShieldCheck aria-hidden="true" className="h-3.5 w-3.5" />{op.isBusy("readiness") ? "Checking…" : "Offline Check"}
      </button>
      <button type="button" onClick={() => setShowImportRecipe((v) => !v)} className="cloak-btn-secondary">Import Setup</button>
      <button type="button" disabled={op.isBusy("local")} onClick={() => void importLocal()} className="cloak-btn-secondary inline-flex items-center gap-1.5">
        <FolderPlus aria-hidden="true" className="h-3.5 w-3.5" />{op.isBusy("local") ? "Inspecting…" : "Import Local File…"}
      </button>
    </>}>
      <ToggleRow title="Strict Offline Session" description="Blocks Hugging Face lookup and downloads while keeping installed models, cached metadata, and local model import usable." checked={offline} onChange={(next) => void op.run("offline", async () => { onStateUpdated(await cloakIpc.updateSettings({ offlineSessionEnforced: next })); onAnnounce(next ? "Offline Session enabled" : "Offline Session disabled"); })} />
      <div className="grid gap-2 sm:grid-cols-2">
        <form className="flex gap-1.5" onSubmit={(e) => { e.preventDefault(); inspectRepo(repoInput); }}>
          <input value={repoInput} onChange={(e) => setRepoInput(e.target.value)} disabled={!onlineAllowed || op.busy} placeholder="Inspect HF repo (e.g. Qwen/Qwen3-8B-GGUF)" className="cloak-input flex-1" />
          <button type="submit" disabled={!onlineAllowed || op.busy || !repoInput.trim()} className="cloak-btn-primary">{op.isBusy("inspect") ? "Inspecting…" : "Inspect"}</button>
        </form>
        <form className="flex gap-1.5" onSubmit={(e) => { e.preventDefault(); const q = searchQuery.trim(); if (!q || !onlineAllowed) return; void op.run("search", async () => { setSearchRes(await cloakIpc.searchHfGgufRepos(q, 8)); }); }}>
          <input value={searchQuery} onChange={(e) => setSearchQuery(e.target.value)} disabled={!onlineAllowed || op.busy} placeholder="Search Hugging Face models…" className="cloak-input flex-1" />
          <button type="submit" disabled={!onlineAllowed || op.busy || !searchQuery.trim()} className="cloak-btn-secondary inline-flex items-center gap-1"><Search aria-hidden="true" className="h-3.5 w-3.5" />{op.isBusy("search") ? "Searching…" : "Search"}</button>
        </form>
      </div>
      <p className="text-[11.5px] text-sec">{offline ? "Offline Session is enabled. Turn it off above to access Hugging Face; local model import remains available." : state.securityProfile === "anonCloud" ? "Direct Hugging Face lookups are paused under zkAPI only. Switch to Local PC only or Cloud allowed, or import a local file." : "Direct HTTPS lookup to huggingface.co. Chat prompts are never sent."}</p>
      {op.error && <p role="alert" className="text-[12.5px] text-err">{op.error}</p>}
      {msg && <p className="text-[12px] text-sec">{msg}</p>}

      {showImportRecipe && (
        <SubtlePanel className="p-3 space-y-2 text-[12px]">
          <p className="font-medium">Import Model Setup</p>
          <p className="text-[11.5px] text-sec">Copies another Cloak machine&apos;s pinned model and settings side-by-side (no weights, prompts, or secrets).</p>
          <textarea rows={3} value={recipeDraft} onChange={(e) => setRecipeDraft(e.target.value)} placeholder="Paste shared Cloak model setup…" className="cloak-input font-mono-cloak w-full text-[11px]" />
          <div className="flex justify-end gap-1.5">
            <button type="button" onClick={() => setShowImportRecipe(false)} className="cloak-btn-secondary">Cancel</button>
            <button type="button" disabled={op.busy || !recipeDraft.trim()} onClick={() => void op.run("imprecipe", async () => { const st = await cloakIpc.importModelRecipeBundle(recipeDraft); setPins(st); setRecipeDraft(""); setShowImportRecipe(false); setMsg("Imported model setup side-by-side."); onAnnounce("Imported model setup"); })} className="cloak-btn-primary">Import &amp; Pin</button>
          </div>
        </SubtlePanel>
      )}

      {readiness && (
        <SubtlePanel className="p-3 space-y-1.5 text-[12px]">
          <div className="flex items-center justify-between gap-2">
            <span className="font-semibold">Offline Readiness: {readiness.workflowName}</span>
            {readiness.readyOffline ? <span className="text-[11.5px] font-medium text-ok">Ready offline</span> : <StatusPill tone="amber">Action needed</StatusPill>}
          </div>
          <ul className="space-y-1 text-[11.5px]">
            {readiness.items.map((it) => (
              <li key={it.id} className="flex items-start gap-2"><span className={it.ready ? "text-ok font-semibold" : "text-warn font-semibold"}>{it.ready ? "✓" : "!"}</span><span><strong>{it.label}:</strong> <span className="text-sec">{it.detail}</span></span></li>
            ))}
          </ul>
          <p className="text-[11px] text-muted">{readiness.summary}</p>
        </SubtlePanel>
      )}

      {searchRes && searchRes.hits.length > 0 && (
        <div className="space-y-1.5">
          <p className="text-[11px] font-semibold uppercase tracking-[0.05em] text-muted">Hugging Face Results ({searchRes.hits.length})</p>
          <div className="cloak-subtle divide-y divide-hairline">{searchRes.hits.slice(0, 6).map((h) => (
            <div key={h.repoId} className="flex items-center justify-between gap-2 px-3 py-2 text-[12px]">
              <div className="min-w-0"><span className="font-medium">{h.repoId}</span>{h.gated && <span className="ml-2 text-[11px] font-medium text-warn">Gated</span>}<span className="block text-[11px] text-sec tabular-nums">{h.downloads.toLocaleString()} downloads · {h.likes.toLocaleString()} likes</span></div>
              <button type="button" disabled={!onlineAllowed || op.busy} onClick={() => { setRepoInput(h.repoId); inspectRepo(h.repoId); }} className="cloak-btn-secondary shrink-0">Inspect</button>
            </div>
          ))}</div>
        </div>
      )}

      {inspection && (
        <SubtlePanel className="p-3.5 space-y-2.5 text-[12px]">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-2"><span className="font-semibold text-[13px]">{inspection.repoId}</span><span className={`text-[11.5px] font-medium ${verdictClass(inspection.compatibility.status)}`}>{verdictLabel(inspection.compatibility.status)}</span>{inspection.commitSha && <code className="font-mono-cloak text-[11px] text-sec">rev {inspection.commitSha.slice(0, 10)}</code>}</div>
            <HfLink repo={inspection.repoId} label={`Open ${inspection.repoId} on Hugging Face`} />
          </div>
          {inspection.gatedNotice && <p className="text-warn">{inspection.gatedNotice}</p>}
          {"reason" in inspection.compatibility && <p className="text-sec">{inspection.compatibility.reason}</p>}
          {inspection.candidates.length > 1 && (
            <select aria-label="Model file variant" value={selectedCand} onChange={(e) => { setSelectedCand(e.target.value); inspectRepo(inspection.repoId, e.target.value); }} className="cloak-input w-full">
              {inspection.candidates.map((c) => <option key={c.id} value={c.id}>{c.quantLabel} · {c.filename}{c.splitShardCount > 1 ? ` (${c.splitShardCount} shards)` : ""}</option>)}
            </select>
          )}
          {inspection.selectedArtifact && (() => {
            const art = inspection.selectedArtifact, cand = inspection.candidates.find((c) => c.id === (selectedCand || inspection.selectedCandidateId));
            return (
              <div className="space-y-1.5">
                {art.resourceEstimate.downloadBytesKnown != null && <p className="text-sec tabular-nums">Download size: <strong>{formatBytes(art.resourceEstimate.downloadBytesKnown)}</strong>{art.resourceEstimate.hasMissingFileSizes ? " (partial sizes)" : ""}{art.splitShardCount > 1 ? ` · ${art.splitShardCount} parts` : ""}{art.hasMmprojSibling ? " + vision support" : ""}</p>}
                <p className="text-sec tabular-nums">{art.resourceEstimate.fitSummary}</p>
                <p className="text-[11px] text-muted" title={inspection.inspectStats ? `Checked via ${inspection.inspectStats.requestsUsed} bounded requests (${formatBytes(inspection.inspectStats.bytesFetched)})` : undefined}>Performance: {art.resourceEstimate.performanceStatus}</p>
                <div className="flex flex-wrap gap-2 pt-1">
                  {cand && cand.downloadSpecs.length > 0 && inspection.compatibility.status !== "unsupported" && !inspection.gated ? (
                    <button type="button" disabled={op.busy || !onlineAllowed} onClick={() => void op.run("install", async () => { const store = await cloakIpc.installHfModelArtifact(art, cand.downloadSpecs); setPins(store); setMsg(`Installed & verified ${art.displayName} side-by-side.`); onAnnounce(`Installed ${art.displayName}`); })} className="cloak-btn-primary inline-flex items-center gap-1.5">
                      <Download aria-hidden="true" className="h-3.5 w-3.5" />{op.isBusy("install") ? "Installing…" : "Install & Pin"}
                    </button>
                  ) : inspection.compatibility.status !== "unsupported" && (
                    <button type="button" disabled={op.busy} onClick={() => void op.run("pin", async () => { setPins(await cloakIpc.pinModelArtifact(art)); setMsg(`Pinned ${art.displayName} side-by-side.`); })} className="cloak-btn-secondary">Pin Metadata</button>
                  )}
                </div>
              </div>
            );
          })()}
        </SubtlePanel>
      )}

      {pins && pins.artifacts.length > 0 && (
        <div className="space-y-2">
          <p className="text-[11px] font-semibold uppercase tracking-[0.05em] text-muted">Pinned Models ({pins.artifacts.length})</p>
          {pins.artifacts.map((art: ModelArtifactDto) => {
            const active = pins.activeArtifactId === art.artifactId;
            const prof = pins.profiles.find((p) => p.artifactId === art.artifactId);
            const run = [...pins.evaluations].reverse().find((e) => e.artifactId === art.artifactId && (!prof || e.profileFingerprint === prof.fingerprint));
            const passedCount = run ? run.checks.filter((c) => c.outcome === "passed").length : 0, failedCount = run ? run.checks.filter((c) => c.outcome === "failed").length : 0;
            return (
              <div key={art.artifactId} className={`rounded-[8px] border p-3 space-y-1.5 text-[12px] ${active ? "bg-subtle border-strong" : "bg-card border-hairline"}`}>
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex flex-wrap items-center gap-2"><span className="font-semibold">{art.displayName}</span><span className={`text-[11.5px] font-medium ${verdictClass(art.compatibility.status)}`}>{verdictLabel(art.compatibility.status)}</span>{active && <StatusPill tone="green">Active</StatusPill>}</div>
                  <div className="flex items-center gap-1.5">
                    {!active && <button type="button" onClick={() => void op.run(`act:${art.artifactId}`, async () => { setPins(await cloakIpc.setActivePinnedModelArtifact(art.artifactId)); onAnnounce(`Active Connected Apps model set to ${art.displayName}`); })} className="cloak-btn-secondary">Set Active</button>}
                    <button type="button" disabled={!activeSmokeServer || op.busy} title={activeSmokeServer ? `Run Quick Health Check on ${activeSmokeServer.baseUrl}` : "Start a local server first"} onClick={() => activeSmokeServer && void op.run(`smoke:${art.artifactId}`, async () => { await cloakIpc.runLocalModelSmokeCheck(activeSmokeServer.baseUrl, activeSmokeServer.models[0], art.artifactId, true); await refreshPins(); onAnnounce(`Health check recorded for ${art.displayName}`); })} className="cloak-btn-secondary">{op.isBusy(`smoke:${art.artifactId}`) ? "Checking…" : "Quick Health Check"}</button>
                    <button type="button" disabled={!activeSmokeServer || op.busy} title="Runs warmup, 3 timed samples, and structured output checks" onClick={() => activeSmokeServer && void op.run(`ext:${art.artifactId}`, async () => { const s = await cloakIpc.runLocalModelExtendedEval(activeSmokeServer.baseUrl, activeSmokeServer.models[0], art.artifactId); setExtSummary((p) => ({ ...p, [art.artifactId]: s })); await refreshPins(); setMsg(`Speed test complete for ${art.displayName} (${s.samplesCollected} samples, p50 ${s.p50Ms ?? "—"} ms).`); onAnnounce(`Speed test recorded for ${art.displayName}`); })} className="cloak-btn-secondary inline-flex items-center gap-1"><Gauge aria-hidden="true" className="h-3 w-3" />{op.isBusy(`ext:${art.artifactId}`) ? "Testing…" : "Speed Test"}</button>
                    <button type="button" disabled={op.busy} title="Copy shareable setup for another Cloak machine (no weights, prompts, or secrets)" onClick={() => void op.run(`exp:${art.artifactId}`, async () => { const json = await cloakIpc.exportModelRecipeBundle(art.artifactId); await navigator.clipboard.writeText(json).catch(() => undefined); setMsg(`Copied model setup for ${art.displayName} (no weights, prompts, or secrets).`); onAnnounce(`Copied setup for ${art.displayName}`); })} className="cloak-btn-secondary inline-flex items-center gap-1"><Copy aria-hidden="true" className="h-3 w-3" />Copy Setup</button>
                    <button type="button" aria-label={`Remove pin ${art.displayName}`} onClick={() => void op.run(`rm:${art.artifactId}`, async () => { setPins(await cloakIpc.removePinnedModelArtifact(art.artifactId)); })} className="cloak-btn-secondary"><Trash2 aria-hidden="true" className="h-3.5 w-3.5" /></button>
                  </div>
                </div>
                <p className={`text-[11.5px] ${art.filesVerified ? "text-ok" : "text-sec"}`}>{art.badgeText}</p>
                <p className="text-[11.5px] text-sec tabular-nums">{art.resourceEstimate.fitSummary}</p>
                {run ? (
                  <div className="space-y-1 pt-0.5 text-[11.5px] tabular-nums">
                    <p className={failedCount > 0 ? "text-warn font-medium" : "text-ok font-medium"}>Health check: {passedCount}/{run.checks.length} passed{run.tokPerSec != null ? <span className="font-normal text-sec"> · {run.tokPerSec.toFixed(1)} tok/s</span> : ""}{extSummary[art.artifactId]?.p50Ms != null ? <span className="font-normal text-muted"> · median {extSummary[art.artifactId].p50Ms} ms</span> : ""}</p>
                    {run.checks.length > 0 && <details className="text-[11px] text-sec"><summary className="block w-full cursor-pointer font-medium text-sec hover:text-ink">Check details ({run.checks.length})</summary><ul className="mt-1 space-y-0.5 pl-3">{run.checks.map((c) => <li key={c.id}><span className="font-medium text-ink">{c.title}:</span> {CHECK_OUTCOME[c.outcome] ?? c.outcome}</li>)}</ul></details>}
                  </div>
                ) : <p className="text-[11px] text-muted">Health check not run yet on this PC.</p>}
              </div>
            );
          })}
          {pins.artifacts.length >= 2 && (
            <Disclosure title="Side-by-Side Model Comparison" subtitle="Baseline stays untouched · Local API fees: $0" open={showCompare} onToggle={() => setShowCompare((v) => !v)}>
              <div className="space-y-2.5 text-[12px]">
                <div className="grid gap-2 sm:grid-cols-2">
                  <select aria-label="Baseline model" value={baseId || pins.artifacts[0].artifactId} onChange={(e) => setBaseId(e.target.value)} className="cloak-input">
                    {pins.artifacts.map((a) => <option key={`b-${a.artifactId}`} value={a.artifactId}>Baseline: {a.displayName}</option>)}
                  </select>
                  <select aria-label="Candidate model" value={candId || pins.artifacts[1].artifactId} onChange={(e) => setCandId(e.target.value)} className="cloak-input">
                    {pins.artifacts.map((a) => <option key={`c-${a.artifactId}`} value={a.artifactId}>Candidate: {a.displayName}</option>)}
                  </select>
                </div>
                <div className="flex gap-1.5">
                  <input value={comparePrompt} onChange={(e) => setComparePrompt(e.target.value)} placeholder="Prompt to run against both models…" className="cloak-input flex-1" />
                  <button type="button" disabled={!activeSmokeServer || op.busy || !comparePrompt.trim()} onClick={() => activeSmokeServer && void op.run("cmp", async () => {
                    const b = baseId || pins.artifacts[0].artifactId, c = candId || pins.artifacts[1].artifactId;
                    setComparison(await cloakIpc.compareLocalModelProfiles(comparePrompt, b, activeSmokeServer.baseUrl, activeSmokeServer.models[0], c, activeSmokeServer.baseUrl, activeSmokeServer.models[0]));
                  })} className="cloak-btn-primary shrink-0">{op.isBusy("cmp") ? "Comparing…" : "Compare"}</button>
                </div>
                {comparison && (
                  <div className="space-y-2">
                    <div className="grid gap-2 sm:grid-cols-2">
                      {[comparison.baseline, comparison.candidate].map((side, i) => (
                        <SubtlePanel key={`${side.artifactId}-${i}`} className="p-2.5 space-y-1">
                          <div className="flex items-center justify-between gap-1"><span className="font-semibold truncate">{side.label}</span><span className={`text-[11px] font-medium ${side.outcome === "passed" ? "text-ok" : "text-warn"}`}>{CHECK_OUTCOME[side.outcome] ?? side.outcome}</span></div>
                          <p className="text-[11px] tabular-nums text-muted">{side.latencyMs} ms{side.tokPerSec != null ? ` · ${side.tokPerSec.toFixed(1)} tok/s` : ""}</p>
                          <p className="text-[11.5px] whitespace-pre-wrap text-sec">{side.error ?? side.reply}</p>
                        </SubtlePanel>
                      ))}
                    </div>
                    <p className="text-[11px] text-muted">{comparison.costNote} {comparison.baselinePreservedNote}</p>
                  </div>
                )}
              </div>
            </Disclosure>
          )}
        </div>
      )}
      <div className="space-y-1 border-t border-hairline pt-2.5 text-[11px] text-muted">
        <p>Verified pinned models sync automatically to Connected Apps, paired Regents Mobile App (E2EE LAN/Tailscale), and Taskmarket recommendations.</p>
        {posture && <p><strong>Workspace isolation ({posture.platform}):</strong> {posture.mechanism} — {posture.note}</p>}
      </div>
      <ModelSharingPanel platform={state.platform} securityProfile={state.securityProfile} offlineSessionEnforced={Boolean(state.offlineSessionEnforced)} />
    </SectionCard>
  );
}

const OPENFACE_ONION_URL = "http://khhesi4kbuidv7rxsrvxhzfltwpfycnfhqu6ss2tlml347o7xlu5krid.onion";
const isHexSha256 = (raw: string) => /^[0-9a-f]{64}$/i.test(raw.trim());

function OrgTrustBadges({ isOfficial, typosquatOf }: { isOfficial?: boolean; typosquatOf?: string | null }) {
  const target = typosquatOf?.trim();
  return <>
    {isOfficial && <span className="font-medium text-ok">Official org</span>}
    {target && <StatusPill tone="amber" title={`Organization closely resembles official org ${target}. Verify publisher before trusting.`}>Caution: Looks like {target}</StatusPill>}
  </>;
}

function OpenFaceSources({ selection: s }: { selection: OpenFaceSelectionDto }) {
  const archive = `https://huggingface.co/${s.repoType === "dataset" ? "datasets/" : ""}${s.repoId}/tree/${s.revision}`;
  const torrent = `${s.mirrorUrl}/api/v1/torrents/${s.infohashV2.toLowerCase()}.torrent`;
  return <div className="flex flex-wrap gap-3 text-[11px] text-sec [overflow-wrap:anywhere]">
    <InlineExternalLink href={archive} text="Hugging Face source" />
    <InlineExternalLink href={torrent} text="Mirror torrent metadata" />
  </div>;
}

interface PendingPirateFaceP2p {
  repoId: string; expectedRevision: string; expectedInfohash: string; expectedManifestFingerprint: string | null;
  quant: string | null; includePatterns: string[]; licenseHint: string | null;
}

function ModelSharingPanel({ platform, securityProfile, offlineSessionEnforced }: { platform: AppStateSnapshot["platform"]; securityProfile: AppStateSnapshot["securityProfile"]; offlineSessionEnforced: boolean }) {
  const [open, setOpen] = useState(false), [status, setStatus] = useState<ModelShareStatusDto | null>(null);
  const [mirrorUrl, setMirrorUrl] = useState("https://openface.co"), [query, setQuery] = useState(""), [health, setHealth] = useState("all");
  const [safeOnly, setSafeOnly] = useState(true), [officialOnly, setOfficialOnly] = useState(false);
  const [useTorControlPlane, setUseTorControlPlane] = useState(false), [offlineSnapshotOnly, setOfflineSnapshotOnly] = useState(false);
  const [snapshotInfo, setSnapshotInfo] = useState<OpenFaceSnapshotSyncDto | null>(null), [snapshotSyncing, setSnapshotSyncing] = useState(false);
  const [browse, setBrowse] = useState<OpenFaceBrowseResponseDto | null>(null), [browsing, setBrowsing] = useState(false), [loadingMore, setLoadingMore] = useState(false);
  const [browseLimit, setBrowseLimit] = useState(8), [installsLimit, setInstallsLimit] = useState(8);
  const [selectedQuantByItem, setSelectedQuantByItem] = useState<Record<string, string>>({});
  const [downloadError, setDownloadError] = useState<{ attempt: string; reason: string; earlier: boolean } | null>(null);
  const [msg, setMsg] = useState<string | null>(null), [err, setErr] = useState<string | null>(null);
  const [input, setInput] = useState(""), [result, setResult] = useState<LocalTorrentInspectDto | null>(null);
  const [shaFind, setShaFind] = useState<Sha256ProvenanceResponseDto | null>(null), [lastSha, setLastSha] = useState(""), [shaOnlineLoading, setShaOnlineLoading] = useState(false);
  const [pendingP2p, setPendingP2p] = useState<{ selection: OpenFaceSelectionDto; includePatterns: string[] } | null>(null);
  const [checking, setChecking] = useState<OpenFaceSelectionDto[]>([]);
  const [dismissed, setDismissed] = useState<string[]>([]);
  const [pendingSeedId, setPendingSeedId] = useState<string | null>(null);
  const [pfHome, setPfHome] = useState<PirateFaceHomeDto | null>(null), [pfLoading, setPfLoading] = useState(false), [pfErr, setPfErr] = useState<string | null>(null);
  const [pfLookup, setPfLookup] = useState<PirateFaceLookupDto | null>(null), [pfLookupLoading, setPfLookupLoading] = useState(false);
  const [pfLicenseHint, setPfLicenseHint] = useState<string | null>(null), [pfSelectedQuant, setPfSelectedQuant] = useState(""), [pfSelectedOption, setPfSelectedOption] = useState("");
  const [pendingPfP2p, setPendingPfP2p] = useState<PendingPirateFaceP2p | null>(null);
  const [crossSeedOpen, setCrossSeedOpen] = useState(false), [crossSeedRoots, setCrossSeedRoots] = useState<DiscoveredModelRootDto[]>([]);
  const [crossSeedSelected, setCrossSeedSelected] = useState<string[]>([]), [crossSeedCustomDir, setCrossSeedCustomDir] = useState("");
  const [crossSeedScan, setCrossSeedScan] = useState<CrossSeedScanResultDto | null>(null), [crossSeedErr, setCrossSeedErr] = useState<string | null>(null);
  const browseSeqRef = useRef(0), inspectSeqRef = useRef(0), pfLookupSeqRef = useRef(0), browseRef = useRef<OpenFaceBrowseResponseDto | null>(null);
  browseRef.current = browse;
  const [statusError, setStatusError] = useState<string | null>(null);
  const [stopResult, setStopResult] = useState<string | null>(null);
  const statusRequest = useRef(0), lastApplied = useRef(0);
  const sharing = useKeyedAsync();
  const mirrorIsOnion = mirrorUrl.trim().toLowerCase().includes(".onion");
  const posture = evaluateSwarmPosture({
    securityProfile,
    offlineSessionEnforced,
    useTorControlPlane,
    mirrorIsOnion,
    offlineSnapshotOnly,
    statusLoaded: Boolean(status),
    statusError,
    sandboxEnforced: Boolean(status?.posture.sandboxEnforced),
    workerBinaryAvailable: Boolean(status?.workerBinaryAvailable),
    sandboxDetail: status?.posture.detail,
  });
  const { unavailableReason: unavailable, p2pAllowed, httpsAllowed, effectiveTor, torAllowed, canQueryControlPlane, canBrowseCatalog } = posture;
  const switchToClearnetOpenFace = () => {
    invalidateBrowse();
    setMirrorUrl("https://openface.co");
    setOfflineSnapshotOnly(false);
    if (securityProfile !== "anonCloud") setUseTorControlPlane(false);
  };

  const refreshStatus = useCallback(async () => {
    const request = ++statusRequest.current;
    try {
      const snapshot = await cloakIpc.getModelShareStatus();
      if (request < lastApplied.current) return;
      setStatus(snapshot);
      setStatusError(null);
    } catch (e) {
      if (request < lastApplied.current) return;
      setStatusError(errText(e) || "Try again.");
    }
    lastApplied.current = request;
  }, []);
  const live = (status?.liveTransfers ?? []).filter(t => !dismissed.includes(t.id));
  const inProgress = (hash: string) => checking.some(c => c.infohashV1 === hash)
    || live.some(t => t.infohashV1 === hash && ["checking", "starting", "downloading", "verifying", "stopping"].includes(t.phase));
  const canStop = (phase: string) => ["checking", "starting", "downloading", "seeding"].includes(phase);
  const transferInProgress = (phase: string) => canStop(phase) || phase === "verifying" || phase === "stopping";
  const ongoing = live.filter((t) => transferInProgress(t.phase));
  const recent = live.filter((t) => !transferInProgress(t.phase)).slice(0, 12);
  const seedBlock = (id: string) => {
    const seed = ongoing.find((t) => t.kind === "seed" && t.installId === id);
    if (seed?.phase === "stopping") return "Waiting for sharing to stop.";
    return status?.seedBlocks?.[id] ?? (seed ? "Already sharing this model." : null);
  };
  const seedBlocked = !p2pAllowed || Boolean(pendingSeedId && seedBlock(pendingSeedId));
  useEffect(() => {
    if (!open) return;
    void refreshStatus();
    void cloakIpc.syncOpenFaceSnapshot({ mirrorUrl, offlineOnly: true }).then(setSnapshotInfo, () => {});
  }, [open, refreshStatus, securityProfile, offlineSessionEnforced]);
  useEffect(() => { if (!p2pAllowed) { setPendingP2p(null); setPendingPfP2p(null); } }, [p2pAllowed]);
  useEffect(() => { if (seedBlocked) setPendingSeedId(null); }, [seedBlocked]);
  usePolling(open && (ongoing.length > 0 || checking.length > 0 || sharing.busy), 1500, refreshStatus);

  const invalidateBrowse = () => {
    browseSeqRef.current++;
    setBrowse(null); setPendingP2p(null); setBrowsing(false); setLoadingMore(false);
  };
  const runBrowse = (opts?: { append?: boolean; health?: string; safeOnly?: boolean; officialOnly?: boolean; mirrorUrl?: string; offlineSnapshotOnly?: boolean; viaTor?: boolean }) => {
    const append = Boolean(opts?.append);
    const nextHealth = opts?.health ?? health;
    const nextSafe = opts?.safeOnly ?? safeOnly;
    const nextOfficial = opts?.officialOnly ?? officialOnly;
    const nextMirror = opts?.mirrorUrl ?? mirrorUrl;
    const nextOffline = opts?.offlineSnapshotOnly ?? offlineSnapshotOnly;
    const nextTor = opts?.viaTor ?? (useTorControlPlane || nextMirror.trim().toLowerCase().includes(".onion") || securityProfile === "anonCloud");
    const offset = append ? (browseRef.current?.nextOffset ?? browseRef.current?.items.length ?? 0) : 0;
    let seq: number;
    if (append) {
      if (loadingMore || browsing || !browseRef.current?.hasMore) return;
      seq = browseSeqRef.current;
      setLoadingMore(true);
    } else {
      invalidateBrowse();
      seq = browseSeqRef.current;
      setBrowsing(true); setErr(null); setDownloadError(null); setBrowseLimit(8);
    }
    void cloakIpc.browseOpenFaceCatalog({
      mirrorUrl: nextMirror, query, health: nextHealth === "all" ? null : nextHealth, limit: 25, offset,
      safeOnly: nextSafe, officialOnly: nextOfficial, viaTor: nextOffline ? false : nextTor, offlineSnapshotOnly: nextOffline,
    }).then((r) => {
      if (browseSeqRef.current !== seq) return;
      if (append) {
        setBrowse((prev) => {
          if (!prev) return r;
          const seen = new Set(prev.items.map((i) => i.selection.id));
          const merged = [...prev.items, ...r.items.filter((i) => !seen.has(i.selection.id))];
          return { ...r, items: merged, stats: r.stats ?? prev.stats };
        });
        setBrowseLimit((n) => n + r.items.length);
        setLoadingMore(false);
      } else {
        setBrowse(r); setBrowsing(false);
      }
    }, (e) => {
      if (browseSeqRef.current !== seq) return;
      setErr(`OpenFace search failed. ${friendlySwarmError(errText(e))}`); setBrowsing(false); setLoadingMore(false);
    });
  };
  const syncSnapshot = () => {
    setSnapshotSyncing(true); setErr(null); setMsg(null);
    void cloakIpc.syncOpenFaceSnapshot({ mirrorUrl, viaTor: effectiveTor, forceRefresh: true, offlineOnly: false })
      .then((info) => { setSnapshotInfo(info); setMsg(`Synced local OpenFace snapshot (${formatInt(info.verifiedEntries)} verified entries${info.notModified ? ", unchanged" : ""}).`); }, (e) => setErr(friendlySwarmError(errText(e))))
      .finally(() => setSnapshotSyncing(false));
  };
  const loadPirateFaceHome = () => {
    setPfLoading(true); setPfErr(null);
    void cloakIpc.getPirateFaceHome({ viaTor: effectiveTor })
      .then(setPfHome, (e) => setPfErr(friendlySwarmError(errText(e))))
      .finally(() => setPfLoading(false));
  };
  const inspectPirateFaceRepo = (repoId: string, quant: string | null, licenseHint: string | null) => {
    const seq = ++pfLookupSeqRef.current;
    setPfLookupLoading(true); setPfErr(null); setPfLicenseHint(licenseHint); setPfSelectedOption("");
    void cloakIpc.lookupPirateFaceRepo({ repoId, quant, viaTor: effectiveTor }).then((val) => {
      if (pfLookupSeqRef.current !== seq) return;
      setPfLookup(val); setPfSelectedQuant(val.activeQuant ?? val.quants[0]?.quantId ?? ""); setPfLookupLoading(false);
    }, (e) => {
      if (pfLookupSeqRef.current !== seq) return;
      setPfErr(friendlySwarmError(errText(e))); setPfLookupLoading(false);
    });
  };
  const closePirateFaceLookup = () => { pfLookupSeqRef.current++; setPfLookup(null); setPfLookupLoading(false); setPfSelectedOption(""); };
  const startPirateFaceDl = (pin: PendingPirateFaceP2p, useP2p: boolean) => {
    setErr(null); setMsg(null);
    void sharing.run(`pf:${pin.repoId}`, async () => {
      try {
        const transfer = await cloakIpc.startPirateFaceDownload({
          repoId: pin.repoId, quant: pin.quant, includePatterns: pin.includePatterns, licenseHint: pin.licenseHint,
          expectedRevision: pin.expectedRevision, expectedInfohash: pin.expectedInfohash, expectedManifestFingerprint: pin.expectedManifestFingerprint,
          useP2p, allowDht: true, viaTor: effectiveTor, explicitP2pConsent: useP2p,
        });
        setStatus((prev) => prev ? { ...prev, liveTransfers: [transfer, ...(prev.liveTransfers ?? []).filter((t) => t.id !== transfer.id)] } : prev);
        setMsg(`Started Pirate Face ${useP2p ? "P2P" : "HTTPS"} for ${transfer.repoId}.`);
      } catch (e) {
        const reason = errText(e);
        if (/changed|drifted|no longer available/i.test(reason)) closePirateFaceLookup();
        setErr(`${pin.repoId} · ${friendlySwarmError(reason)}`);
      } finally {
        await refreshStatus();
      }
    });
  };
  const startDl = (selection: OpenFaceSelectionDto, includePatterns: string[], useP2p: boolean) => {
    const seq = browseSeqRef.current;
    setDownloadError(null); setMsg(null);
    setChecking(prev => [...prev, selection]);
    void cloakIpc.startOpenFaceDownload({ selection, includePatterns, useP2p, allowDht: true, viaTor: effectiveTor || selection.mirrorUrl.toLowerCase().includes(".onion"), explicitP2pConsent: useP2p })
      .then((transfer) => {
        setStatus((prev) => prev ? { ...prev, liveTransfers: [transfer, ...(prev.liveTransfers ?? []).filter((t) => t.id !== transfer.id)] } : prev);
        setMsg(`Started ${useP2p ? "P2P" : "HTTPS"} for ${selection.repoId}.`);
      }, e => {
        const current = seq === browseSeqRef.current && Boolean(browseRef.current?.items.some(row => row.selection.id === selection.id));
        const { repoId, revision, subset, partIndex, partTotal, mirrorUrl: mUrl } = selection;
        const part = partTotal > 0 ? ` · Part ${partIndex} of ${partTotal}` : "";
        const attempt = `${useP2p ? "P2P" : "HTTPS"} download failed for ${repoId} at ${revision} ${subset}${part} from ${mUrl}.`;
        const rawReason = errText(e);
        setDownloadError({ attempt, reason: friendlySwarmError(rawReason), earlier: !current });
        if (current && /changed|no longer available/i.test(rawReason)) setBrowse(null);
      })
      .finally(() => { setChecking(prev => prev.filter(c => c.id !== selection.id)); void refreshStatus(); });
  };
  const startSeed = (installId: string) => {
    setErr(null); setMsg(null); setStopResult(null);
    void sharing.run(`seed:${installId}`, async () => {
      const started = cloakIpc.startModelShareSeed({ installId, uploadCapBps: 1_048_576, allowDht: true, explicitSeedConsent: true });
      void refreshStatus();
      try {
        await started;
      } catch (e) {
        if (errText(e) !== "Sharing cancelled.") throw e;
      } finally {
        await refreshStatus();
      }
    });
  };
  const exportHfCache = (installId: string) => {
    setErr(null); setMsg(null);
    void sharing.run(`hf:${installId}`, async () => {
      const out = await cloakIpc.exportModelShareHfCache({ installId, preserveExistingRef: false });
      const mode = out.cowClones > 0 ? `${plural(out.cowClones, "CoW clone", "CoW clones")} (0 extra blocks)` : plural(out.filesWritten, "file", "files");
      setMsg(`Exported ${out.repoId} to HF cache (${mode}): ${out.snapshotPath}`);
    });
  };
  const loadCrossSeedRoots = useCallback(() => {
    setCrossSeedErr(null);
    void sharing.run("cs:roots", async () => {
      const roots = await cloakIpc.listCrossSeedRoots();
      setCrossSeedRoots(roots);
      setCrossSeedSelected((prev) => prev.length > 0 ? prev : roots.map((r) => r.path));
    });
  }, []);
  const effectiveCrossSeedDirs = (() => {
    const out = crossSeedRoots.map((r) => r.path).filter((p) => crossSeedSelected.includes(p));
    const custom = crossSeedCustomDir.trim();
    if (custom && !out.includes(custom)) out.push(custom);
    return out;
  })();
  const scanCrossSeed = () => {
    if (effectiveCrossSeedDirs.length === 0) return;
    setCrossSeedErr(null);
    void sharing.run("cs:scan", async () => {
      try { setCrossSeedScan(await cloakIpc.scanCrossSeedDirs({ dirs: effectiveCrossSeedDirs })); }
      catch (e) { setCrossSeedErr(friendlySwarmError(errText(e))); }
    });
  };
  const ingestCrossSeed = (m: CrossSeedRepoMatchDto) => {
    setCrossSeedErr(null); setErr(null); setMsg(null);
    void sharing.run(`cs:ingest:${m.infohashV2}`, async () => {
      try {
        const res = await cloakIpc.ingestCrossSeedMatch({ infohashV2: m.infohashV2, matchedFiles: m.matchedFiles });
        const mode = res.cowClones > 0 ? plural(res.cowClones, "CoW clone", "CoW clones") : plural(res.filesIngested, "file", "files");
        setMsg(`Staged ${res.repoId} into Verified Local Bundles (${mode}). Seeding stays off until you start it.`);
        await refreshStatus();
        if (effectiveCrossSeedDirs.length > 0) setCrossSeedScan(await cloakIpc.scanCrossSeedDirs({ dirs: effectiveCrossSeedDirs }));
      } catch (e) { setCrossSeedErr(friendlySwarmError(errText(e))); }
    });
  };
  const stopAll = (id?: string) => {
    setErr(null); setMsg(null); setStopResult(null);
    void sharing.run(`stop:${id ?? "all"}`, async () => {
      const { stopped } = await cloakIpc.stopModelShare(id ?? null).finally(refreshStatus);
      setStopResult(stopped === 0 ? "No transfers stopped." : stopped === 1 ? "Stopped one transfer." : `Stopped ${stopped} transfers.`);
    });
  };
  const runShaFind = (sha256: string, includePirateface: boolean) => {
    const seq = ++inspectSeqRef.current;
    setErr(null); setResult(null);
    if (!includePirateface) setShaFind(null);
    setLastSha(sha256); setShaOnlineLoading(includePirateface);
    void cloakIpc.findOpenFaceSha256({ sha256, includePirateface, viaTor: includePirateface && effectiveTor })
      .then((r) => { if (inspectSeqRef.current === seq) { setShaFind(r); setShaOnlineLoading(false); } }, (e) => { if (inspectSeqRef.current === seq) { setErr(friendlySwarmError(errText(e))); setShaOnlineLoading(false); } });
  };
  const inspect = () => {
    const t = input.trim(); if (!t) return;
    if (isHexSha256(t)) { runShaFind(t.toLowerCase(), false); return; }
    const seq = ++inspectSeqRef.current;
    setErr(null); setResult(null); setShaFind(null); setLastSha(""); setShaOnlineLoading(false);
    void cloakIpc.inspectLocalTorrent(t).then((r) => { if (inspectSeqRef.current === seq) setResult(r); }, (e) => { if (inspectSeqRef.current === seq) setErr(friendlySwarmError(errText(e))); });
  };
  const installs = Object.values(status?.coordinator.installs ?? {}).sort((a, b) => a.installId.localeCompare(b.installId));
  const friendlyKind = (k: string) => k === "download-https" ? "HTTPS" : k === "download-p2p" ? "P2P · No upload" : k === "seed" ? "Upload" : k;
  const pfQuantOptions = pfLookup ? groupGgufQuantOptions(pfLookup.files) : [];
  const pfSelectedOpt = pfQuantOptions.find((o) => o.id === pfSelectedOption);
  const pfIncompleteQuant = pfSelectedOpt?.isComplete === false;
  const pfIncludePatterns = pfSelectedOpt?.includePatterns ?? [];

  return (
    <>
      <Disclosure title="Community Model Downloads" subtitle="Verified HTTPS downloads · Peer sharing is opt-in" open={open} onToggle={() => setOpen((v) => !v)}>
        <div className="space-y-3 text-[12px] [overflow-wrap:anywhere]">
          {statusError ? (
            <div role="alert" className="flex flex-wrap items-center gap-2 text-err">
              <span>Couldn’t refresh sharing status. {statusError}</span>
              <button type="button" className="cloak-btn-secondary" onClick={refreshStatus}>Retry</button>
            </div>
          ) : !status && <p role="status">Checking sharing status…</p>}
          {status && (
            <div className="flex flex-wrap items-center justify-between gap-1.5">
              <p className="text-[11.5px] text-sec" title={`${status.posture.sandboxMode} · ${status.capabilities.engineName} ${status.capabilities.engineVersion}`}>
                <span className={p2pAllowed ? "font-medium text-ok" : "font-medium text-warn"}>{p2pAllowed ? "Peer sharing available" : "Peer sharing unavailable"}</span>
                {effectiveTor && <span className={torAllowed ? " text-ok" : " text-warn"}> · {torAllowed ? "Routing via Tor" : "Tor unavailable"}</span>}
              </p>
              {ongoing.some((t) => canStop(t.phase)) && <button type="button" disabled={sharing.hasBusyPrefix("stop:")} onClick={() => stopAll()} className="cloak-btn-secondary shrink-0 text-err">{sharing.isBusy("stop:all") ? "Stopping…" : "Stop All"}</button>}
            </div>
          )}
          {(unavailable || p2pAllowed) && <p className="text-[11.5px] text-sec">{unavailable ?? status?.posture.detail}</p>}
          {status?.fsProbe?.warning && <p role="status" className="text-[11.5px] text-warn">{status.fsProbe.warning}</p>}
          {stopResult && <p role="status" className="text-sec">{stopResult}</p>}
          {sharing.error && <p role="alert" className="text-err">{sharing.error}</p>}

          <SubtlePanel className="p-2.5 space-y-2">
            <span className="font-semibold text-[11.5px]">Community Spotlight</span>
            <p className="text-[11.5px] text-sec">Download verified open-weight models or help preserve models with few peers. Every file is verified before saving, and uploads stay off during downloads.</p>
            <div className="flex flex-wrap items-center gap-1.5">
              <button type="button" disabled={pfLoading || !canQueryControlPlane} onClick={loadPirateFaceHome} className="cloak-btn-secondary text-[11px]">{pfLoading ? "Loading Spotlight…" : "Load Live Spotlight"}</button>
              <button type="button" disabled={!canBrowseCatalog} onClick={() => { setHealth("endangered"); setSafeOnly(true); runBrowse({ health: "endangered", safeOnly: true }); }} className="cloak-btn-secondary text-[11px]">Browse Low-Availability (&lt;3)</button>
              <button type="button" disabled={!canBrowseCatalog} onClick={() => { setHealth("all"); runBrowse({ health: "all" }); }} className="cloak-btn-secondary text-[11px]">Browse All Verified Models</button>
            </div>
            {pfErr && <p role="alert" className="text-[11.5px] text-err">{pfErr}</p>}
            {pfHome && (
              <div className="space-y-1.5">
                {pfHome.spotlights.slice(0, 4).map((sp) => (
                  <SubtlePanel key={`${sp.repoId}:${sp.infohash}`} className="p-2 space-y-1 text-[11px]">
                    <p dir="auto" className="font-semibold">{sp.repoId}</p>
                    <ProgressBar percent={sp.progressPct} label={sp.repoId} tone="ok" />
                    <div className="flex flex-wrap items-center gap-1.5 text-muted tabular-nums">
                      <OrgTrustBadges isOfficial={sp.isOfficialOrg} typosquatOf={sp.typosquatOf} />
                      <span>{formatInt(sp.seeders)} / {formatInt(sp.targetSeeders)} peers ({sp.progressPct}%)</span>
                      {sp.sizeBytes > 0 && <span>· {formatBytes(sp.sizeBytes)}</span>}
                      <span className={sp.openfaceWitnessVerified ? "text-ok font-medium" : ""}>· {sp.openfaceWitnessVerified ? "OpenFace verified" : "SHA-256 verified"}</span>
                      <span>· {sp.license?.trim() || "License unspecified"}</span>
                      <button type="button" disabled={pfLookupLoading || !canQueryControlPlane} onClick={() => inspectPirateFaceRepo(sp.repoId, null, sp.license)} className="cloak-btn-secondary text-[11px]">Inspect Versions</button>
                    </div>
                  </SubtlePanel>
                ))}
                {pfHome.needsSeeders.length > 0 && (
                  <div className="flex flex-wrap items-center gap-1">
                    <span className="text-[11px] text-muted">Needs peers:</span>
                    {pfHome.needsSeeders.slice(0, 6).map((n) => (
                      <button key={n.repoId} type="button" disabled={pfLookupLoading || !canQueryControlPlane} onClick={() => inspectPirateFaceRepo(n.repoId, null, null)} className="cloak-btn-secondary text-[11px]">{n.repoId} · {formatInt(n.requestCount)}</button>
                    ))}
                  </div>
                )}
                <p className="text-[10.5px] text-muted">{pfHome.note}</p>
              </div>
            )}
            {pfLookupLoading && <p role="status" className="text-[11px] text-sec">Checking available model versions…</p>}
            {pfLookup && (() => {
              const active = sharing.isBusy(`pf:${pfLookup.repoId}`) || inProgress(pfLookup.infohash);
              const pin: PendingPirateFaceP2p = {
                repoId: pfLookup.repoId, expectedRevision: pfLookup.revision, expectedInfohash: pfLookup.infohash,
                expectedManifestFingerprint: pfLookup.manifestFingerprint ?? null, quant: pfLookup.activeQuant,
                includePatterns: pfIncludePatterns, licenseHint: pfLookup.license ?? pfLicenseHint,
              };
              const pfCautions = [pfLookup.pickleWarningFiles.length > 0 ? `Pickle (${pfLookup.pickleWarningFiles.length})` : null, pfLookup.hasPythonCode ? `Python (${Math.max(1, pfLookup.pythonWarningFiles.length)})` : null].filter(Boolean);
              return (
                <SubtlePanel className="p-2.5 space-y-1.5 text-[11px]">
                  <div className="flex items-center justify-between gap-2"><strong dir="auto">{pfLookup.repoId}</strong><button type="button" onClick={closePirateFaceLookup} className="cloak-btn-secondary text-[10.5px]">Close</button></div>
                  <p className="font-mono-cloak text-muted">rev {pfLookup.revision.slice(0, 12)} · {plural(pfLookup.seeders, "peer", "peers")} · {plural(pfLookup.files.length, "file", "files")}</p>
                  <div className="flex flex-wrap items-center gap-1.5"><OrgTrustBadges isOfficial={pfLookup.isOfficialOrg} typosquatOf={pfLookup.typosquatOf} /><span className={pfLookup.openfaceWitnessVerified ? "font-medium text-ok" : "text-sec"}>{pfLookup.openfaceWitnessVerified ? "OpenFace verified" : "SHA-256 verified"}</span>{pfCautions.length > 0 && <StatusPill tone="amber">Caution: {pfCautions.join(" · ")}</StatusPill>}<span className="text-muted">License: {(pfLookup.license ?? pfLicenseHint)?.trim() || "Unspecified (download-only)"}</span></div>
                  {pfLookup.quants.length > 1 && <div className="flex flex-wrap items-center gap-1.5"><select aria-label="Model version set" value={pfSelectedQuant} onChange={(e) => setPfSelectedQuant(e.target.value)} className="cloak-input text-[11px] flex-1 min-w-0">{pfLookup.quants.map((q) => <option key={q.quantId} value={q.quantId}>{q.label} ({q.quantId})</option>)}</select><button type="button" disabled={pfLookupLoading || !canQueryControlPlane} onClick={() => inspectPirateFaceRepo(pfLookup.repoId, pfSelectedQuant || null, pfLookup.license ?? pfLicenseHint)} className="cloak-btn-secondary text-[11px]">Load Version</button></div>}
                  {pfQuantOptions.length >= 2 && <select aria-label="Select model file size" value={pfSelectedOption} onChange={(e) => setPfSelectedOption(e.target.value)} className="cloak-input text-[11px] w-full"><option value="">All files ({pfLookup.files.length})</option>{pfQuantOptions.map((o) => <option key={o.id} value={o.id}>{o.displayName}</option>)}</select>}
                  {pfIncompleteQuant && <p className="text-warn">Selected split GGUF is missing shards and cannot run. Choose another quant or All files.</p>}
                  <div className="flex flex-wrap items-center gap-2">{pfLookup.hfBacked ? <button type="button" disabled={active || !httpsAllowed || pfIncompleteQuant} onClick={() => startPirateFaceDl(pin, false)} className="cloak-btn-primary text-[11px]">Download</button> : <button type="button" disabled={active || !p2pAllowed || pfIncompleteQuant} onClick={() => setPendingPfP2p(pin)} className="cloak-btn-secondary text-[11px]">Download via P2P…</button>}</div>
                  {pfLookup.hfBacked && posture.httpsBlockedReason && <p className="text-sec">{posture.httpsBlockedReason}</p>}
                  {pfLookup.hfBacked && <details className="text-[11px] text-sec"><summary className="block w-full cursor-pointer text-sec hover:text-ink">Advanced: Peer-to-peer download</summary><div className="mt-1.5 flex flex-wrap items-center gap-2"><button type="button" disabled={active || !p2pAllowed || pfIncompleteQuant} onClick={() => setPendingPfP2p(pin)} className="cloak-btn-secondary text-[11px]">Download via P2P…</button><span className="text-muted">{posture.p2pBlockedReason ?? "Uses public BitTorrent peers (requires confirmation)."}</span></div></details>}
                  <p className="text-[10.5px] text-muted">{pfLookup.note}</p>
                </SubtlePanel>
              );
            })()}
          </SubtlePanel>

          {checking.filter(c => !live.some(t => t.phase === "checking" && t.selection?.id === c.id)).map(c =>
            <div role="status" className="[overflow-wrap:anywhere]" key={c.id}>Checking files for {c.repoId}…<OpenFaceSources selection={c} /></div>)}
          {live.length > 0 && (
            <div className="space-y-1.5 border-t border-hairline pt-2">
              <p className="font-semibold text-[11.5px]">Transfers</p>
              {[...ongoing, ...recent].map((t) => {
                const active = transferInProgress(t.phase), choice = t.selection;
                const retryPatterns = (t.includePatterns ?? []).map((p) => p.trim()).filter(Boolean);
                const stopping = sharing.isBusy("stop:all") || sharing.isBusy(`stop:${t.id}`);
                const reason = t.kind === "seed" && t.phase === "completed" ? status?.coordinator.shares?.[t.id]?.pauseReasons[0] : null;
                const pct = t.totalBytes > 0 ? Math.min(100, Math.max(0, (t.downloadedBytes / t.totalBytes) * 100)) : 0;
                const phaseText = t.phase === "completed" && t.kind !== "seed" ? "Verified" : (TRANSFER_PHASE[t.phase] ?? t.phase);
                return (
                  <SubtlePanel key={t.id} className="p-2 space-y-1 text-[11px]">
                    <div className="flex flex-wrap items-center justify-between gap-2 min-w-0">
                      <div className="flex flex-wrap items-center gap-1.5 min-w-0 flex-auto">
                        <strong dir="auto" className="min-w-0">{t.repoId || t.id}</strong>
                        <span className="text-muted">{friendlyKind(t.kind)}</span>
                        <StatusPill tone={t.phase === "failed" ? "amber" : t.phase === "completed" ? "green" : "neutral"}>{phaseText}</StatusPill>
                      </div>
                      {canStop(t.phase) && <button type="button" disabled={stopping} onClick={() => stopAll(t.id)} className="cloak-btn-secondary shrink-0 text-[11px]">{stopping ? "Stopping…" : "Stop"}</button>}
                    </div>
                    {choice && <>
                      <p className="font-mono-cloak [overflow-wrap:anywhere]">{choice.revision} {choice.subset} {choice.partTotal > 0 && `· Part ${choice.partIndex} of ${choice.partTotal}`}</p>
                      <OpenFaceSources selection={choice} />
                    </>}
                    {retryPatterns.length > 0 && <p className="font-mono-cloak text-muted [overflow-wrap:anywhere]">Selected files: {retryPatterns.join(", ")}</p>}
                    {choice && t.phase === "failed" && httpsAllowed && !inProgress(choice.infohashV1) &&
                      (t.kind === "download-https" || (p2pAllowed && status?.workerBinaryAvailable)) &&
                      <button type="button" className="cloak-btn-secondary" onClick={() => t.kind === "download-https" ? startDl(choice, retryPatterns, false) : setPendingP2p({ selection: choice, includePatterns: retryPatterns })}>Retry {t.kind === "download-https" ? "Download" : "P2P"}</button>}
                    {!active && <button type="button" className="cloak-btn-secondary" onClick={() => setDismissed(prev => [...prev, t.id])}>Dismiss</button>}
                    {t.kind !== "seed" && t.totalBytes > 0 && (t.phase === "downloading" || t.phase === "verifying") && <ProgressBar percent={pct} label={t.repoId} tone="ok" />}
                    {t.phase === "verifying" && <p className="text-sec">Download finished. Cloak is checking the files. This step can’t be cancelled.</p>}
                    {reason && <p className="text-sec">{reason}</p>}
                    <p dir="ltr" className="tabular-nums text-muted">{t.kind !== "seed" && <>↓{formatBytes(t.downloadedBytes)} / {formatBytes(t.totalBytes)} · </>}↑{formatBytes(t.uploadedBytes)} · {plural(t.livePeers, "peer", "peers")}</p>
                    {t.error && <p className="text-err [overflow-wrap:anywhere]">{friendlySwarmError(t.error)}</p>}
                  </SubtlePanel>
                );
              })}
            </div>
          )}

          <div className="space-y-2 border-t border-hairline pt-2.5">
            <form className="flex flex-wrap gap-1.5" onSubmit={(e) => { e.preventDefault(); if (canBrowseCatalog && !browsing) runBrowse(); }}>
              <input aria-label="Search OpenFace models" value={query} onChange={(e) => { invalidateBrowse(); setQuery(e.target.value); }} maxLength={160} placeholder={offlineSnapshotOnly ? "Search local verified catalog (offline)…" : "Search community models (Qwen, Whisper, BGE)…"} className="cloak-input min-w-0 flex-auto" />
              <select aria-label="Filter model availability" value={health} onChange={(e) => { invalidateBrowse(); setHealth(e.target.value); }} className="cloak-input w-32 shrink-0">
                <option value="all">All availability</option><option value="endangered">Low availability</option><option value="vulnerable">Limited peers</option>
              </select>
              <label className="inline-flex shrink-0 items-center gap-1 text-[11.5px] text-sec"><input type="checkbox" checked={safeOnly} onChange={(e) => { invalidateBrowse(); setSafeOnly(e.target.checked); }} />Hide pickle &amp; Python</label>
              <label className="inline-flex shrink-0 items-center gap-1 text-[11.5px] text-sec"><input type="checkbox" checked={officialOnly} onChange={(e) => { invalidateBrowse(); setOfficialOnly(e.target.checked); }} />Official orgs only</label>
              <button type="submit" disabled={browsing || !canBrowseCatalog} className="cloak-btn-secondary shrink-0">{browsing ? "Loading…" : offlineSnapshotOnly ? "Search Local" : "Browse Catalog"}</button>
            </form>
            <div className="flex flex-wrap items-center gap-1.5 text-[11px]">
              <button type="button" onClick={switchToClearnetOpenFace} className="cloak-btn-secondary text-[11px]">openface.co</button>
              <button type="button" onClick={() => { invalidateBrowse(); setMirrorUrl(OPENFACE_ONION_URL); setUseTorControlPlane(true); setOfflineSnapshotOnly(false); }} className="cloak-btn-secondary text-[11px]">Tor .onion</button>
              <button type="button" onClick={() => { invalidateBrowse(); setOfflineSnapshotOnly(true); }} className="cloak-btn-secondary text-[11px]">Local Snapshot</button>
              <label className="inline-flex shrink-0 items-center gap-1 text-sec"><input type="checkbox" checked={useTorControlPlane} onChange={(e) => { invalidateBrowse(); setUseTorControlPlane(e.target.checked); }} />Route via Tor</label>
              <button type="button" disabled={snapshotSyncing || !canQueryControlPlane} onClick={syncSnapshot} className="cloak-btn-secondary text-[11px]">{snapshotSyncing ? "Syncing…" : "Sync Snapshot"}</button>
            </div>
            {snapshotInfo && <p className="text-[11px] tabular-nums text-muted">Local catalog: {formatInt(snapshotInfo.verifiedEntries)} verified{snapshotInfo.rejectedEntries > 0 ? ` · ${formatInt(snapshotInfo.rejectedEntries)} rejected` : ""}{snapshotInfo.notModified ? " · Up to date" : ""}{snapshotInfo.staleFallback ? " · Cached snapshot (offline fallback)" : ""}{snapshotInfo.viaTor ? " · via Tor" : ""}</p>}
            {!offlineSnapshotOnly && (
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="shrink-0 text-[11px] text-muted">Mirror:</span>
                <input aria-label="OpenFace mirror URL" dir="ltr" value={mirrorUrl} onChange={(e) => { invalidateBrowse(); setMirrorUrl(e.target.value); }} maxLength={256} className="cloak-input font-mono-cloak text-[11px] min-w-0 flex-auto" />
                {mirrorUrl.trim() !== "https://openface.co" && <button type="button" onClick={switchToClearnetOpenFace} className="cloak-btn-secondary shrink-0 text-[11px]">Reset</button>}
              </div>
            )}
            {!canBrowseCatalog && (
              <div className="space-y-1.5">
                {posture.catalogBlockedReason && <p className="text-sec">{posture.catalogBlockedReason}</p>}
                {(posture.canOfferClearnetOpenFaceSwitch || posture.canOfferLocalSnapshotSwitch) && (
                  <div className="flex flex-wrap items-center gap-1.5">
                    {posture.canOfferClearnetOpenFaceSwitch && <button type="button" onClick={switchToClearnetOpenFace} className="cloak-btn-secondary text-[11px]">Use openface.co</button>}
                    {posture.canOfferLocalSnapshotSwitch && <button type="button" onClick={() => { invalidateBrowse(); setOfflineSnapshotOnly(true); }} className="cloak-btn-secondary text-[11px]">Use Local Snapshot</button>}
                  </div>
                )}
              </div>
            )}
            {browse && (
              <div className="space-y-1.5">
                {browse.stats && <p className="text-[11px] tabular-nums text-muted">Catalog: {plural(browse.stats.verified_repos, "verified model", "verified models")} · {plural(browse.stats.active_swarm_seeders, "active peer", "active peers")} · {formatInt(browse.stats.endangered_count)} low availability</p>}
                {browse.items.length === 0 ? (
                  <SubtlePanel className="p-2.5 text-[11.5px] text-sec space-y-1">
                    <p>No listings on this page matched{query.trim() ? ` "${query.trim()}"` : ""}.{(safeOnly || officialOnly || health !== "all") ? " Try turning off Official orgs only, showing pickle/Python files, or setting availability to All." : ""}</p>
                    {browse.hasMore && <button type="button" disabled={loadingMore || !canBrowseCatalog} onClick={() => runBrowse({ append: true })} className="cloak-btn-secondary text-[11px]">{loadingMore ? "Loading next page…" : "Load next page"}</button>}
                  </SubtlePanel>
                ) : (
                  <>
                    {browse.items.slice(0, browseLimit).map((item) => {
                      const extraFmts = Math.max(0, item.formats.length - 4);
                      const { selection, downloadIssue } = item;
                      const active = inProgress(selection.infohashV1);
                      const quantOptions = groupGgufQuantOptions(item.files ?? []);
                      const selectedQuant = selectedQuantByItem[selection.id] ?? "";
                      const selectedOption = quantOptions.find((o) => o.id === selectedQuant);
                      const incompleteQuant = selectedOption?.isComplete === false;
                      const includePatterns = selectedOption?.includePatterns ?? [];
                      const targetBytes = selectedDownloadBytes(item.totalSizeBytes, selectedQuant, quantOptions);
                      const peerIssue = !item.locallyVerifiedWitnesses ? "Peer download requires an approved OpenFace signature." : posture.p2pBlockedReason;
                      const healthKey = item.health.trim().toLowerCase(), healthText = HEALTH_LABEL[healthKey] ?? (healthKey ? `${healthKey[0].toUpperCase()}${healthKey.slice(1)}` : "Availability unknown");
                      const rescueHint = endangeredRescueHint(item.health, item.seederCount, item.seedingEligible);
                      const cautions = [item.pickleWarningFiles.length > 0 ? `Pickle (${item.pickleWarningFiles.length})` : null, (item.hasPythonCode || (item.pythonWarningFiles?.length ?? 0) > 0) ? `Python (${item.pythonWarningFiles?.length ?? 1})` : null].filter(Boolean);
                      return (
                        <SubtlePanel key={selection.id} className="p-2.5 space-y-1.5">
                          <div className="flex flex-wrap items-center justify-between gap-2 min-w-0">
                            <span dir="auto" className="font-semibold [overflow-wrap:anywhere]">{item.repoId}</span>
                            <div className="flex flex-wrap items-center gap-2"><span className="text-[11px] tabular-nums text-muted">{formatBytes(targetBytes)}</span><button type="button" disabled={active || !!downloadIssue || !httpsAllowed || incompleteQuant} title="Verified HTTPS download (privacy-first default)" onClick={() => startDl(selection, includePatterns, false)} className="cloak-btn-primary text-[11px]">Download</button></div>
                          </div>
                          {!downloadIssue && quantOptions.length >= 2 && <select aria-label={`Select version for ${item.repoId}`} value={selectedQuant} onChange={(e) => setSelectedQuantByItem((prev) => ({ ...prev, [selection.id]: e.target.value }))} className="cloak-input text-[11px] w-full"><option value="">All files ({formatBytes(item.totalSizeBytes)})</option>{quantOptions.map((o) => <option key={o.id} value={o.id}>{o.displayName} · {formatBytes(o.totalBytes)}</option>)}</select>}
                          <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[11px] text-muted tabular-nums">
                            <OrgTrustBadges isOfficial={item.isOfficialOrg} typosquatOf={item.typosquatOf} /><span className={healthKey === "endangered" ? "font-medium text-warn" : "text-sec"} title={rescueHint ?? undefined}>{healthText}</span>{cautions.length > 0 && <StatusPill tone="amber">Caution: {cautions.join(" · ")}</StatusPill>}
                            <span>· {seederClarityLabel(item.seederCount)}</span><span>· License: {item.license?.trim() || "Unspecified"}</span><span title={item.verifiedWitnessLabels?.join(", ") || undefined}>· {item.locallyVerifiedWitnesses > 0 ? `Verified (${plural(item.locallyVerifiedWitnesses, "signer", "signers")})` : item.validSignatureCount ? "Unapproved signer" : "No verified signature"}</span>{item.formats.length > 0 && <span className="font-mono-cloak">· {item.formats.slice(0, 4).join(", ")}{extraFmts > 0 ? ` +${extraFmts}` : ""}</span>}
                          </div>
                          {downloadIssue ? <p className="text-sec">{downloadIssue}</p> : <>
                            {incompleteQuant && <p className="text-warn">Selected split GGUF is missing shards and cannot run. Choose another quant or All files.</p>}
                            {active && <p className="text-sec">A download for these files is in progress.</p>}
                            {!active && posture.httpsBlockedReason && <p className="text-sec">{posture.httpsBlockedReason}</p>}
                            {!active && rescueHint && <p className="text-[11px] text-muted">{rescueHint}</p>}
                            <details className="text-[11px] text-sec">
                              <summary className="block w-full cursor-pointer text-sec hover:text-ink">Files ({formatInt(item.files.length)}) &amp; advanced options</summary>
                              <div className="mt-1.5 space-y-1.5">
                                <p className="font-mono-cloak text-muted [overflow-wrap:anywhere]">{item.repoType} · {item.revision} {selection.subset} {selection.partTotal > 0 && `· Part ${selection.partIndex} of ${selection.partTotal}`}</p>
                                <OpenFaceSources selection={selection} />
                                <div className="flex flex-wrap items-center gap-2"><button type="button" disabled={active || !!downloadIssue || !!peerIssue || incompleteQuant} onClick={() => setPendingP2p({ selection, includePatterns })} className="cloak-btn-secondary text-[11px]" title={p2pAllowed ? "Join confined verified-first swarm (0 B upload until SHA-256)" : "Requires All modes + OS worker confinement"}>Download via P2P…</button>{peerIssue && <span className="text-muted">{peerIssue}</span>}</div>
                                {item.files.slice(0, 25).map(file => <p key={file.path} className="[overflow-wrap:anywhere]"><InlineExternalLink href={file.url} text={file.path} /> · {formatBytes(file.size)} · <span className="font-mono-cloak text-muted" title={`SHA-256: ${file.sha256}`}>sha256:{file.sha256.slice(0, 10)}…</span></p>)}
                                {item.files.length > 25 && <p className="text-muted">+{formatInt(item.files.length - 25)} more files in archive manifest.</p>}
                              </div>
                            </details>
                          </>}
                        </SubtlePanel>
                      );
                    })}
                    <div className="flex flex-wrap items-center gap-2 text-[11px] text-muted tabular-nums">
                      <span>Showing {Math.min(browseLimit, browse.items.length)} of {browse.items.length} loaded{browse.total > browse.items.length ? ` (${formatInt(browse.total)} total)` : ""}</span>
                      {browse.items.length > browseLimit && <button type="button" onClick={() => setBrowseLimit((n) => n + 12)} className="cloak-btn-secondary text-[11px]">Show more</button>}
                      {browse.items.length <= browseLimit && browse.hasMore && <button type="button" disabled={loadingMore || !canBrowseCatalog} onClick={() => runBrowse({ append: true })} className="cloak-btn-secondary text-[11px]">{loadingMore ? "Loading more…" : "Load more"}</button>}
                    </div>
                  </>
                )}
                <p dir="auto" className="text-[11px] text-muted">{browse.note}</p>
              </div>
            )}
          </div>

          {installs.length > 0 && (
            <div className="space-y-1 border-t border-hairline pt-2">
              <p className="font-semibold text-[11.5px]">Verified Local Bundles ({installs.length})</p>
              {installs.slice(0, installsLimit).map((inst) => {
                const starting = sharing.isBusy(`seed:${inst.installId}`);
                const exportingHf = sharing.isBusy(`hf:${inst.installId}`);
                const reason = seedBlock(inst.installId);
                return (
                  <SubtlePanel key={inst.installId} className="p-2 flex flex-wrap items-center justify-between gap-2 text-[11px] min-w-0">
                    <div className="min-w-0 flex-1 basis-48">
                      <p dir="auto" className="font-semibold">{inst.repoId || inst.installId}</p>
                      <p dir="ltr" className="font-mono-cloak text-muted tabular-nums">{inst.installId}{inst.licenseSpdx?.trim() ? ` · ${inst.licenseSpdx.trim()}` : ""} · {formatBytes(inst.totalBytes)}</p>
                      {!starting && reason && <p className="text-sec">{reason}</p>}
                    </div>
                    <button type="button" aria-label={`Show ${inst.repoId ?? inst.installId} in ${fileManagerLabel(platform)}`} title={`Show in ${fileManagerLabel(platform)}`} onClick={() => { setErr(null); void cloakIpc.showModelShareInstall(inst.installId).catch((e) => setErr(errText(e))); }} className="cloak-btn-secondary shrink-0"><FolderOpen aria-hidden="true" className="h-3.5 w-3.5" /></button>
                    <button type="button" disabled={exportingHf} onClick={() => exportHfCache(inst.installId)} className="cloak-btn-secondary shrink-0 text-[11px]" title="Export verified files to your standard Hugging Face cache using isolated copies">{exportingHf ? "Exporting…" : "Export to HF Cache"}</button>
                    <button type="button" disabled={!p2pAllowed || starting || Boolean(reason)} onClick={() => setPendingSeedId(inst.installId)} className="cloak-btn-secondary shrink-0 text-[11px]">{starting ? "Starting…" : "Share (1 MiB/s)"}</button>
                  </SubtlePanel>
                );
              })}
              {installs.length > installsLimit && <ShowMoreFooter shown={installsLimit} total={installs.length} onMore={() => setInstallsLimit((n) => n + 12)} />}
            </div>
          )}

          <div className="border-t border-hairline pt-2">
            <Disclosure title="Match Existing Local Models" subtitle="Scan Ollama, LM Studio, HF Cache, llama.cpp, or ComfyUI folders offline" open={crossSeedOpen} onToggle={() => { const next = !crossSeedOpen; setCrossSeedOpen(next); if (next && crossSeedRoots.length === 0) loadCrossSeedRoots(); }}>
              <div className="space-y-2 text-[11.5px]">
                <p className="text-sec">Matches local model files offline against your local verified catalog. Complete permissive-license matches are copied safely into Cloak without enabling sharing.</p>
                {!snapshotInfo && (
                  <div className="flex flex-wrap items-center gap-2">
                    <p className="text-warn">Sync Local Snapshot first so Cloak can match models offline.</p>
                    {canQueryControlPlane && <button type="button" disabled={snapshotSyncing} onClick={syncSnapshot} className="cloak-btn-secondary text-[11px]">{snapshotSyncing ? "Syncing…" : "Sync Snapshot"}</button>}
                  </div>
                )}
                {crossSeedRoots.length > 0 && (
                  <div className="space-y-1">
                    {crossSeedRoots.map((r) => (
                      <label key={r.path} className="flex items-start gap-1.5 text-[11px]">
                        <input type="checkbox" checked={crossSeedSelected.includes(r.path)} onChange={(e) => setCrossSeedSelected((prev) => e.target.checked ? [...prev, r.path] : prev.filter((p) => p !== r.path))} />
                        <span className="min-w-0"><strong>{r.label}</strong> <span className="font-mono-cloak text-muted [overflow-wrap:anywhere]">{r.path}</span></span>
                      </label>
                    ))}
                  </div>
                )}
                <div className="flex flex-wrap gap-1.5">
                  <input aria-label="Optional extra folder for cross-seeding" value={crossSeedCustomDir} onChange={(e) => setCrossSeedCustomDir(e.target.value)} placeholder="Optional extra folder (external drive or NAS)…" className="cloak-input font-mono-cloak text-[11px] min-w-0 flex-1" />
                  <button type="button" onClick={async () => { const p = await pickFolderDialog(); if (p) setCrossSeedCustomDir(p); }} className="cloak-btn-secondary text-[11px]">Browse…</button>
                  <button type="button" disabled={sharing.isBusy("cs:roots")} onClick={loadCrossSeedRoots} className="cloak-btn-secondary text-[11px]">Refresh Folders</button>
                  <button type="button" disabled={sharing.isBusy("cs:scan") || effectiveCrossSeedDirs.length === 0} onClick={scanCrossSeed} className="cloak-btn-secondary text-[11px]">{sharing.isBusy("cs:scan") ? "Scanning…" : "Scan Selected"}</button>
                </div>
                {crossSeedErr && <p role="alert" className="text-err">{crossSeedErr}</p>}
                {crossSeedScan && (
                  <div className="space-y-1.5">
                    <p className="text-[11px] tabular-nums text-muted">Scanned {plural(crossSeedScan.stats.filesVisited, "file", "files")} · {formatInt(crossSeedScan.stats.filesHashed)} hashed · {formatInt(crossSeedScan.stats.cacheHits)} cached · {plural(crossSeedScan.stats.fullRepos, "complete match", "complete matches")}</p>
                    {crossSeedScan.matches.length === 0 ? <p className="text-sec">No verified model files matched in the selected folders.</p> : crossSeedScan.matches.slice(0, 15).map((m) => (
                      <SubtlePanel key={`${m.infohashV2}:${m.revision}`} className="p-2 space-y-1 text-[11px]">
                        <p dir="auto" className="font-semibold">{m.repoId}</p>
                        <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                          <OrgTrustBadges isOfficial={m.isOfficialOrg} typosquatOf={m.typosquatOf} />
                          <span className={m.fullMatch ? "font-medium text-ok" : "text-sec"}>{m.fullMatch ? `Complete (${m.matchedFiles.length}/${m.totalFiles})` : `Partial (${m.matchedFiles.length}/${m.totalFiles})`}</span>
                          <span className="text-muted tabular-nums">{formatBytes(m.matchedBytes)} · {m.license?.trim() || "License unspecified"}</span>
                          {m.alreadyInstalled ? <span className="font-medium text-ok">Already in Cloak</span>
                            : m.fullMatch && m.seedingEligible ? <button type="button" disabled={sharing.isBusy(`cs:ingest:${m.infohashV2}`)} onClick={() => ingestCrossSeed(m)} className="cloak-btn-secondary text-[11px]">{sharing.isBusy(`cs:ingest:${m.infohashV2}`) ? "Adding…" : "Add to Cloak"}</button>
                            : <span className="text-muted">{!m.fullMatch ? "Partial match (complete model required)" : (m.seedingDenialReason ?? "Not eligible for sharing")}</span>}
                        </div>
                      </SubtlePanel>
                    ))}
                  </div>
                )}
              </div>
            </Disclosure>
          </div>

          {msg && <p dir="auto" role="status" className="text-[11.5px] text-sec [overflow-wrap:anywhere]">{msg}</p>}
          {err && <p dir="auto" role="alert" className="text-[11.5px] text-err [overflow-wrap:anywhere]">{err}</p>}
          {downloadError && <div dir="ltr" role="alert" className="text-[11.5px] text-err [overflow-wrap:anywhere]">
            {downloadError.earlier ? <>
              Earlier {downloadError.attempt} Review the latest listing before retrying.
              <details><summary className="block w-full cursor-pointer font-medium">Original download error</summary>{downloadError.reason}</details>
            </> : <>{downloadError.attempt} {downloadError.reason}</>}
          </div>}
          <form className="flex gap-1.5 border-t border-hairline pt-2.5" onSubmit={(e) => { e.preventDefault(); inspect(); }}>
            <input aria-label="Torrent file path, magnet URI, or 64-char SHA-256" value={input} onChange={(e) => { inspectSeqRef.current++; setInput(e.target.value); setResult(null); setShaFind(null); setLastSha(""); setShaOnlineLoading(false); setErr(null); }} maxLength={2048} placeholder="Local .torrent, magnet: URI, or 64-char file SHA-256 (offline)…" className="cloak-input font-mono-cloak min-w-0 flex-1" />
            <button type="submit" disabled={!input.trim()} className="cloak-btn-secondary shrink-0">Inspect</button>
          </form>
          {shaFind && (
            <SubtlePanel className="p-2.5 space-y-1.5 text-[11.5px]">
              {shaFind.openfaceHits.map((h) => (
                <div key={`${h.repoId}:${h.revision}:${h.filePath}`}>
                  <p dir="auto" className="font-semibold">OpenFace Snapshot · {h.repoId} · {h.filePath}</p>
                  <p className="font-mono-cloak text-[11px] text-muted">rev {h.revision.slice(0, 12)} · {formatBytes(h.sizeBytes)} · {plural(h.locallyVerifiedWitnesses, "approved witness", "approved witnesses")} · {h.license ?? "Unspecified"}</p>
                </div>
              ))}
              {shaFind.piratefaceHits.map((h) => (
                <div key={`${h.repoId}:${h.path}:${h.sha256}`}>
                  <p dir="auto" className="font-semibold">Pirate Face · {h.repoId} · {h.path}</p>
                  {h.revision && <p className="font-mono-cloak text-[11px] text-muted">rev {h.revision.slice(0, 12)}{h.infohash ? ` · ih ${h.infohash}` : ""}</p>}
                </div>
              ))}
              {shaFind.piratefaceStatus === "skipped" && (
                <div className="space-y-1">
                  {shaFind.openfaceHits.length === 0 && <p className="text-sec">No matches in the local OpenFace snapshot (offline lookup, zero network egress).</p>}
                  {canQueryControlPlane && lastSha && <button type="button" disabled={shaOnlineLoading} onClick={() => runShaFind(lastSha, true)} className="cloak-btn-secondary text-[11px]">{shaOnlineLoading ? "Checking Pirate Face…" : shaFind.openfaceHits.length > 0 ? "Also Search Pirate Face Online" : "Search Pirate Face Online"}</button>}
                </div>
              )}
              {shaFind.piratefaceStatus === "ok" && shaFind.openfaceHits.length === 0 && shaFind.piratefaceHits.length === 0 && <p className="text-sec">No provenance matches found in the local OpenFace snapshot or Pirate Face.</p>}
              {shaFind.piratefaceStatus === "unavailable" && (
                <div className="space-y-1">
                  <p className="text-warn">Pirate Face unavailable: {shaFind.piratefaceError ?? "Lookup failed."}</p>
                  {canQueryControlPlane && lastSha && <button type="button" disabled={shaOnlineLoading} onClick={() => runShaFind(lastSha, true)} className="cloak-btn-secondary text-[11px]">{shaOnlineLoading ? "Retrying Pirate Face…" : "Retry Pirate Face"}</button>}
                </div>
              )}
              {shaFind.piratefaceStatus === "policyDenied" && <p className="text-sec">Pirate Face online lookup blocked: {shaFind.piratefaceError ?? "Disallowed by current security profile."}</p>}
            </SubtlePanel>
          )}
          {result && (
            <SubtlePanel className="p-2.5 space-y-1 text-[11.5px]">
              {result.torrent ? (() => {
                const b = Number(result.torrent.totalBytesDecimal);
                const sizeText = Number.isFinite(b) && b >= 0 ? `${formatBytes(b)} (${b.toLocaleString()} bytes)` : `${result.torrent.totalBytesDecimal} B`;
                const p = result.torrent.pickleWarningFiles ?? [];
                return (
                  <>
                    <p dir="auto" className="font-semibold [overflow-wrap:anywhere]">{result.torrent.name} · {plural(result.torrent.fileCount, "file", "files")} · {sizeText} · {result.torrent.isHybridV2 ? "Hybrid v1+v2" : "v1"} · Inspect Only</p>
                    <p className="font-mono-cloak text-[11px] text-muted break-all">infohash_v1: {result.torrent.infohashV1}</p>
                    {result.torrent.infohashV2 && <p className="font-mono-cloak text-[11px] text-muted break-all">infohash_v2: {result.torrent.infohashV2}</p>}
                    {p.length > 0 && <p className="text-[11px] text-warn [overflow-wrap:anywhere]" title={p.join("\n")}>Caution: {plural(p.length, "pickle file", "pickle files")} ({p.slice(0, 3).join(", ")}{p.length > 3 ? ` +${p.length - 3} more` : ""})</p>}
                  </>
                );
              })() : result.magnet ? (
                <>
                  <p className="font-semibold [overflow-wrap:anywhere]">{result.magnet.displayName ?? "Magnet URI"} · {result.magnet.isHybridV2 ? "OpenFace Hybrid v1+v2" : "v1"} · Inspect Only</p>
                  <p className="font-mono-cloak text-[11px] text-muted break-all">infohash_v1: {result.magnet.infohashV1}</p>
                  {result.magnet.infohashV2 && <p className="font-mono-cloak text-[11px] text-muted break-all">infohash_v2: {result.magnet.infohashV2}</p>}
                  <p className="text-[11px] text-sec">{result.magnet.note}</p>
                </>
              ) : null}
            </SubtlePanel>
          )}
          <div className="flex flex-wrap gap-1.5 pt-1">
            <OutsideLink href="https://openface.co" label="OpenFace" />
            <OutsideLink href="https://pirateface.co" label="PirateFace" />
            <OutsideLink href="https://github.com/openface-ai/openface" label="OpenFace GitHub" />
            <OutsideLink href="https://github.com/pirateface/pirateface_cli" label="PirateFace CLI" />
            <OutsideLink href="https://github.com/TheFreeIntelligenceCompany/modeltorrent" label="ModelTorrent" />
            <OutsideLink href="https://github.com/ikatson/rqbit" label="rqbit" />
          </div>
        </div>
      </Disclosure>
      <ConfirmModal open={pendingP2p !== null} title="Join Public BitTorrent Swarm?" confirmLabel="Download via Confined P2P" onClose={() => setPendingP2p(null)} onConfirm={() => { if (pendingP2p) startDl(pendingP2p.selection, pendingP2p.includePatterns, true); setPendingP2p(null); }} body={<p dir="ltr" className="text-[12.5px] text-sec [overflow-wrap:anywhere]">Downloading <strong>{pendingP2p?.selection.repoId} at {pendingP2p?.selection.revision}</strong>{pendingP2p && pendingP2p.includePatterns.length > 0 ? ` (selected quant: ${pendingP2p.includePatterns.join(", ")})` : ""} from {pendingP2p?.selection.mirrorUrl} over BitTorrent exposes your IP address to public trackers and peers. Cloak runs the worker inside OS confinement with model-payload upload disabled until every file passes full SHA-256 verification. Seeding stays OFF afterward unless you separately enable it.</p>} />
      <ConfirmModal open={pendingPfP2p !== null} title="Join Pirate Face BitTorrent Swarm?" confirmLabel="Download via Confined P2P" onClose={() => setPendingPfP2p(null)} onConfirm={() => { if (pendingPfP2p) startPirateFaceDl(pendingPfP2p, true); setPendingPfP2p(null); }} body={<p dir="ltr" className="text-[12.5px] text-sec [overflow-wrap:anywhere]">Downloading <strong>{pendingPfP2p?.repoId} at {pendingPfP2p?.expectedRevision}</strong>{pendingPfP2p && pendingPfP2p.includePatterns.length > 0 ? ` (selected quant: ${pendingPfP2p.includePatterns.join(", ")})` : ""} from the Pirate Face community swarm over BitTorrent exposes your IP address to public trackers and peers. Cloak verifies every file’s SHA-256 inside OS confinement with uploads disabled during download. Seeding stays OFF afterward unless you separately enable it.</p>} />
      <ConfirmModal open={pendingSeedId !== null && !seedBlocked} title="Share this model?" confirmLabel="Start Seeding" onClose={() => setPendingSeedId(null)} onConfirm={() => { if (pendingSeedId) startSeed(pendingSeedId); setPendingSeedId(null); }} body={<p className="text-[12.5px] text-sec [overflow-wrap:anywhere]">Cloak will share <strong>{status?.coordinator.installs?.[pendingSeedId ?? ""]?.repoId ?? pendingSeedId}</strong> read-only. Public BitTorrent peers and trackers can see your IP address. Uploads are capped at 1 MiB/s for up to 24 hours or 10 GiB. Click Stop or leave All modes to end sharing. Cloak waits up to three seconds for confirmation and warns you if it can’t confirm.</p>} />
    </>
  );
}

/** Approved Local Folders (RAG) manager, hosted inside Local -> Offline Packs -> Local Access. */
export function LocalFoldersSection({ platform, ragFolders, onRefreshRag, onAnnounce }: { platform: AppStateSnapshot["platform"]; ragFolders: RagFolderDto[]; onRefreshRag: () => Promise<RagFolderDto[]>; onAnnounce: (msg: string) => void }) {
  const [showManual, setShowManual] = useState(false), [manualPath, setManualPath] = useState(""), [ragSize, setRagSize] = useState<RagIndexSize | null>(null);
  const [query, setQuery] = useState(""), [hits, setHits] = useState<RagHitDto[] | null>(null), [folderLimit, setFolderLimit] = useState(50), op = useKeyedAsync(), searchSeqRef = useRef(0);
  useEffect(() => { void cloakIpc.getRagIndexSize().then(setRagSize, (e) => op.setError(errText(e))); }, [ragFolders]);
  const addByPath = (raw: string) => { const t = raw.trim(); if (!t) return op.setError("Enter a valid folder path on this PC."); void op.run("add", async () => { const a = await cloakIpc.addRagFolder(t); await onRefreshRag(); setManualPath(""); setShowManual(false); onAnnounce(`Indexed ${a.name} (${plural(a.fileCount, "file", "files")}, ${plural(a.chunkCount, "passage", "passages")})`); }); };

  return (
    <>
      <SectionCard headingId="rag-heading" title="Local Folders" className="p-5 space-y-4" actions={<>
        <button type="button" onClick={() => { op.clearError(); setShowManual(true); }} className="cloak-btn-secondary">Enter path…</button>
        <button type="button" disabled={op.isBusy("add")} className="cloak-btn-primary inline-flex items-center gap-1.5" onClick={async () => { op.clearError(); if (!isTauriRuntime()) return setShowManual(true); try { const p = await pickFolderDialog(); if (p) addByPath(p); } catch (e) { op.setError(errText(e)); } }}><FolderPlus aria-hidden="true" className="h-3.5 w-3.5" />{op.isBusy("add") ? "Indexing…" : "Add folder…"}</button>
      </>}>
        <p className="text-[12.5px] text-sec">Indexes Markdown and plain-text notes, with their tags and links. Skips <code className="font-mono-cloak">.env</code> files, keys, <code className="font-mono-cloak">.git</code> and <code className="font-mono-cloak">.obsidian</code>. Your files never leave this PC.</p>
        {op.error && <p role="alert" className="text-[12.5px] text-err">{op.error}</p>}
        {!ragFolders.length ? <SubtlePanel className="p-4 text-[12.5px] text-sec">No folders yet. Click <strong>Add folder…</strong> so Local Chat can answer from your notes and cite the exact lines.</SubtlePanel> : (
          <div>
            <div className="cloak-subtle divide-y divide-hairline">{ragFolders.slice(0, folderLimit).map((f) => { const busy = op.isBusy(`re:${f.id}`), removing = op.isBusy(`rm:${f.id}`); return (
              <div key={f.id} className="p-3.5 space-y-2">
                <div className="flex flex-wrap items-start justify-between gap-2">
                  <div className="min-w-0 flex-1 space-y-0.5"><div className="flex flex-wrap items-center gap-2"><BookOpen aria-hidden="true" className="h-4 w-4 shrink-0 text-sec" /><span className="text-[13.5px] font-semibold [overflow-wrap:anywhere]">{f.name}</span>{f.watching && <span className="text-[11.5px] font-medium text-ok">Watching</span>}</div><p className="font-mono-cloak min-w-0 truncate text-[11.5px] text-muted" title={f.path}>{f.path}</p></div>
                  <div className="flex shrink-0 items-center gap-1.5">
                    <button type="button" disabled={busy || removing} className="cloak-btn-secondary inline-flex items-center gap-1" onClick={() => void op.run(`re:${f.id}`, async () => { const u = await cloakIpc.reindexRagFolder(f.id); await onRefreshRag(); onAnnounce(`Reindexed ${u.name} (${plural(u.chunkCount, "passage", "passages")})`); })}><RefreshCw aria-hidden="true" className={`h-3.5 w-3.5 ${busy ? "animate-spin" : ""}`} />{busy ? "Reindexing…" : "Reindex"}</button>
                    <button type="button" disabled={removing || busy} aria-label={`Remove ${f.name}`} className="cloak-btn-secondary inline-flex items-center gap-1" onClick={() => void op.run(`rm:${f.id}`, async () => { searchSeqRef.current += 1; await cloakIpc.removeRagFolder(f.id); await onRefreshRag(); setHits(null); onAnnounce(`Removed ${f.name} from local index`); })}><Trash2 aria-hidden="true" className="h-3.5 w-3.5" />Remove</button>
                  </div>
                </div>
                <div className="flex flex-wrap items-center gap-3.5 text-[11.5px] tabular-nums text-sec"><span>{plural(f.fileCount, "file", "files")}</span><span>{plural(f.chunkCount, "passage", "passages")}</span><span className="inline-flex items-center gap-1"><Hash aria-hidden="true" className="h-3 w-3" />{plural(f.tagCount, "tag", "tags")}</span><span className="inline-flex items-center gap-1"><Link2 aria-hidden="true" className="h-3 w-3" />{plural(f.wikilinkCount, "link", "links")}</span>{f.lastIndexedAt && <span className="text-muted">Indexed {formatRelativeTime(f.lastIndexedAt)}</span>}</div>
              </div>
            ); })}</div>
            <ShowMoreFooter shown={Math.min(folderLimit, ragFolders.length)} total={ragFolders.length} onMore={() => setFolderLimit((n) => n + 50)} />
          </div>
        )}
        {(ragFolders.length > 0 || (ragSize?.chunkCount ?? 0) > 0) && (
          <div className="flex flex-wrap items-center justify-between gap-2">
            <p className="text-[12px] tabular-nums text-sec">Index: {ragSize ? `${plural(ragSize.fileCount, "file", "files")} · ${plural(ragSize.chunkCount, "passage", "passages")} · ${formatBytes(ragSize.bytes)}` : "…"}</p>
            <button type="button" disabled={op.isBusy("clear") || !ragSize || ragSize.chunkCount === 0} className="cloak-btn-secondary inline-flex items-center gap-1" onClick={() => void op.run("clear", async () => { searchSeqRef.current += 1; setRagSize(await cloakIpc.clearRagIndex()); await onRefreshRag(); setHits(null); onAnnounce("Cleared the folder index"); })}><Trash2 aria-hidden="true" className="h-3.5 w-3.5" />{op.isBusy("clear") ? "Clearing…" : "Clear Index"}</button>
          </div>
        )}
        <div className="space-y-3 border-t border-hairline pt-3">
          <form className="space-y-1.5" onSubmit={(e) => { e.preventDefault(); const q = query.trim(); if (!q) { searchSeqRef.current += 1; return setHits(null); } const seq = ++searchSeqRef.current; void op.run("search", async () => { const res = await cloakIpc.searchRag(q, 6); if (searchSeqRef.current === seq) setHits(res); }); }}>
            <label htmlFor="rag-search-input" className="text-[12.5px] font-semibold block">Search notes</label>
            <div className="flex gap-2"><input id="rag-search-input" type="search" value={query} onChange={(e) => setQuery(e.target.value)} disabled={!ragFolders.length} placeholder={ragFolders.length ? "Search words, #tags or [[links]]…" : "Add a folder to search it…"} className="cloak-input min-w-0 flex-1" /><button type="submit" disabled={op.isBusy("search") || !ragFolders.length || !query.trim()} className="cloak-btn-secondary shrink-0 inline-flex items-center gap-1.5"><Search aria-hidden="true" className="h-3.5 w-3.5" />{op.isBusy("search") ? "Searching…" : "Search"}</button></div>
          </form>
          {hits !== null && (
            <div className="space-y-2">{!hits.length ? <p className="text-[12px] text-muted">No matches for &ldquo;{query}&rdquo;.</p> : hits.map((h, idx) => (
              <article key={`${h.folderId}-${h.relativePath}-${h.citation}-${idx}`} className="cloak-subtle p-3 space-y-1.5">
                <div className="flex flex-wrap items-center justify-between gap-2"><div className="flex flex-wrap items-center gap-2 min-w-0"><code className="font-mono-cloak text-[11.5px] font-semibold min-w-0 truncate text-ink" title={`${h.relativePath}#${h.citation}`}>{h.relativePath}#{h.citation}</code>{h.title && <span className="text-[11.5px] text-sec">· {h.title}</span>}</div><span className="tabular-nums text-[11px] text-muted">Score {h.score.toFixed(2)}</span></div>
                <p className="text-[12.5px] leading-relaxed text-sec [overflow-wrap:anywhere]">{h.snippet}</p>
                {(h.tags.length > 0 || h.wikilinks.length > 0) && (
                  <div className="flex flex-wrap gap-1.5 pt-0.5">
                    <CollapsiblePills items={h.tags.map((t) => `#${t}`)} limit={4} className="flex flex-wrap gap-1.5" pillClassName="max-w-[200px] truncate rounded-full bg-ok-bg px-2 py-0.5 text-[11px] font-medium text-ok" />
                    <CollapsiblePills items={h.wikilinks.map((l) => `[[${l}]]`)} limit={4} className="flex flex-wrap gap-1.5" pillClassName="max-w-[200px] truncate rounded-full bg-hover px-2 py-0.5 text-[11px] text-sec" />
                  </div>
                )}
              </article>
            ))}</div>
          )}
        </div>
      </SectionCard>
      <Modal open={showManual} title="Add Folder" subtitle="Indexed on this PC. Skips .env files, private keys and .git." onClose={() => setShowManual(false)}>
        <form onSubmit={(e) => { e.preventDefault(); addByPath(manualPath); }} className="space-y-4">
          <FormRow label="Folder path" htmlFor="manual-rag-path" error={op.error}><input id="manual-rag-path" type="text" data-autofocus value={manualPath} onChange={(e) => setManualPath(e.target.value)} placeholder={platform === "linux" ? "/home/you/Documents/ObsidianVault" : "C:\\Users\\you\\Documents\\ObsidianVault"} className="cloak-input font-mono-cloak w-full" /></FormRow>
          <ConfirmActionBar confirmLabel="Index Folder" busyLabel="Indexing…" busy={op.isBusy("add")} submitType="submit" onCancel={() => setShowManual(false)} />
        </form>
      </Modal>
    </>
  );
}
