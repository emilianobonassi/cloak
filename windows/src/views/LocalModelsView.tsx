import { useCallback, useEffect, useRef, useState } from "react";
import { BookOpen, CheckCircle2, Copy, Download, FileCode2, FolderOpen, FolderPlus, Gauge, HardDrive, Hash, Link2, MessageSquare, Pause, Pin, Play, Search, Server, ShieldAlert, ShieldCheck, Square, Trash2, X } from "lucide-react";
import { FREE_MEMORY_OPTS, RESPONSE_EFFORT_META, formatRelativeTime, type AppStateSnapshot, type CrossSeedRepoMatchDto, type CrossSeedScanResultDto, type DiscoveredLocalServerDto, type DiscoveredModelRootDto, type EncryptedKvCacheStatusDto, type EvaluatedMatrixModelDto, type ExtendedEvalSummaryDto, type FreeMemory, type GgufCatalogSnapshotDto, type GgufModelStatusDto, type HfRepoInspectionDto, type HfSearchResponseDto, type LiveModelShareTransferDto, type LocalModelCategory, type LocalTorrentInspectDto, type ManagedLlamaStatusDto, type ModelArtifactDto, type ModelShareStatusDto, type ModelUpdateInfoDto, type OfflineReadinessReportDto, type OpenFaceBrowseResponseDto, type OpenFaceSelectionDto, type OpenFaceSnapshotSyncDto, type PinnedArtifactStoreDto, type PirateFaceHomeDto, type PirateFaceLookupDto, type PlatformIsolationPostureDto, type ProfileComparisonReportDto, type RagFolderDto, type RagHitDto, type RagIndexSize, type ResponseEffort, type RewordingModelDto, type Sha256ProvenanceResponseDto, type UnfilteredAdapterDto, type UserModelOverridesReportDto } from "../types/cloak";
import { downloadWord, errText, formatBytes, formatGbValue, formatGib, formatInt } from "../lib/format";
export { downloadWord, formatBytesProgress } from "../lib/format";
import { useKeyedAsync, usePolling, useSeqGuard } from "../lib/hooks";
import { cloakIpc, isTauriRuntime, pickFolderDialog, pickLocalFile, plural } from "../lib/ipc";
import { LOCAL_MODEL_CATEGORIES, externalDecisionLaunchCommands, isCatalogVisibleOnDesktop, isExternalDecisionModel, isFeatured32GbModel, isGgufRunnable, resolveLocalModelCategory, startManagedLlamaChecked, useModelDownloads } from "../lib/localModels";
import { moveRovingFocus } from "../lib/navigation";
import { fileManagerLabel } from "../lib/platform";
import { NON_SCIENTIFIC_CANDIDATES, SCIENTIFIC_CANDIDATES, candidateResources } from "../lib/modelCandidates";
import { checkDownloadDiskSpace, checkSimpleModelDiskSpace, endangeredRescueHint, evaluateSwarmPosture, formatSmokeRunSummary, friendlySwarmError, groupGgufQuantOptions, seederClarityLabel, selectedDownloadBytes, type SwarmQuantOption } from "../lib/swarmClient";
import { ConfirmModal, CopySnippet, Disclosure, Modal, SegmentedControl, StatusPill } from "../components/Controls";
import { OutsideLink } from "../components/Feedback";
import { AlertBanner, CollapsiblePills, ConfirmActionBar, CopyablePathRow, FormRow, ItemRow, ModelProgressStrip, PaginatedList, ProgressBar, RefreshButton, SectionCard, SettingRow, StatusNote, SubtlePanel, ToggleRow } from "../components/primitives";

const STANDARD_SERVERS = ["Ollama", "LM Studio", "llama-server", "vLLM", "SGLang", "Splash", "Jan"];
const ROLE_LABELS: Record<string, string> = { everyday: "Everyday", fastSmall: "Fast & small", codingTools: "Coding & tools", specialist: "Specialist" };
const GGUF_BADGE: Record<string, string> = { vision: "Vision", audio: "Audio", embeddings: "Embeddings", decision: "Decision", speculative: "Speculative", moe: "MoE" };
const CHECK_OUTCOME: Record<string, string> = { passed: "Passed", failed: "Failed", skipped: "Skipped", inconclusive: "Inconclusive" };
const TRANSFER_PHASE: Record<string, string> = { checking: "Checking…", starting: "Starting…", downloading: "Downloading", verifying: "Verifying…", stopping: "Stopping…", seeding: "Sharing", completed: "Completed", failed: "Failed", cancelled: "Cancelled", stopped: "Stopped" };
const TRANSFER_KIND: Record<string, string> = { "download-https": "HTTPS", "download-p2p": "P2P · No upload", seed: "Upload" };
const HEALTH_LABEL: Record<string, string> = { endangered: "Low availability", vulnerable: "Limited peers", healthy: "Available" };
const MATRIX_STATUS_MSG: Record<string, string> = { offline: "Offline · Using local list", upToDate: "List unchanged", updated: "List updated" };
const VERDICT_META: Record<string, { cls: string; label: string }> = { supported: { cls: "text-ok", label: "Supported" }, experimental: { cls: "text-warn", label: "Experimental" }, unsupported: { cls: "text-sec", label: "Unsupported" }, metadataIncomplete: { cls: "text-warn", label: "Metadata incomplete" } };
const INLINE_LINK = "text-[11px] text-sec underline-offset-2 break-all";
const hostPort = (u: string) => { try { return new URL(u).host; } catch { return u; } };
const cautionTags = (pickleFiles: string[], hasPython?: boolean, pythonFiles?: string[]) => [
  ...(pickleFiles.length > 0 ? [`Pickle (${pickleFiles.length})`] : []),
  ...(hasPython || (pythonFiles?.length ?? 0) > 0 ? [`Python (${Math.max(1, pythonFiles?.length ?? 0)})`] : []),
];
const HfLink = ({ repo, label, className = "" }: { repo: string; label: string; className?: string }) => <OutsideLink href={`https://huggingface.co/${repo}`} label={repo} name={label} variant="inline" className={`${INLINE_LINK} font-mono-cloak ${className}`} />;
const PauseCancel = ({ name, onPause, onCancel }: { name: string; onPause: () => void; onCancel: () => void }) => (<><button type="button" aria-label={`Pause ${name}`} onClick={onPause} className="cloak-btn-secondary inline-flex items-center gap-1"><Pause aria-hidden="true" className="h-3 w-3" />Pause</button><button type="button" aria-label={`Cancel ${name}`} onClick={onCancel} className="cloak-btn-secondary inline-flex items-center gap-1"><X aria-hidden="true" className="h-3.5 w-3.5" />Cancel</button></>);
const CautionBadge = ({ pickleFiles, hasPython, pythonFiles }: { pickleFiles: string[]; hasPython?: boolean; pythonFiles?: string[] }) => { const tags = cautionTags(pickleFiles, hasPython, pythonFiles); return tags.length > 0 ? <StatusPill tone="amber">Caution: {tags.join(" · ")}</StatusPill> : null; };
const InfohashLines = ({ v1, v2 }: { v1: string; v2?: string | null }) => (<><p className="font-mono-cloak text-[11px] text-muted break-all">infohash_v1: {v1}</p>{v2 && <p className="font-mono-cloak text-[11px] text-muted break-all">infohash_v2: {v2}</p>}</>);
const VerifiedBadge = ({ openface, prefix = "" }: { openface?: boolean; prefix?: string }) => <span className={openface ? "font-medium text-ok" : "text-sec"}>{prefix}{openface ? "OpenFace verified" : "SHA-256 verified"}</span>;
const DownloadBtn = ({ label, name, disabled, onClick, secondary = false }: { label: string; name: string; disabled?: boolean; onClick: () => void; secondary?: boolean }) => (
  <button type="button" aria-label={`${label} ${name}`} disabled={disabled} onClick={onClick} className={`${secondary ? "cloak-btn-secondary" : "cloak-btn-primary"} inline-flex items-center gap-1.5`}><Download aria-hidden="true" className="h-3.5 w-3.5" />{label}</button>
);
function runSeq<T>(op: ReturnType<typeof useKeyedAsync>, key: string, guard: ReturnType<typeof useSeqGuard>, seq: number, fn: () => Promise<T>, onOk: (val: T) => void, wrapErr?: (msg: string) => string) {
  return op.run(key, async () => {
    try { const val = await fn(); if (guard.isCurrent(seq)) onOk(val); }
    catch (e) { if (guard.isCurrent(seq)) throw (wrapErr ? new Error(wrapErr(errText(e))) : e); }
  });
}

export function LocalModelsView({ state, localServers, onRefreshServers, onStateUpdated, onOpenLocalChat, onAnnounce, embedded = false }: {
  state: AppStateSnapshot; localServers: DiscoveredLocalServerDto[]; onRefreshServers: () => Promise<DiscoveredLocalServerDto[]>;
  onStateUpdated: (next: AppStateSnapshot) => void; onOpenLocalChat: () => void; onAnnounce: (msg: string) => void; embedded?: boolean;
}) {
  const [lastScannedAt, setLastScannedAt] = useState<string | null>(null), [disc, setDisc] = useState({ candidates: false, advanced: false });
  const [selectedCategory, setSelectedCategory] = useState<LocalModelCategory>("everydayAgentic");
  const [catalog, setCatalog] = useState<GgufCatalogSnapshotDto | null>(null), [loading, setLoading] = useState(true), [llama, setLlama] = useState<ManagedLlamaStatusDto | null>(null);
  const [cancelling, setCancelling] = useState<{ id: string; name: string } | null>(null), [rewording, setRewording] = useState<RewordingModelDto | null>(null), [updates, setUpdates] = useState<Record<string, ModelUpdateInfoDto>>({});
  const [updateState, setUpdateState] = useState(""), checkSeq = useSeqGuard();
  const [matrixAdded, setMatrixAdded] = useState<EvaluatedMatrixModelDto[]>([]), [matrixMsg, setMatrixMsg] = useState<string | null>(null), autoCheckedRef = useRef(false);
  const [meta, setMeta] = useState<{ rec: string[]; pin: string[]; ovr: UserModelOverridesReportDto | null; kv: EncryptedKvCacheStatusDto | null }>({ rec: [], pin: [], ovr: null, kv: null });
  const catOp = useKeyedAsync(), srvOp = useKeyedAsync(), rewOp = useKeyedAsync();

  const refreshCatalog = useCallback(async () => {
    try {
      const [e, l] = await Promise.all([cloakIpc.getLocalModelsEnhanced(), cloakIpc.getManagedLlamaStatus()]);
      setCatalog(e.catalog); setLlama(l); setMeta({ rec: e.recommendedModelIds ?? [], pin: e.pinnedModelIds ?? [], ovr: e.userOverrides ?? null, kv: e.kvCache ?? null });
      catOp.clearError();
    } catch (err) { catOp.setError(errText(err)); } finally { setLoading(false); }
  }, []);
  const refreshRewording = useCallback(async () => { try { setRewording(await cloakIpc.getRewordingModel()); } catch (err) { rewOp.setError(errText(err)); } }, []);
  useEffect(() => { void Promise.all([onRefreshServers(), refreshCatalog(), refreshRewording()]).then(() => setLastScannedAt(new Date().toLocaleTimeString()), (e) => srvOp.setError(errText(e))); }, [onRefreshServers, refreshCatalog, refreshRewording]);
  const { downloads: progress } = useModelDownloads(catalog, () => { void refreshRewording(); void refreshCatalog(); });

  const allModels = (catalog?.models ?? []).filter(isCatalogVisibleOnDesktop);
  const pinSet = new Set(meta.pin), recSet = new Set(meta.rec), isPinned = (m: GgufModelStatusDto) => Boolean(m.pinned || pinSet.has(m.id));
  const fitsMem = (m: GgufModelStatusDto) => catalog?.memoryGb == null || catalog.memoryGb >= m.needsMemoryGb;
  const sortAvailable = (list: GgufModelStatusDto[]) => [...list].sort((a, b) => Number(isPinned(b)) - Number(isPinned(a)) || Number(isFeatured32GbModel(b) && fitsMem(b)) - Number(isFeatured32GbModel(a) && fitsMem(a)));
  const installedModels = allModels.filter((m) => m.installed), availableAll = allModels.filter((m) => !m.installed);
  const availableByCategory: Record<LocalModelCategory, GgufModelStatusDto[]> = {
    fastDecisions: sortAvailable(availableAll.filter((m) => resolveLocalModelCategory(m) === "fastDecisions")),
    everydayAgentic: sortAvailable(availableAll.filter((m) => resolveLocalModelCategory(m) === "everydayAgentic")),
    smarterSlower: sortAvailable(availableAll.filter((m) => resolveLocalModelCategory(m) === "smarterSlower")),
    scientific: sortAvailable(availableAll.filter((m) => resolveLocalModelCategory(m) === "scientific")),
  };
  const categoryCount = (cat: LocalModelCategory) => cat === "scientific" ? availableByCategory.scientific.length + SCIENTIFIC_CANDIDATES.length : availableByCategory[cat].length;
  const activeCategoryMeta = LOCAL_MODEL_CATEGORIES.find((c) => c.id === selectedCategory) ?? LOCAL_MODEL_CATEGORIES[1];
  const visibleAvailable = availableByCategory[selectedCategory];
  const canCheckUpdates = state.securityProfile === "privateCloud" && !state.offlineSessionEnforced;
  const installedIds = installedModels.filter(m => !m.isUserOverride).map(m => m.id).sort().join("\n");
  useEffect(() => { setUpdates({}); setUpdateState(""); return checkSeq.invalidate; }, [canCheckUpdates, installedIds, checkSeq]);
  const runUpdateCheck = useCallback((announceResult: boolean) => {
    if (!canCheckUpdates || !installedIds) return;
    const seq = checkSeq.next();
    setUpdates({}); setUpdateState("");
    void runSeq(catOp, "updates", checkSeq, seq, () => cloakIpc.checkLocalModelUpdates().catch(() => null), (reports) => {
      let text = "Check failed · Try again";
      if (reports) {
        const map: Record<string, ModelUpdateInfoDto> = {};
        for (const u of reports) if (u.updateAvailable) map[u.modelId] = { ...u, deltaBytes: u.deltaBytes + (map[u.modelId]?.deltaBytes ?? 0) };
        setUpdates(map);
        const count = Object.keys(map).length, incomplete = !reports.length || reports.some((u) => !u.upstreamSha256);
        text = (count ? `Publisher changes (${count})` : incomplete ? "Check incomplete" : "No changes reported") + (incomplete ? " · Some publisher file hashes unavailable" : "");
      }
      setUpdateState(text);
      if (announceResult) onAnnounce(text);
    });
  }, [canCheckUpdates, installedIds, onAnnounce, checkSeq]);
  useEffect(() => { if (!loading && canCheckUpdates && installedIds && !autoCheckedRef.current) { autoCheckedRef.current = true; runUpdateCheck(false); } }, [loading, canCheckUpdates, installedIds, runUpdateCheck]);
  const refreshMatrixList = () => void catOp.run("matrix", async () => {
    const started = performance.now();
    setMatrixMsg(null);
    const res = await cloakIpc.refreshModelMatrix(allModels.map((m) => m.id)).catch(() => null);
    const wait = 450 - (performance.now() - started);
    if (wait > 0) await new Promise((r) => window.setTimeout(r, wait));
    if (res) { const addedSet = new Set(res.addedModelIds); setMatrixAdded(res.resolution.allowedModels.filter((m) => addedSet.has(m.model.id))); }
    const msg = (res?.status && MATRIX_STATUS_MSG[res.status]) ?? "Refresh unavailable · Using local list";
    setMatrixMsg(msg); onAnnounce(msg);
  });
  const isDownloading = (id: string) => id in progress || catOp.isBusy(`dl:${id}`);
  const anyDownloading = allModels.some((m) => isDownloading(m.id)), unfilteredModel = allModels.find((m) => m.unfiltered) ?? null;
  const builtInToStart = allModels.find((m) => m.recommended && m.installed && isGgufRunnable(m)) ?? allModels.find((m) => m.installed && isGgufRunnable(m)) ?? null, canUseBuiltIn = Boolean(llama?.running) || builtInToStart !== null;
  const llamaBusy = catOp.isBusy("llama"), kvBusy = catOp.isBusy("kv"), adapterBusy = catOp.isBusy("adapter");
  const llamaStop = llama?.stop ?? null, repairModel = llamaStop?.fix === "repair" && !catOp.isBusy(`dl:${llamaStop.modelId}`) ? (allModels.find((m) => m.id === llamaStop.modelId) ?? null) : null;

  const updateSetting = (patch: Parameters<typeof cloakIpc.updateSettings>[0]) => void cloakIpc.updateSettings(patch).then(onStateUpdated, (e) => catOp.setError(errText(e)));
  const pauseById = (id: string, label: string, onErr: (e: string) => void) => void cloakIpc.pauseGgufDownload(id).then((ok) => ok && onAnnounce(`Paused ${label}`), (e) => onErr(errText(e)));
  const runDownload = (key: string, fn: () => Promise<{ installed: boolean }>, label: string) => void catOp.run(key, async () => { try { if ((await fn()).installed) onAnnounce(`Downloaded and checked ${label}`); } finally { await refreshCatalog(); } });
  const downloadModel = (m: GgufModelStatusDto) => runDownload(`dl:${m.id}`, () => cloakIpc.downloadGgufModel(m.id), m.name);
  const downloadAdapter = (m: GgufModelStatusDto) => runDownload("adapter", () => cloakIpc.downloadUnfilteredAdapter(m.id), "the Unfiltered adapter");
  const bootManagedLlama = async (modelId: string, announce?: string) => {
    const { status, error } = await startManagedLlamaChecked(modelId);
    if (status) setLlama(status);
    if (error) { if (!status?.stop) throw error; return; }
    onStateUpdated(await cloakIpc.getAppState()); await onRefreshServers();
    onAnnounce(announce ?? status?.summary ?? "Started the local model");
  };
  const startLlama = (m: GgufModelStatusDto) => void catOp.run("llama", () => bootManagedLlama(m.id));
  const stopLlama = () => void catOp.run("llama", async () => { setLlama(await cloakIpc.stopManagedLlama()); await onRefreshServers(); onAnnounce("Stopped the local model"); });

  const renderUnfiltered = (model: GgufModelStatusDto, a: UnfilteredAdapterDto) => {
    const active = adapterBusy || isDownloading(a.id), prog = active ? progress[a.id] : undefined, bytes = prog?.downloadedBytes ?? a.downloadedBytes, size = formatBytes(a.totalBytes);
    const status = active ? `${downloadWord(prog?.phase)} · ${formatBytes(bytes)} of ${size}` : a.installed ? `Adapter downloaded · ${size}` : a.downloadedBytes > 0 ? `Paused · ${formatBytes(bytes)} of ${size}` : state.unfilteredLocal ? `Adapter needed · ${size}` : `${size} download`;
    return (
      <ToggleRow title="Unfiltered" checked={state.unfilteredLocal} description={<>Removes refusals, about 1.5% less accurate. Applies from its next start.<span className="block tabular-nums">{status} · <HfLink repo={a.repo} label="View the Unfiltered adapter on Hugging Face" /></span></>}
        badge={active ? <button type="button" aria-label="Pause the Unfiltered adapter" onClick={() => pauseById(a.id, "the Unfiltered adapter", catOp.setError)} className="cloak-btn-secondary inline-flex items-center gap-1"><Pause aria-hidden="true" className="h-3 w-3" />Pause</button> : state.unfilteredLocal && !a.installed ? <DownloadBtn label={a.downloadedBytes > 0 ? "Continue" : "Download"} name="the Unfiltered adapter" secondary onClick={() => downloadAdapter(model)} /> : undefined}
        onChange={(on) => void catOp.run("unfiltered", async () => { onStateUpdated(await cloakIpc.updateSettings({ unfilteredLocal: on })); if (on && !a.installed && !adapterBusy) downloadAdapter(model); })} />
    );
  };

  const renderModelCard = (model: GgufModelStatusDto) => {
    const running = llama?.running && llama.modelId === model.id, selected = model.installed && state.localServerUrl === null && state.defaultModel === model.name;
    const downloading = isDownloading(model.id), deleting = catOp.isBusy(`del:${model.id}`), prog = downloading ? progress[model.id] : undefined;
    const paused = !model.installed && !downloading && (Boolean(model.hasPartials) || model.downloadedBytes > 0), bytes = prog?.downloadedBytes ?? model.downloadedBytes;
    const phase = paused ? "paused" : (prog?.phase ?? "downloading"), word = downloadWord(phase);
    const pinned = isPinned(model), update = updates[model.id], rawBadges = (model.ggufCapabilities ?? []).filter((c) => c in GGUF_BADGE);
    const ggufBadges = model.hasVisionMmproj && !rawBadges.includes("vision") ? [...rawBadges, "vision"] : rawBadges;
    const shownCaps = new Set(ggufBadges.map((c) => GGUF_BADGE[c].toLowerCase()));
    const metaTip = [model.quant, model.sha256Prefix ? `SHA-256: ${model.sha256Prefix}` : ""].filter(Boolean).join(" · ") || undefined;
    const deleteModel = () => void catOp.run(`del:${model.id}`, async () => { await cloakIpc.deleteGgufModel(model.id); await refreshCatalog(); onAnnounce(`Deleted ${model.name} from this PC`); });
    const chatWithModel = () => void catOp.run(`chat:${model.id}`, async () => { onStateUpdated(await cloakIpc.setLocalServer(null, model.name)); onAnnounce(`Using built-in model ${model.name}`); onOpenLocalChat(); });
    const runnable = Boolean(catalog?.llamaServerAvailable) && isGgufRunnable(model);
    const externalDecision = isExternalDecisionModel(model);
    const launchCmds = externalDecision ? externalDecisionLaunchCommands(model, catalog?.modelsDir) : null;
    const diskCheck = !model.installed ? checkSimpleModelDiskSpace(model.totalBytes, model.downloadedBytes, catalog?.freeDiskBytes ?? null) : null;
    const diskBlocked = diskCheck?.status === "insufficient";
    return (
      <div key={model.id} className={`rounded-[8px] p-3.5 space-y-2.5 border ${running || selected ? "bg-subtle border-strong" : "bg-card border-hairline"}`}>
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="min-w-0 flex-1 space-y-1">
            <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
              <span className="text-[11px] font-semibold uppercase tracking-[0.05em] text-muted">{ROLE_LABELS[model.role] ?? model.role}</span><span className="text-[13.5px] font-semibold [overflow-wrap:anywhere]" title={metaTip}>{model.name}</span>
              {!externalDecision && (model.recommended || model.hardwareRecommended || recSet.has(model.id)) && <span className="text-[11px] font-medium text-ok">Recommended</span>}{model.isUserOverride && <span className="rounded bg-subtle px-1.5 py-0.5 text-[10.5px] font-medium text-sec" title="From custom model list">Custom</span>}
              {update?.updateAvailable && <StatusPill tone="amber">Update available{update.deltaBytes > 0 && " · " + formatBytes(update.deltaBytes)}</StatusPill>}{!fitsMem(model) && <span className="inline-flex" title="Needs more memory than this PC has"><StatusPill tone="amber">Needs {formatGbValue(model.needsMemoryGb)} RAM</StatusPill></span>}{running && <StatusPill tone="green" icon={<CheckCircle2 aria-hidden="true" className="h-3 w-3" />}>Running</StatusPill>}
            </div>
            {!model.isUserOverride && <p className="text-[11.5px] text-sec [overflow-wrap:anywhere]" title={metaTip}><HfLink repo={model.repo} label={`View ${model.name} on Hugging Face`} /></p>}
            {externalDecision && (
              <p className="text-[11.5px] font-medium text-sec [overflow-wrap:anywhere]">
                {model.externalRuntimeNote ?? "NVIDIA Blackwell GPU · vLLM / SGLang · /v1/systemone"} — not runnable in built-in llama.cpp; Cloak auto-discovers loopback /v1/systemone & /v1/decisions servers.
              </p>
            )}
          </div>
          <div className="flex shrink-0 flex-wrap items-center gap-1.5">
            <button type="button" disabled={catOp.isBusy(`pin:${model.id}`)} aria-label={`${pinned ? "Unpin" : "Pin"} ${model.name}`} title={pinned ? "Unpin favorite" : "Pin to top"} onClick={() => void catOp.run(`pin:${model.id}`, async () => { const next = await cloakIpc.togglePinLocalModel(model.id); setMeta((p) => ({ ...p, pin: next })); onAnnounce(`${next.includes(model.id) ? "Pinned" : "Unpinned"} ${model.name}`); await refreshCatalog(); })} className={`cloak-btn-secondary inline-flex items-center gap-1 ${pinned ? "border-strong text-ink" : ""}`}><Pin aria-hidden="true" className="h-3 w-3" />{pinned ? "Pinned" : "Pin"}</button>
            {model.installed ? <>
              {!externalDecision && <>
                <button type="button" aria-label={`Chat with ${model.name}`} disabled={!runnable || catOp.isBusy(`chat:${model.id}`)} title={catalog?.llamaServerAvailable ? `Select ${model.name} and start a Local Chat.` : "Engine unavailable"} onClick={chatWithModel} className="cloak-btn-primary inline-flex items-center gap-1"><MessageSquare aria-hidden="true" className="h-3 w-3" />Chat</button>
                {running ? <button type="button" disabled={llamaBusy} onClick={stopLlama} className="cloak-btn-secondary inline-flex items-center gap-1"><Square aria-hidden="true" className="h-3 w-3" />Stop</button> : <button type="button" aria-label={`Start ${model.name}`} disabled={llamaBusy || !runnable} title={catalog?.llamaServerAvailable ? "Start this model in the background" : "Engine unavailable"} onClick={() => startLlama(model)} className="cloak-btn-secondary inline-flex items-center gap-1"><Play aria-hidden="true" className="h-3 w-3" />Start</button>}
              </>}
              {externalDecision && <span className="text-[11.5px] font-medium text-ok px-1">Staged on disk</span>}
              <button type="button" disabled={deleting || running} aria-label={`Delete ${model.name}`} title={running ? "Stop the model before deleting it" : "Delete from this PC"} onClick={deleteModel} className="cloak-btn-secondary inline-flex items-center gap-1"><Trash2 aria-hidden="true" className="h-3.5 w-3.5" />{deleting ? "Deleting…" : "Delete"}</button>
            </> : downloading ? <PauseCancel name={model.name} onPause={() => pauseById(model.id, model.name, catOp.setError)} onCancel={() => setCancelling(model)} /> : <>
              <DownloadBtn label={paused || model.downloadedBytes > 0 ? "Continue" : "Download"} name={model.name} disabled={anyDownloading || diskBlocked} onClick={() => downloadModel(model)} />
              {paused && <button type="button" disabled={deleting} aria-label={`Cancel ${model.name}`} onClick={deleteModel} className="cloak-btn-secondary inline-flex items-center gap-1"><Trash2 aria-hidden="true" className="h-3.5 w-3.5" />{deleting ? "Cancelling…" : "Cancel"}</button>}
            </>}
          </div>
        </div>
        {diskCheck?.status === "insufficient" && !downloading && (
          <p className="text-[11.5px] tabular-nums text-warn">Not enough free disk space: needs {formatBytes(diskCheck.requiredBytes)} (including verification headroom), only {formatBytes(diskCheck.availableBytes)} free.</p>
        )}
        <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5 text-[11.5px]">
          {!model.installed && (downloading || paused) ? <div className="min-w-0 w-full sm:min-w-[200px] flex-1"><ModelProgressStrip phase={phase} downloadedBytes={bytes} totalBytes={model.totalBytes} label={`${word} ${model.name}`} /></div> : <div className="flex flex-wrap items-center gap-4 tabular-nums text-sec"><span className="inline-flex items-center gap-1"><HardDrive aria-hidden="true" className="h-3.5 w-3.5" />Download: <strong>{formatGbValue(model.downloadGb)}</strong></span><span>{externalDecision ? "VRAM:" : "Memory:"} <strong>{formatGbValue(model.workingMemoryGb)}</strong>{model.downloadGb > model.workingMemoryGb * 2 && " (SSD-streamed Engram)"}</span><span>Tested context: <strong>{model.testedContext}</strong></span></div>}
          <div className="flex flex-wrap items-center gap-1.5">
            {ggufBadges.map((c) => <span key={`gguf-${c}`} className={`rounded-full px-2 py-0.5 text-[11px] font-medium ${c === "vision" || c === "audio" ? "bg-ok-bg text-ok" : "bg-subtle border border-hairline text-ink"}`}>{GGUF_BADGE[c]}</span>)}
            <CollapsiblePills items={model.capabilities.filter((c) => !shownCaps.has(c.trim().toLowerCase()))} limit={4} className="flex flex-wrap items-center gap-1.5" pillClassName="max-w-[200px] truncate rounded-full bg-hover px-2 py-0.5 text-[11px] font-medium text-sec" />
          </div>
        </div>
        {launchCmds && (
          <div className="space-y-1.5 pt-1 border-t border-hairline">
            <CopySnippet value={launchCmds.vllm} label="vLLM launch command" onCopied={onAnnounce} />
            <p className="text-[11px] text-muted [overflow-wrap:anywhere]">Or with SGLang: <code className="font-mono-cloak select-all">{launchCmds.sglang}</code></p>
          </div>
        )}
      </div>
    );
  };
  const rewUnderWay = Boolean(rewording && (rewOp.busy || rewording.state === "downloading"));
  const rewProg = rewording && rewUnderWay ? progress[rewording.id] : undefined;
  const rewPaused = Boolean(rewording && rewording.state === "notInstalled" && !rewUnderWay && rewording.downloadedBytes > 0);
  const rewPhase = rewPaused ? "paused" : (rewProg?.phase ?? "downloading");

  return (
    <div className={`${embedded ? "space-y-5" : "mx-auto max-w-[860px] space-y-5 pb-8"} select-text`}>
      {!embedded && <header className="space-y-1"><h1 className="text-[22px] font-semibold tracking-tight">Local Models</h1></header>}
      <SectionCard headingId="gguf-catalog-heading" title="Built-in Models"
        subtitle={[catalog?.gpuBackend ?? "Detecting GPU…", catalog?.memoryGb != null ? `${catalog.memoryGb} GB RAM` : null, catalog?.freeDiskBytes != null ? `${formatGib(catalog.freeDiskBytes)} free` : null, catalog?.llamaServerAvailable ? "Engine ready" : null].filter(Boolean).join(" · ")}
        badge={catalog && !catalog.llamaServerAvailable ? <StatusPill tone="amber">Engine unavailable</StatusPill> : undefined}
        className="p-5 space-y-4" actions={<span title="Compare the publisher’s files on Hugging Face with the versions in this Cloak release."><RefreshButton busy={catOp.isBusy("updates")} disabled={!canCheckUpdates || !installedIds} label="Check Updates" busyLabel="Checking…" onClick={() => runUpdateCheck(true)} /></span>}>
        {llama && (
          <SubtlePanel className="flex min-h-[54px] items-center justify-between gap-3 px-3.5 py-2.5 text-[12.5px]">
            <div className="flex items-center gap-2 min-w-0"><span aria-hidden="true" className={`h-2 w-2 shrink-0 rounded-full ${llamaStop ? "bg-warn" : llama.running ? "bg-ok" : "bg-muted"}`} />{llamaStop ? <p className="min-w-0 leading-4 line-clamp-2" title={`${llamaStop.title} ${llamaStop.remedy}`}><span className="font-medium">{llamaStop.title}</span> <span className="text-sec">{llamaStop.remedy}</span></p> : <span className="min-w-0 truncate" title={llama.summary}>{llama.summary}</span>}</div>
            <div className="flex shrink-0 items-center gap-2">
              {repairModel && (<><button type="button" onClick={() => void cloakIpc.showGgufModel(repairModel.id).catch((e) => catOp.setError(errText(e)))} className="cloak-btn-secondary shrink-0">Show in {fileManagerLabel(state.platform)}</button><button type="button" disabled={catOp.hasBusyPrefix("dl:")} onClick={() => downloadModel(repairModel)} className="cloak-btn-primary shrink-0">Repair Model</button></>)}
              {llama.running && <button type="button" disabled={llamaBusy} onClick={stopLlama} className="cloak-btn-secondary inline-flex shrink-0 items-center gap-1"><Square aria-hidden="true" className="h-3 w-3" />Stop Model</button>}
            </div>
          </SubtlePanel>
        )}
        <SettingRow label="Thinking Depth" desc={<span className="block truncate" title={RESPONSE_EFFORT_META[state.responseEffort].detail}>{RESPONSE_EFFORT_META[state.responseEffort].detail}</span>}><div className="w-[300px] max-w-full"><SegmentedControl<ResponseEffort> ariaLabel="Thinking depth" value={state.responseEffort} onChange={(responseEffort) => updateSetting({ responseEffort })} options={(Object.keys(RESPONSE_EFFORT_META) as ResponseEffort[]).map((v) => ({ value: v, label: RESPONSE_EFFORT_META[v].title }))} /></div></SettingRow>
        <SettingRow label="Free Memory" desc={<span className="block truncate" title="Unloads the model after idle time. Applies from its next start.">Unloads the model after idle time. Applies from its next start.</span>}><div className="w-[300px] max-w-full"><SegmentedControl<FreeMemory> ariaLabel="Free memory" value={state.freeMemory} onChange={(freeMemory) => updateSetting({ freeMemory })} options={FREE_MEMORY_OPTS} /></div></SettingRow>
        {unfilteredModel?.unfiltered && renderUnfiltered(unfilteredModel, unfilteredModel.unfiltered)}
        <StatusNote error={catOp.error} className="text-[12.5px]" />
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
          <div className="space-y-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <p className="text-[11.5px] font-semibold uppercase tracking-[0.05em] text-muted">Available to Install ({formatInt(availableAll.length + SCIENTIFIC_CANDIDATES.length)})</p>
              <div className="flex flex-wrap items-center gap-2">
                {matrixMsg && <span className="text-[11.5px] font-medium text-sec">{matrixMsg}</span>}
                <RefreshButton busy={catOp.isBusy("matrix")} label="Refresh List" busyLabel="Refreshing…" onClick={refreshMatrixList} className="cloak-btn-secondary py-0.5 px-2 text-[11.5px]" />
              </div>
            </div>
            <div
              role="tablist"
              aria-label="Available local model categories"
              onKeyDown={(e) => moveRovingFocus(e, "tab", (idx) => { const next = LOCAL_MODEL_CATEGORIES[idx]; if (next) setSelectedCategory(next.id); })}
              className="flex flex-wrap gap-1.5"
            >
              {LOCAL_MODEL_CATEGORIES.map((cat) => {
                const active = selectedCategory === cat.id;
                const count = categoryCount(cat.id);
                return (
                  <button
                    key={cat.id}
                    id={`local-models-tab-${cat.id}`}
                    type="button"
                    role="tab"
                    aria-selected={active}
                    aria-controls={`local-models-panel-${cat.id}`}
                    tabIndex={active ? 0 : -1}
                    onClick={() => setSelectedCategory(cat.id)}
                    className={`inline-flex items-center gap-1.5 rounded-[7px] px-2.5 py-1.5 text-[12px] font-medium cursor-pointer transition-colors duration-150 focus-visible:outline-2 focus-visible:outline-offset-2 ${active ? "bg-cta text-cta-text shadow-[0_1px_2px_rgba(0,0,0,0.12)]" : "bg-subtle text-sec border border-hairline hover:text-ink"}`}
                  >
                    <span>{cat.label}</span>
                    <span className={`tabular-nums rounded-full px-1.5 py-0.25 text-[10.5px] font-semibold ${active ? "bg-cta-text/15 text-cta-text" : "bg-hover text-muted"}`}>{formatInt(count)}</span>
                  </button>
                );
              })}
            </div>
            <p className="text-[12px] text-sec">{activeCategoryMeta.description}</p>
            {matrixAdded.map((item) => (
              <div key={`new-${item.model.id}`} className="rounded-[8px] border border-info/50 bg-info-bg/40 p-3 space-y-1">
                <ItemRow className="" primary={<span className="text-[13px] font-semibold">{item.model.displayName}</span>}
                  badge={<><span className="text-[11px] font-semibold uppercase text-ok">New</span><span className="text-[11.5px] text-sec tabular-nums">{item.fitNote}</span></>}
                  actions={<HfLink repo={item.model.repo} label={`View ${item.model.displayName} on Hugging Face`} className="text-[11.5px]" />} />
                <p className="text-[12px] text-sec">{item.model.summary}</p>
              </div>
            ))}
            <div
              id={`local-models-panel-${selectedCategory}`}
              role="tabpanel"
              aria-labelledby={`local-models-tab-${selectedCategory}`}
              className="space-y-2.5"
            >
              {visibleAvailable.map(renderModelCard)}
              {selectedCategory === "scientific" && SCIENTIFIC_CANDIDATES.map((m) => {
                const fits = catalog?.memoryGb == null || catalog.memoryGb >= m.needsMemoryGb;
                return (
                  <div key={m.id} className={`rounded-[8px] border border-hairline bg-card p-3.5 space-y-1.5 ${fits ? "" : "opacity-80"}`}>
                    <div className="flex flex-wrap items-start justify-between gap-2">
                      <div className="min-w-0 flex-1 space-y-0.5">
                        <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                          <span className="text-[13.5px] font-semibold [overflow-wrap:anywhere]">{m.name}</span>
                          {!fits && <span className="text-[11px] font-medium text-warn">Needs ≥{formatGbValue(m.needsMemoryGb)} RAM</span>}
                        </div>
                        <p className="text-[11.5px] tabular-nums text-sec">{candidateResources(m)} · {m.engine}</p>
                      </div>
                      <HfLink repo={m.repo} label={`View ${m.repo} on Hugging Face`} className="text-[11.5px] shrink-0" />
                    </div>
                    <p className="text-[12px] text-muted">{m.evidence}</p>
                  </div>
                );
              })}
              {visibleAvailable.length === 0 && selectedCategory !== "scientific" && (
                <p className="text-[12.5px] text-sec">All built-in {activeCategoryMeta.label} models are already installed above.</p>
              )}
            </div>
          </div>
          <Disclosure title="Advanced · Custom Models & Memory Cache" subtitle={meta.ovr?.diagnostics.length ? plural(meta.ovr.diagnostics.length, "issue", "issues") : "Custom list & encrypted cache"} open={disc.advanced} onToggle={() => setDisc((p) => ({ ...p, advanced: !p.advanced }))}>
            <div className="space-y-3.5">
              <SubtlePanel className="space-y-2.5">
                <ItemRow className="" primary={<span className="text-[13px]" title="models.user.toml">Custom Model List</span>}
                  secondary="Add your own local model files or adjust context and memory settings."
                  actions={<><button type="button" onClick={() => void refreshCatalog()} className="cloak-btn-secondary">Reload</button><button type="button" onClick={() => void catOp.run("ovr", async () => { const ovr = await cloakIpc.openUserModelOverrides(); setMeta((p) => ({ ...p, ovr })); onAnnounce("Opened custom model list"); })} className="cloak-btn-primary inline-flex items-center gap-1.5"><FileCode2 aria-hidden="true" className="h-3.5 w-3.5" />Edit Custom List</button></>} />
                {meta.ovr?.path && <CopyablePathRow label="Custom model list path" path={meta.ovr.path} onAnnounce={onAnnounce} extra={<span className="shrink-0 text-[11px] text-muted">· {plural(meta.ovr.overrides.length, "entry", "entries")}</span>} />}
                {(meta.ovr?.diagnostics.length ?? 0) > 0 && <AlertBanner tone={meta.ovr!.diagnostics.some((d) => d.severity === "error") ? "err" : "warn"} title="Custom model list issues" icon={<ShieldAlert aria-hidden="true" className="h-4 w-4" />}><ul className="space-y-0.5 font-mono-cloak text-[11px] [overflow-wrap:anywhere]">{meta.ovr!.diagnostics.map((d, i) => <li key={`${d.line}-${d.key}-${i}`}>L{d.line} [{d.severity}] {d.key}: {d.message}</li>)}</ul></AlertBanner>}
              </SubtlePanel>
              {meta.kv && (
                <SubtlePanel className="space-y-2.5">
                  <ItemRow className="" primary={<span className="text-[13px]" title="Encrypted KV prefix cache (XChaCha20-Poly1305)">Encrypted Memory Cache</span>}
                    secondary={<span className="tabular-nums">Mode: <strong>{meta.kv.mode === "sealed" ? "Saved across restarts" : "Cleared on quit"}</strong> · {plural(meta.kv.entryCount, "cached prompt", "cached prompts")} · {formatBytes(meta.kv.usedBytes)} / {formatBytes(meta.kv.maxBytes)}</span>}
                    actions={<button type="button" disabled={kvBusy} onClick={() => void catOp.run("kv", async () => { const res = await cloakIpc.shredKvCache(); setMeta((p) => ({ ...p, kv: res.status })); onAnnounce(`Cleared ${plural(res.shreddedCount, "cached entry", "cached entries")}`); })} className="cloak-btn-secondary inline-flex items-center gap-1"><Trash2 aria-hidden="true" className="h-3.5 w-3.5" />{kvBusy ? "Clearing…" : "Clear Cache"}</button>} />
                  <ToggleRow title="Keep encrypted cache after restart" description="By default, cached prompt memory is wiped when you quit, delete a chat, or trigger Emergency Lock. Turn this on to keep it encrypted with your OS vault." checked={meta.kv.mode === "sealed"} disabled={kvBusy} onChange={(s) => void catOp.run("kv", async () => { const kv = await cloakIpc.setKvCachePersistent(s); setMeta((p) => ({ ...p, kv })); onAnnounce(s ? "Encrypted memory cache will persist across restarts" : "Encrypted memory cache will clear on quit"); })} bordered />
                </SubtlePanel>
              )}
            </div>
          </Disclosure>
          <Disclosure title="Candidates" subtitle={plural(NON_SCIENTIFIC_CANDIDATES.length, "model", "models")} open={disc.candidates} onToggle={() => setDisc((p) => ({ ...p, candidates: !p.candidates }))}>
            <ul className="space-y-3">{NON_SCIENTIFIC_CANDIDATES.map((m) => {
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
        {catalog?.modelsDir && <CopyablePathRow label="Models folder" path={catalog.modelsDir} onAnnounce={onAnnounce} />}
      </SectionCard>

      <ModelStudioSection state={state} localServers={localServers} freeDiskBytes={catalog?.freeDiskBytes ?? null} onStateUpdated={onStateUpdated} onAnnounce={onAnnounce} />

      <SectionCard headingId="rewriter-heading" title="Prompt Rewriter" className="p-5 space-y-4">
        {rewording && (
          <div className="rounded-[8px] border border-hairline bg-card p-3.5 space-y-2.5">
            <ItemRow className="items-start" primary={<span className="text-[13.5px] font-semibold">{rewording.name}</span>}
              badge={rewording.state === "installed" ? <span className="text-[11.5px] font-medium text-ok">Ready</span> : undefined}
              secondary={rewording.blocked || undefined}
              actions={rewUnderWay ? <PauseCancel name={rewording.name} onPause={() => pauseById(rewording.id, rewording.name, rewOp.setError)} onCancel={() => setCancelling(rewording)} /> : rewording.state === "notInstalled" ? (
                <DownloadBtn label={rewPaused ? "Continue" : "Download"} name={rewording.name} disabled={rewording.blocked !== null} onClick={() => void rewOp.run("dl", async () => { try { const res = await cloakIpc.downloadRewordingModel(); setRewording(res); if (res.state === "installed") onAnnounce(`Downloaded and checked ${rewording.name}`); } catch (err) { await refreshRewording(); throw err; } })} />
              ) : undefined} />
            {rewUnderWay || rewPaused ? <ModelProgressStrip phase={rewPhase} downloadedBytes={rewProg?.downloadedBytes ?? rewording.downloadedBytes} totalBytes={rewording.totalBytes} label={`${downloadWord(rewPhase)} ${rewording.name}`} /> : <div className="flex flex-wrap items-center gap-4 pt-0.5 text-[11.5px] tabular-nums text-sec"><span className="inline-flex items-center gap-1"><HardDrive aria-hidden="true" className="h-3.5 w-3.5" />Download: <strong>{formatBytes(rewording.totalBytes)}</strong></span><span>Memory: <strong>{formatGbValue(rewording.needsMemoryGb)}</strong></span></div>}
          </div>
        )}
        <StatusNote error={rewOp.error} className="text-[12.5px]" />
        <p className="text-[12px] text-sec">Rewords your messages on this PC before they go to zkAPI, Boundless or Venice. Not used for Local AI chats.</p>
      </SectionCard>

      <SectionCard headingId="loopback-heading" title="Local Servers" className="p-5 space-y-4" actions={<>
        {state.localServerUrl !== null && <>
          {!canUseBuiltIn && <span className="text-[12px] text-muted">Download a model first</span>}
          <button type="button" disabled={!canUseBuiltIn || srvOp.isBusy("builtin") || llamaBusy} className="cloak-btn-secondary" onClick={() => void srvOp.run("builtin", async () => {
            if (llama?.running && llama.modelName) { onStateUpdated(await cloakIpc.setLocalServer(null, llama.modelName)); await onRefreshServers(); onAnnounce(`Using built-in model ${llama.modelName}`); }
            else if (builtInToStart) await bootManagedLlama(builtInToStart.id, `Using built-in model ${builtInToStart.name}`);
          })}>Use Built-in</button>
        </>}
        <RefreshButton busy={srvOp.isBusy("scan")} label="Rescan" busyLabel="Scanning…" onClick={() => void srvOp.run("scan", async () => { const found = await onRefreshServers(); setLastScannedAt(new Date().toLocaleTimeString()); onAnnounce(found.length ? `Found ${plural(found.length, "local AI server", "local AI servers")}` : "No local AI servers found"); })} />
      </>}>
        <p className="text-[12px] text-sec">Looks only on this PC, never your network or the internet. {lastScannedAt ? `Last scanned at ${lastScannedAt}.` : ""}</p>
        <StatusNote error={srvOp.error} className="text-[12.5px]" />
        {!localServers.length ? (
          <SubtlePanel className="p-4 space-y-2.5"><p className="text-[13px] font-medium">No local AI server found yet.</p><p className="text-[12px] text-sec">Start one of these apps, then click <strong>Rescan</strong> to use its models in Chat and Connected Apps for $0:</p><div className="flex flex-wrap gap-2 pt-0.5">{STANDARD_SERVERS.map((n) => <span key={n} className="inline-flex items-center rounded-[6px] border border-hairline bg-card px-2.5 py-1 text-[11.5px] font-medium">{n}</span>)}</div></SubtlePanel>
        ) : (
          <div className="space-y-2.5">{localServers.map((srv) => (
            <div key={`${srv.kind}-${srv.baseUrl}`} className={`rounded-[8px] border p-3.5 space-y-2.5 ${srv.active ? "bg-subtle border-strong" : "bg-card border-hairline"}`}>
              <ItemRow className="" primary={<span className="inline-flex items-center gap-2 text-[13.5px] font-semibold"><Server aria-hidden="true" className="h-4 w-4 shrink-0 text-sec" />{srv.kind}</span>}
                badge={<><span className="text-[11.5px] font-medium text-ok">{srv.active ? "Active" : "Live"}</span>{srv.executionLocality !== "verifiedOnDevice" && <StatusPill tone="amber">External API · locality unverified</StatusPill>}<code className="font-mono-cloak tabular-nums rounded-[5px] border border-hairline bg-subtle px-2 py-0.5 text-[11.5px] text-sec">{hostPort(srv.baseUrl)}</code></>}
                actions={<span className="tabular-nums text-[11.5px] text-muted">{plural(srv.models.length, "model", "models")}</span>} />
              {srv.localityNote && <p className="text-[11.5px] text-sec">{srv.localityNote}</p>}
              {!srv.models.length ? <p className="text-[12px] text-muted">This server has no models loaded yet.</p> : (
                <div className="flex flex-wrap gap-2">{srv.models.map((m) => {
                  const active = srv.active && state.defaultModel === m, key = `${srv.baseUrl}::${m}`, busy = srvOp.isBusy(key);
                  return (
                    <div key={m} className={`inline-flex max-w-full min-w-0 items-center gap-2 rounded-[7px] border bg-card pl-2.5 pr-1.5 py-1 text-[12px] ${active ? "border-ok-border" : "border-hairline"}`}>
                      <code className="font-mono-cloak min-w-0 truncate" title={m}>{m}</code>
                      <button type="button" disabled={active || busy} className={`${active ? "cloak-btn-secondary" : "cloak-btn-primary"} shrink-0 py-0.5 px-2 text-[11px]`} onClick={() => void srvOp.run(key, async () => { onStateUpdated(await cloakIpc.setLocalServer(srv.baseUrl, m)); await onRefreshServers(); onAnnounce(`Switched Local AI to ${m} on ${hostPort(srv.baseUrl)}`); })}>{active ? "In use" : busy ? "Switching…" : "Use model"}</button>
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

function ModelStudioSection({ state, localServers, freeDiskBytes, onStateUpdated, onAnnounce }: {
  state: AppStateSnapshot; localServers: DiscoveredLocalServerDto[]; freeDiskBytes: number | null;
  onStateUpdated: (next: AppStateSnapshot) => void; onAnnounce: (msg: string) => void;
}) {
  const [hf, setHf] = useState({ repo: "", query: "", inspection: null as HfRepoInspectionDto | null, cand: "", searchRes: null as HfSearchResponseDto | null });
  const [pins, setPins] = useState<PinnedArtifactStoreDto | null>(null), [posture, setPosture] = useState<PlatformIsolationPostureDto | null>(null);
  const [readiness, setReadiness] = useState<OfflineReadinessReportDto | null>(null), [extSummary, setExtSummary] = useState<Record<string, ExtendedEvalSummaryDto>>({});
  const [recipe, setRecipe] = useState({ open: false, draft: "" }), [msg, setMsg] = useState<string | null>(null);
  const [cmp, setCmp] = useState({ open: false, prompt: "Summarize the trade-offs of running local quantized models in 3 bullet points.", baseId: "", candId: "", report: null as ProfileComparisonReportDto | null });
  const op = useKeyedAsync(), offline = Boolean(state.offlineSessionEnforced), onlineAllowed = !offline && state.securityProfile === "privateCloud";

  const refreshPins = useCallback(async () => { try { setPins(await cloakIpc.listPinnedModelArtifacts()); } catch { /* preview */ } }, []);
  useEffect(() => { void refreshPins(); void cloakIpc.getPlatformIsolationPosture().then(setPosture).catch(() => undefined); }, [refreshPins]);

  const runPinOp = (key: string, fn: () => Promise<{ pins?: PinnedArtifactStoreDto; msg?: string; announce?: string } | void>) =>
    void op.run(key, async () => {
      setMsg(null);
      const res = await fn();
      if (res?.pins) setPins(res.pins);
      if (res?.msg) setMsg(res.msg);
      if (res?.announce) onAnnounce(res.announce);
    });
  const inspectRepo = (ref: string, preferred?: string | null) => {
    const trimmed = ref.trim();
    if (!trimmed || !onlineAllowed) return;
    runPinOp("inspect", async () => { const inspection = await cloakIpc.inspectHfGgufRepo(trimmed, preferred ?? null); setHf((p) => ({ ...p, inspection, cand: inspection.selectedCandidateId ?? "" })); });
  };
  const importLocal = async () => {
    op.clearError(); setMsg(null);
    const picked = await pickLocalFile("Import Local GGUF", ["gguf"]);
    if (!picked) return;
    runPinOp("local", async () => { const art = await cloakIpc.inspectLocalGguf(picked); return { pins: await cloakIpc.pinModelArtifact(art), msg: `Pinned ${art.displayName} side-by-side (local file verified offline).`, announce: `Pinned ${art.displayName}` }; });
  };
  const verdict = (s: string) => VERDICT_META[s] ?? { cls: "text-warn", label: s };
  const activeSmokeServer = localServers.find((s) => s.active && s.models.length > 0) ?? localServers.find((s) => s.models.length > 0) ?? null;
  const inspection = hf.inspection, inspVerdict = inspection ? verdict(inspection.compatibility.status) : null, inspArt = inspection?.selectedArtifact ?? null;
  const inspCand = inspection?.candidates.find((c) => c.id === (hf.cand || inspection.selectedCandidateId)) ?? null;
  const baseArtifactId = cmp.baseId || pins?.artifacts[0]?.artifactId || "", candArtifactId = cmp.candId || pins?.artifacts[1]?.artifactId || "";

  return (
    <SectionCard headingId="studio-heading" title="Import & Test Custom Models" className="p-5 space-y-4" actions={<>
      <button type="button" disabled={op.busy} onClick={() => void op.run("readiness", async () => setReadiness(await cloakIpc.checkLocalOfflineReadiness("Local chat & notes", false, false)))} className="cloak-btn-secondary inline-flex items-center gap-1.5"><ShieldCheck aria-hidden="true" className="h-3.5 w-3.5" />{op.isBusy("readiness") ? "Checking…" : "Offline Check"}</button>
      <button type="button" onClick={() => setRecipe((p) => ({ ...p, open: !p.open }))} className="cloak-btn-secondary">Import Setup</button>
      <button type="button" disabled={op.isBusy("local")} onClick={() => void importLocal()} className="cloak-btn-secondary inline-flex items-center gap-1.5"><FolderPlus aria-hidden="true" className="h-3.5 w-3.5" />{op.isBusy("local") ? "Inspecting…" : "Import Local File…"}</button>
    </>}>
      <ToggleRow title="Strict Offline Session" description="Blocks Hugging Face lookup and downloads while keeping installed models, cached metadata, and local model import usable." checked={offline} onChange={(next) => void op.run("offline", async () => { onStateUpdated(await cloakIpc.updateSettings({ offlineSessionEnforced: next })); onAnnounce(next ? "Offline Session enabled" : "Offline Session disabled"); })} />
      <div className="grid gap-2 sm:grid-cols-2">
        <form className="flex gap-1.5" onSubmit={(e) => { e.preventDefault(); inspectRepo(hf.repo); }}>
          <input value={hf.repo} onChange={(e) => setHf((p) => ({ ...p, repo: e.target.value }))} disabled={!onlineAllowed || op.busy} placeholder="Inspect HF repo (e.g. Qwen/Qwen3-8B-GGUF)" className="cloak-input flex-1" />
          <button type="submit" disabled={!onlineAllowed || op.busy || !hf.repo.trim()} className="cloak-btn-primary">{op.isBusy("inspect") ? "Inspecting…" : "Inspect"}</button>
        </form>
        <form className="flex gap-1.5" onSubmit={(e) => { e.preventDefault(); const q = hf.query.trim(); if (q && onlineAllowed) void op.run("search", async () => { const searchRes = await cloakIpc.searchHfGgufRepos(q, 8); setHf((p) => ({ ...p, searchRes })); }); }}>
          <input value={hf.query} onChange={(e) => setHf((p) => ({ ...p, query: e.target.value }))} disabled={!onlineAllowed || op.busy} placeholder="Search Hugging Face models…" className="cloak-input flex-1" />
          <button type="submit" disabled={!onlineAllowed || op.busy || !hf.query.trim()} className="cloak-btn-secondary inline-flex items-center gap-1"><Search aria-hidden="true" className="h-3.5 w-3.5" />{op.isBusy("search") ? "Searching…" : "Search"}</button>
        </form>
      </div>
      <p className="text-[11.5px] text-sec">{offline ? "Offline Session is enabled. Turn it off above to access Hugging Face; local model import remains available." : state.securityProfile === "localOnly" ? "Direct Hugging Face lookups are off in Local only mode (zero external egress). Switch to All modes to browse or download, or import a local file." : state.securityProfile === "anonCloud" ? "Direct Hugging Face lookups are paused under Anon only. Switch to All modes to download, or import a local file." : "Direct HTTPS lookup to huggingface.co. Chat prompts are never sent."}</p>
      <StatusNote notice={msg} error={op.error} />

      {recipe.open && (
        <SubtlePanel className="p-3 space-y-2 text-[12px]">
          <p className="font-medium">Import Model Setup</p>
          <p className="text-[11.5px] text-sec">Copies another Cloak machine&apos;s pinned model and settings side-by-side (no weights, prompts, or secrets).</p>
          <textarea rows={3} value={recipe.draft} onChange={(e) => setRecipe((p) => ({ ...p, draft: e.target.value }))} placeholder="Paste shared Cloak model setup…" className="cloak-input font-mono-cloak w-full text-[11px]" />
          <ConfirmActionBar confirmLabel="Import & Pin" disabled={op.busy || !recipe.draft.trim()} onCancel={() => setRecipe((p) => ({ ...p, open: false }))} onConfirm={() => runPinOp("imprecipe", async () => { const pins = await cloakIpc.importModelRecipeBundle(recipe.draft); setRecipe({ open: false, draft: "" }); return { pins, msg: "Imported model setup side-by-side.", announce: "Imported model setup" }; })} />
        </SubtlePanel>
      )}

      {readiness && (
        <SubtlePanel className="p-3 space-y-1.5 text-[12px]">
          <ItemRow className="" primary={<span className="font-semibold">Offline Readiness: {readiness.workflowName}</span>} actions={readiness.readyOffline ? <span className="text-[11.5px] font-medium text-ok">Ready offline</span> : <StatusPill tone="amber">Action needed</StatusPill>} />
          <ul className="space-y-1 text-[11.5px]">{readiness.items.map((it) => <li key={it.id} className="flex items-start gap-2"><span className={it.ready ? "text-ok font-semibold" : "text-warn font-semibold"}>{it.ready ? "✓" : "!"}</span><span><strong>{it.label}:</strong> <span className="text-sec">{it.detail}</span></span></li>)}</ul>
          <p className="text-[11px] text-muted">{readiness.summary}</p>
        </SubtlePanel>
      )}

      {hf.searchRes && hf.searchRes.hits.length > 0 && (
        <div className="space-y-1.5">
          <p className="text-[11px] font-semibold uppercase tracking-[0.05em] text-muted">Hugging Face Results ({hf.searchRes.hits.length})</p>
          <div className="cloak-subtle divide-y divide-hairline">{hf.searchRes.hits.slice(0, 6).map((h) => (
            <ItemRow key={h.repoId} className="px-3 py-2" primary={h.repoId} badge={h.gated ? <span className="text-[11px] font-medium text-warn">Gated</span> : undefined}
              secondary={<span className="tabular-nums">{h.downloads.toLocaleString()} downloads · {h.likes.toLocaleString()} likes</span>}
              actions={<button type="button" disabled={!onlineAllowed || op.busy} onClick={() => { setHf((p) => ({ ...p, repo: h.repoId })); inspectRepo(h.repoId); }} className="cloak-btn-secondary">Inspect</button>} />
          ))}</div>
        </div>
      )}

      {inspection && inspVerdict && (
        <SubtlePanel className="p-3.5 space-y-2.5 text-[12px]">
          <ItemRow className="" primary={<span className="font-semibold text-[13px]">{inspection.repoId}</span>}
            badge={<><span className={`text-[11.5px] font-medium ${inspVerdict.cls}`}>{inspVerdict.label}</span>{inspection.commitSha && <code className="font-mono-cloak text-[11px] text-sec">rev {inspection.commitSha.slice(0, 10)}</code>}</>}
            actions={<HfLink repo={inspection.repoId} label={`Open ${inspection.repoId} on Hugging Face`} />} />
          {inspection.gatedNotice && <p className="text-warn">{inspection.gatedNotice}</p>}
          {"reason" in inspection.compatibility && <p className="text-sec">{inspection.compatibility.reason}</p>}
          {inspection.candidates.length > 1 && (
            <select aria-label="Model file variant" value={hf.cand} onChange={(e) => { setHf((p) => ({ ...p, cand: e.target.value })); inspectRepo(inspection.repoId, e.target.value); }} className="cloak-input w-full">
              {inspection.candidates.map((c) => <option key={c.id} value={c.id}>{c.quantLabel} · {c.filename}{c.splitShardCount > 1 ? ` (${c.splitShardCount} shards)` : ""}</option>)}
            </select>
          )}
          {inspArt && (
            <div className="space-y-1.5">
              {inspArt.resourceEstimate.downloadBytesKnown != null && <p className="text-sec tabular-nums">Download size: <strong>{formatBytes(inspArt.resourceEstimate.downloadBytesKnown)}</strong>{inspArt.resourceEstimate.hasMissingFileSizes ? " (partial sizes)" : ""}{inspArt.splitShardCount > 1 ? ` · ${inspArt.splitShardCount} parts` : ""}{inspArt.hasMmprojSibling ? " + vision support" : ""}</p>}
              <p className="text-sec tabular-nums">{inspArt.resourceEstimate.fitSummary}</p>
              <p className="text-[11px] text-muted" title={inspection.inspectStats ? `Checked via ${inspection.inspectStats.requestsUsed} bounded requests (${formatBytes(inspection.inspectStats.bytesFetched)})` : undefined}>Performance: {inspArt.resourceEstimate.performanceStatus}</p>
              {inspArt.resourceEstimate.fitsDisk === false && <p className="text-[11.5px] text-warn">Not enough free disk space for this model and verification headroom.</p>}
              <div className="flex flex-wrap gap-2 pt-1">
                {inspCand && inspCand.downloadSpecs.length > 0 && inspection.compatibility.status !== "unsupported" && !inspection.gated ? (
                  <button type="button" disabled={op.busy || !onlineAllowed || inspArt.resourceEstimate.fitsDisk === false} onClick={() => runPinOp("install", async () => ({ pins: await cloakIpc.installHfModelArtifact(inspArt, inspCand.downloadSpecs), msg: `Installed & verified ${inspArt.displayName} side-by-side.`, announce: `Installed ${inspArt.displayName}` }))} className="cloak-btn-primary inline-flex items-center gap-1.5"><Download aria-hidden="true" className="h-3.5 w-3.5" />{op.isBusy("install") ? "Installing…" : "Install & Pin"}</button>
                ) : inspection.compatibility.status !== "unsupported" && (
                  <button type="button" disabled={op.busy} onClick={() => runPinOp("pin", async () => ({ pins: await cloakIpc.pinModelArtifact(inspArt), msg: `Pinned ${inspArt.displayName} side-by-side.` }))} className="cloak-btn-secondary">Pin Metadata</button>
                )}
              </div>
            </div>
          )}
        </SubtlePanel>
      )}

      {pins && pins.artifacts.length > 0 && (
        <div className="space-y-2">
          <p className="text-[11px] font-semibold uppercase tracking-[0.05em] text-muted">Pinned Models ({pins.artifacts.length})</p>
          {pins.artifacts.map((art: ModelArtifactDto) => {
            const active = pins.activeArtifactId === art.artifactId, v = verdict(art.compatibility.status);
            const prof = pins.profiles.find((p) => p.artifactId === art.artifactId);
            const run = [...pins.evaluations].reverse().find((e) => e.artifactId === art.artifactId && (!prof || e.profileFingerprint === prof.fingerprint));
            const smoke = run ? formatSmokeRunSummary(run) : null;
            return (
              <div key={art.artifactId} className={`rounded-[8px] border p-3 space-y-1.5 text-[12px] ${active ? "bg-subtle border-strong" : "bg-card border-hairline"}`}>
                <ItemRow className="" primary={<span className="font-semibold">{art.displayName}</span>}
                  badge={<><span className={`text-[11.5px] font-medium ${v.cls}`}>{v.label}</span>{active && <StatusPill tone="green">Active</StatusPill>}</>}
                  actions={<>
                    {!active && <button type="button" onClick={() => runPinOp(`act:${art.artifactId}`, async () => ({ pins: await cloakIpc.setActivePinnedModelArtifact(art.artifactId), announce: `Active Connected Apps model set to ${art.displayName}` }))} className="cloak-btn-secondary">Set Active</button>}
                    <button type="button" disabled={!activeSmokeServer || op.busy} title={activeSmokeServer ? `Run Quick Health Check (streaming smoke-v2) on ${activeSmokeServer.baseUrl}` : "Start a local server first"} onClick={() => activeSmokeServer && runPinOp(`smoke:${art.artifactId}`, async () => { await cloakIpc.runLocalModelSmokeCheck(activeSmokeServer.baseUrl, activeSmokeServer.models[0], art.artifactId, true); await refreshPins(); return { announce: `Streaming smoke-v2 check recorded for ${art.displayName}` }; })} className="cloak-btn-secondary">{op.isBusy(`smoke:${art.artifactId}`) ? "Checking…" : "Quick Health Check"}</button>
                    <button type="button" disabled={!activeSmokeServer || op.busy} title="Runs warmup, 3 timed samples, and structured output checks" onClick={() => activeSmokeServer && runPinOp(`ext:${art.artifactId}`, async () => { const s = await cloakIpc.runLocalModelExtendedEval(activeSmokeServer.baseUrl, activeSmokeServer.models[0], art.artifactId); setExtSummary((p) => ({ ...p, [art.artifactId]: s })); await refreshPins(); return { msg: `Speed test complete for ${art.displayName} (${s.samplesCollected} samples, p50 ${s.p50Ms ?? "—"} ms).`, announce: `Speed test recorded for ${art.displayName}` }; })} className="cloak-btn-secondary inline-flex items-center gap-1"><Gauge aria-hidden="true" className="h-3 w-3" />{op.isBusy(`ext:${art.artifactId}`) ? "Testing…" : "Speed Test"}</button>
                    <button type="button" disabled={op.busy} title="Copy shareable setup for another Cloak machine (no weights, prompts, or secrets)" onClick={() => runPinOp(`exp:${art.artifactId}`, async () => { const json = await cloakIpc.exportModelRecipeBundle(art.artifactId); await navigator.clipboard.writeText(json).catch(() => undefined); return { msg: `Copied model setup for ${art.displayName} (no weights, prompts, or secrets).`, announce: `Copied setup for ${art.displayName}` }; })} className="cloak-btn-secondary inline-flex items-center gap-1"><Copy aria-hidden="true" className="h-3 w-3" />Copy Setup</button>
                    <button type="button" aria-label={`Remove pin ${art.displayName}`} onClick={() => runPinOp(`rm:${art.artifactId}`, async () => ({ pins: await cloakIpc.removePinnedModelArtifact(art.artifactId) }))} className="cloak-btn-secondary"><Trash2 aria-hidden="true" className="h-3.5 w-3.5" /></button>
                  </>} />
                <p className={`text-[11.5px] ${art.filesVerified ? "text-ok" : "text-sec"}`}>{art.badgeText}</p>
                <p className="text-[11.5px] text-sec tabular-nums">{art.resourceEstimate.fitSummary}</p>
                {run && smoke ? (
                  <div className="space-y-1 pt-0.5 text-[11.5px] tabular-nums">
                    <p className={smoke.tone === "warn" ? "text-warn font-medium" : "text-ok font-medium"}>
                      Health check ({smoke.suiteLabel}): {smoke.passedCount}/{run.checks.length} passed
                      {smoke.inconclusiveCount > 0 && <span className="font-normal"> · {smoke.inconclusiveCount} inconclusive</span>}
                      {extSummary[art.artifactId]?.p50Ms != null ? <span className="font-normal text-muted"> · median {extSummary[art.artifactId].p50Ms} ms</span> : ""}
                    </p>
                    {smoke.metricsLine && <p className="text-[11px] text-sec">{smoke.metricsLine}</p>}
                    {run.checks.length > 0 && <details className="text-[11px] text-sec"><summary className="block w-full cursor-pointer font-medium text-sec hover:text-ink">Check details ({run.checks.length})</summary><ul className="mt-1 space-y-0.5 pl-3">{run.checks.map((c) => <li key={c.id}><span className="font-medium text-ink">{c.title}:</span> {CHECK_OUTCOME[c.outcome] ?? c.outcome}{c.outcome === "passed" && c.durationMs > 0 ? ` · ${c.durationMs} ms` : ""}{c.outcome !== "passed" && c.detail ? ` — ${c.detail}` : ""}</li>)}</ul></details>}
                  </div>
                ) : <p className="text-[11px] text-muted">Health check not run yet on this PC.</p>}
              </div>
            );
          })}
          {pins.artifacts.length >= 2 && (
            <Disclosure title="Side-by-Side Model Comparison" subtitle="Baseline stays untouched · Local API fees: $0" open={cmp.open} onToggle={() => setCmp((p) => ({ ...p, open: !p.open }))}>
              <div className="space-y-2.5 text-[12px]">
                <div className="grid gap-2 sm:grid-cols-2">
                  {([["Baseline", "Baseline model", "baseId", baseArtifactId], ["Candidate", "Candidate model", "candId", candArtifactId]] as const).map(([prefix, ariaLabel, field, value]) => (
                    <select key={prefix} aria-label={ariaLabel} value={value} onChange={(e) => setCmp((p) => ({ ...p, [field]: e.target.value }))} className="cloak-input">
                      {pins.artifacts.map((a) => <option key={a.artifactId} value={a.artifactId}>{prefix}: {a.displayName}</option>)}
                    </select>
                  ))}
                </div>
                <div className="flex gap-1.5">
                  <input value={cmp.prompt} onChange={(e) => setCmp((p) => ({ ...p, prompt: e.target.value }))} placeholder="Prompt to run against both models…" className="cloak-input flex-1" />
                  <button type="button" disabled={!activeSmokeServer || op.busy || !cmp.prompt.trim()} onClick={() => activeSmokeServer && void op.run("cmp", async () => { const report = await cloakIpc.compareLocalModelProfiles(cmp.prompt, baseArtifactId, activeSmokeServer.baseUrl, activeSmokeServer.models[0], candArtifactId, activeSmokeServer.baseUrl, activeSmokeServer.models[0]); setCmp((p) => ({ ...p, report })); })} className="cloak-btn-primary shrink-0">{op.isBusy("cmp") ? "Comparing…" : "Compare"}</button>
                </div>
                {cmp.report && (
                  <div className="space-y-2">
                    <div className="grid gap-2 sm:grid-cols-2">{[cmp.report.baseline, cmp.report.candidate].map((side, i) => (
                      <SubtlePanel key={`${side.artifactId}-${i}`} className="p-2.5 space-y-1">
                        <div className="flex items-center justify-between gap-1"><span className="font-semibold truncate">{side.label}</span><span className={`text-[11px] font-medium ${side.outcome === "passed" ? "text-ok" : "text-warn"}`}>{CHECK_OUTCOME[side.outcome] ?? side.outcome}</span></div>
                        <p className="text-[11px] tabular-nums text-muted">{side.latencyMs} ms{side.tokPerSec != null ? ` · ${side.tokPerSec.toFixed(1)} tok/s` : ""}</p>
                        <p className="text-[11.5px] whitespace-pre-wrap text-sec">{side.error ?? side.reply}</p>
                      </SubtlePanel>
                    ))}</div>
                    <p className="text-[11px] text-muted">{cmp.report.costNote} {cmp.report.baselinePreservedNote}</p>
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
      <ModelSharingPanel platform={state.platform} securityProfile={state.securityProfile} offlineSessionEnforced={Boolean(state.offlineSessionEnforced)} freeDiskBytes={freeDiskBytes} />
    </SectionCard>
  );
}

const OPENFACE_ONION_URL = "http://khhesi4kbuidv7rxsrvxhzfltwpfycnfhqu6ss2tlml347o7xlu5krid.onion";
const MIRROR_PRESETS = [
  { label: "openface.co", mirror: "https://openface.co", offline: false, tor: false },
  { label: "Tor .onion", mirror: OPENFACE_ONION_URL, offline: false, tor: true },
  { label: "Local Snapshot", mirror: null, offline: true, tor: null },
] as const;
const SHARING_LINKS: ReadonlyArray<[string, string]> = [
  ["https://openface.co", "OpenFace"], ["https://pirateface.co", "PirateFace"],
  ["https://github.com/openface-ai/openface", "OpenFace GitHub"], ["https://github.com/pirateface/pirateface_cli", "PirateFace CLI"],
  ["https://github.com/TheFreeIntelligenceCompany/modeltorrent", "ModelTorrent"], ["https://github.com/ikatson/rqbit", "rqbit"],
];
const isHexSha256 = (raw: string) => /^[0-9a-f]{64}$/i.test(raw.trim());
const OrgTrustBadges = ({ isOfficial, typosquatOf }: { isOfficial?: boolean; typosquatOf?: string | null }) => {
  const target = typosquatOf?.trim();
  return <>{isOfficial && <span className="font-medium text-ok">Official org</span>}{target && <StatusPill tone="amber" title={`Organization closely resembles official org ${target}. Verify publisher before trusting.`}>Caution: Looks like {target}</StatusPill>}</>;
};
const OpenFaceSources = ({ selection: s, prefix, showRevision = false }: { selection: OpenFaceSelectionDto; prefix?: string; showRevision?: boolean }) => (
  <>
    {showRevision && <p className={`font-mono-cloak [overflow-wrap:anywhere] ${prefix ? "text-muted" : ""}`}>{prefix ? `${prefix} · ` : ""}{s.revision} {s.subset} {s.partTotal > 0 && `· Part ${s.partIndex} of ${s.partTotal}`}</p>}
    <div className="flex flex-wrap gap-3 text-[11px] text-sec [overflow-wrap:anywhere]">
      <OutsideLink href={`https://huggingface.co/${s.repoType === "dataset" ? "datasets/" : ""}${s.repoId}/tree/${s.revision}`} label="Hugging Face source" variant="inline" className={INLINE_LINK} />
      <OutsideLink href={`${s.mirrorUrl}/api/v1/torrents/${s.infohashV2.toLowerCase()}.torrent`} label="Mirror torrent metadata" variant="inline" className={INLINE_LINK} />
    </div>
  </>
);

const QuantSelect = ({ label, value, allLabel, options, showBytes = false, onChange }: { label: string; value: string; allLabel: string; options: SwarmQuantOption[]; showBytes?: boolean; onChange: (next: string) => void }) =>
  options.length < 2 ? null : (
    <select aria-label={label} value={value} onChange={(e) => onChange(e.target.value)} className="cloak-input text-[11px] w-full">
      <option value="">{allLabel}</option>
      {options.map((o) => <option key={o.id} value={o.id}>{o.displayName}{showBytes ? ` · ${formatBytes(o.totalBytes)}` : ""}</option>)}
    </select>
  );

interface PendingPirateFaceP2p { repoId: string; expectedRevision: string; expectedInfohash: string; expectedManifestFingerprint: string | null; quant: string | null; includePatterns: string[]; licenseHint: string | null; }
type PendingP2pConfirm = { kind: "openface"; selection: OpenFaceSelectionDto; includePatterns: string[] } | { kind: "pirateface"; pin: PendingPirateFaceP2p };

function ModelSharingPanel({ platform, securityProfile, offlineSessionEnforced, freeDiskBytes }: { platform: AppStateSnapshot["platform"]; securityProfile: AppStateSnapshot["securityProfile"]; offlineSessionEnforced: boolean; freeDiskBytes: number | null }) {
  const [open, setOpen] = useState(false), [status, setStatus] = useState<ModelShareStatusDto | null>(null);
  const [flt, setFlt] = useState({ mirrorUrl: "https://openface.co", query: "", health: "all", safeOnly: true, officialOnly: false, useTor: false, offlineOnly: false });
  const [snapshotInfo, setSnapshotInfo] = useState<OpenFaceSnapshotSyncDto | null>(null);
  const [browse, setBrowse] = useState<OpenFaceBrowseResponseDto | null>(null), [browseLimit, setBrowseLimit] = useState(8);
  const [selectedQuantByItem, setSelectedQuantByItem] = useState<Record<string, string>>({});
  const [downloadError, setDownloadError] = useState<{ attempt: string; reason: string; earlier: boolean } | null>(null);
  const [msg, setMsg] = useState<string | null>(null), [statusError, setStatusError] = useState<string | null>(null), [stopResult, setStopResult] = useState<string | null>(null);
  const [insp, setInsp] = useState({ input: "", result: null as LocalTorrentInspectDto | null, shaFind: null as Sha256ProvenanceResponseDto | null, lastSha: "" });
  const [pendingP2p, setPendingP2p] = useState<PendingP2pConfirm | null>(null), [pendingSeedId, setPendingSeedId] = useState<string | null>(null);
  const [checking, setChecking] = useState<OpenFaceSelectionDto[]>([]), [dismissed, setDismissed] = useState<string[]>([]);
  const [pf, setPf] = useState({ home: null as PirateFaceHomeDto | null, lookup: null as PirateFaceLookupDto | null, licenseHint: null as string | null, sizeHint: 0, quant: "", option: "" });
  const [cs, setCs] = useState({ open: false, roots: [] as DiscoveredModelRootDto[], selected: [] as string[], customDir: "", scan: null as CrossSeedScanResultDto | null });
  const browseSeq = useSeqGuard(), inspectSeq = useSeqGuard(), pfLookupSeq = useSeqGuard(), statusSeq = useSeqGuard();
  const browseTokenRef = useRef(0), browseRef = useRef<OpenFaceBrowseResponseDto | null>(null);
  browseRef.current = browse;
  const sharing = useKeyedAsync(), uiOp = useKeyedAsync(), pfOp = useKeyedAsync(), csOp = useKeyedAsync();

  const posture = evaluateSwarmPosture({
    securityProfile,
    offlineSessionEnforced,
    useTorControlPlane: flt.useTor,
    mirrorIsOnion: flt.mirrorUrl.trim().toLowerCase().includes(".onion"),
    offlineSnapshotOnly: flt.offlineOnly,
    statusLoaded: Boolean(status),
    statusError,
    sandboxEnforced: Boolean(status?.posture.sandboxEnforced),
    workerBinaryAvailable: Boolean(status?.workerBinaryAvailable),
    sandboxDetail: status?.posture.detail,
  });
  const { unavailableReason: unavailable, p2pAllowed, httpsAllowed, effectiveTor, torAllowed, canQueryControlPlane, canBrowseCatalog } = posture;
  const runSwarmOp = <T,>(op: ReturnType<typeof useKeyedAsync>, key: string, fn: () => Promise<T>) =>
    op.run(key, async () => { try { return await fn(); } catch (e) { throw new Error(friendlySwarmError(errText(e))); } });

  const refreshStatus = useCallback(async () => {
    const seq = statusSeq.next();
    try { const snapshot = await cloakIpc.getModelShareStatus(); if (statusSeq.isCurrent(seq)) { setStatus(snapshot); setStatusError(null); } }
    catch (e) { if (statusSeq.isCurrent(seq)) setStatusError(errText(e) || "Try again."); }
  }, [statusSeq]);
  const live = (status?.liveTransfers ?? []).filter((t) => !dismissed.includes(t.id));
  const inProgress = (hash: string) => checking.some((c) => c.infohashV1 === hash)
    || live.some((t) => t.infohashV1 === hash && ["checking", "starting", "downloading", "verifying", "stopping"].includes(t.phase));
  const canStop = (phase: string) => ["checking", "starting", "downloading", "seeding"].includes(phase);
  const transferInProgress = (phase: string) => canStop(phase) || phase === "verifying" || phase === "stopping";
  const ongoing = live.filter((t) => transferInProgress(t.phase)), recent = live.filter((t) => !transferInProgress(t.phase)).slice(0, 12);
  const seedBlock = (id: string) => {
    const seed = ongoing.find((t) => t.kind === "seed" && t.installId === id);
    return seed?.phase === "stopping" ? "Waiting for sharing to stop." : (status?.seedBlocks?.[id] ?? (seed ? "Already sharing this model." : null));
  };
  const seedBlocked = !p2pAllowed || Boolean(pendingSeedId && seedBlock(pendingSeedId));
  useEffect(() => {
    if (!open) return;
    void refreshStatus();
    void cloakIpc.syncOpenFaceSnapshot({ mirrorUrl: flt.mirrorUrl, offlineOnly: true }).then(setSnapshotInfo, () => {});
  }, [open, refreshStatus, securityProfile, offlineSessionEnforced]);
  useEffect(() => { if (!p2pAllowed) setPendingP2p(null); }, [p2pAllowed]);
  useEffect(() => { if (seedBlocked) setPendingSeedId(null); }, [seedBlocked]);
  usePolling(open && (ongoing.length > 0 || checking.length > 0 || sharing.busy), 1500, refreshStatus);

  const prependTransfer = (transfer: LiveModelShareTransferDto) =>
    setStatus((prev) => prev ? { ...prev, liveTransfers: [transfer, ...(prev.liveTransfers ?? []).filter((t) => t.id !== transfer.id)] } : prev);
  const runShare = (key: string, fn: () => Promise<void>, clearStop = false) => {
    uiOp.clearError(); setMsg(null); if (clearStop) setStopResult(null);
    void sharing.run(key, fn);
  };
  const invalidateBrowse = () => { browseSeq.invalidate(); setBrowse(null); setPendingP2p(null); };
  const patchFlt = (patch: Partial<typeof flt>) => { invalidateBrowse(); setFlt((p) => ({ ...p, ...patch })); };
  const applyPreset = (p: (typeof MIRROR_PRESETS)[number]) => patchFlt({
    ...(p.mirror ? { mirrorUrl: p.mirror } : {}), offlineOnly: p.offline,
    ...(p.tor === true ? { useTor: true } : p.tor === false && securityProfile !== "anonCloud" ? { useTor: false } : {}),
  });
  const runBrowse = (opts?: { append?: boolean; health?: string; safeOnly?: boolean }) => {
    const append = Boolean(opts?.append);
    if (append && (uiOp.isBusy("more") || uiOp.isBusy("browse") || !browseRef.current?.hasMore)) return;
    const offset = append ? (browseRef.current?.nextOffset ?? browseRef.current?.items.length ?? 0) : 0;
    let seq = browseTokenRef.current;
    if (!append) { invalidateBrowse(); seq = browseSeq.next(); browseTokenRef.current = seq; setDownloadError(null); setBrowseLimit(8); }
    const nextHealth = opts?.health ?? flt.health;
    void runSeq(uiOp, append ? "more" : "browse", browseSeq, seq, () => cloakIpc.browseOpenFaceCatalog({
      mirrorUrl: flt.mirrorUrl, query: flt.query, health: nextHealth === "all" ? null : nextHealth, limit: 25, offset,
      safeOnly: opts?.safeOnly ?? flt.safeOnly, officialOnly: flt.officialOnly, viaTor: flt.offlineOnly ? false : effectiveTor, offlineSnapshotOnly: flt.offlineOnly,
    }), (r) => {
      if (!append) return setBrowse(r);
      setBrowse((prev) => {
        if (!prev) return r;
        const seen = new Set(prev.items.map((i) => i.selection.id));
        return { ...r, items: [...prev.items, ...r.items.filter((i) => !seen.has(i.selection.id))], stats: r.stats ?? prev.stats };
      });
      setBrowseLimit((n) => n + r.items.length);
    }, (m) => `OpenFace search failed. ${friendlySwarmError(m)}`);
  };
  const syncSnapshot = () => {
    setMsg(null);
    void runSwarmOp(uiOp, "sync", async () => {
      const info = await cloakIpc.syncOpenFaceSnapshot({ mirrorUrl: flt.mirrorUrl, viaTor: effectiveTor, forceRefresh: true, offlineOnly: false });
      setSnapshotInfo(info); setMsg(`Synced local OpenFace snapshot (${formatInt(info.verifiedEntries)} verified entries${info.notModified ? ", unchanged" : ""}).`);
    });
  };
  const loadPirateFaceHome = () => void runSwarmOp(pfOp, "home", async () => { const home = await cloakIpc.getPirateFaceHome({ viaTor: effectiveTor }); setPf((p) => ({ ...p, home })); });
  const closePirateFaceLookup = () => { pfLookupSeq.invalidate(); setPf((p) => ({ ...p, lookup: null, option: "" })); };
  const inspectPirateFaceRepo = (repoId: string, quant: string | null, licenseHint: string | null, sizeHint = 0) => {
    setPf((p) => ({ ...p, licenseHint, sizeHint, option: "" }));
    void runSeq(pfOp, "lookup", pfLookupSeq, pfLookupSeq.next(), () => cloakIpc.lookupPirateFaceRepo({ repoId, quant, viaTor: effectiveTor }), (lookup) =>
      setPf((p) => ({ ...p, lookup, quant: lookup.activeQuant ?? lookup.quants[0]?.quantId ?? "" })), friendlySwarmError);
  };
  const startPirateFaceDl = (pin: PendingPirateFaceP2p, useP2p: boolean) => runShare(`pf:${pin.repoId}`, async () => {
    try {
      const transfer = await cloakIpc.startPirateFaceDownload({ ...pin, useP2p, allowDht: true, viaTor: effectiveTor, explicitP2pConsent: useP2p });
      prependTransfer(transfer); setMsg(`Started Pirate Face ${useP2p ? "P2P" : "HTTPS"} for ${transfer.repoId}.`);
    } catch (e) {
      const reason = errText(e);
      if (/changed|drifted|no longer available/i.test(reason)) closePirateFaceLookup();
      uiOp.setError(`${pin.repoId} · ${friendlySwarmError(reason)}`);
    } finally { await refreshStatus(); }
  });
  const startDl = (selection: OpenFaceSelectionDto, includePatterns: string[], useP2p: boolean) => {
    const seq = browseTokenRef.current;
    setDownloadError(null); setMsg(null); setChecking((prev) => [...prev, selection]);
    void cloakIpc.startOpenFaceDownload({ selection, includePatterns, useP2p, allowDht: true, viaTor: effectiveTor || selection.mirrorUrl.toLowerCase().includes(".onion"), explicitP2pConsent: useP2p })
      .then((transfer) => { prependTransfer(transfer); setMsg(`Started ${useP2p ? "P2P" : "HTTPS"} for ${selection.repoId}.`); }, (e) => {
        const current = browseSeq.isCurrent(seq) && Boolean(browseRef.current?.items.some((row) => row.selection.id === selection.id));
        const { repoId, revision, subset, partIndex, partTotal, mirrorUrl: mUrl } = selection, rawReason = errText(e);
        setDownloadError({ attempt: `${useP2p ? "P2P" : "HTTPS"} download failed for ${repoId} at ${revision} ${subset}${partTotal > 0 ? ` · Part ${partIndex} of ${partTotal}` : ""} from ${mUrl}.`, reason: friendlySwarmError(rawReason), earlier: !current });
        if (current && /changed|no longer available/i.test(rawReason)) setBrowse(null);
      })
      .finally(() => { setChecking((prev) => prev.filter((c) => c.id !== selection.id)); void refreshStatus(); });
  };
  const startSeed = (installId: string) => runShare(`seed:${installId}`, async () => {
    const started = cloakIpc.startModelShareSeed({ installId, uploadCapBps: 1_048_576, allowDht: true, explicitSeedConsent: true });
    void refreshStatus();
    try { await started; } catch (e) { if (errText(e) !== "Sharing cancelled.") throw e; } finally { await refreshStatus(); }
  }, true);
  const exportHfCache = (installId: string) => runShare(`hf:${installId}`, async () => {
    const out = await cloakIpc.exportModelShareHfCache({ installId, preserveExistingRef: false });
    const mode = out.cowClones > 0 ? `${plural(out.cowClones, "CoW clone", "CoW clones")} (0 extra blocks)` : plural(out.filesWritten, "file", "files");
    setMsg(`Exported ${out.repoId} to HF cache (${mode}): ${out.snapshotPath}`);
  });
  const loadCrossSeedRoots = useCallback(() => void csOp.run("roots", async () => {
    const roots = await cloakIpc.listCrossSeedRoots();
    setCs((p) => ({ ...p, roots, selected: p.selected.length > 0 ? p.selected : roots.map((r) => r.path) }));
  }), []);
  const effectiveCrossSeedDirs = Array.from(new Set([...cs.roots.map((r) => r.path).filter((p) => cs.selected.includes(p)), ...(cs.customDir.trim() ? [cs.customDir.trim()] : [])]));
  const refreshCrossSeedScan = async () => { if (effectiveCrossSeedDirs.length > 0) { const scan = await cloakIpc.scanCrossSeedDirs({ dirs: effectiveCrossSeedDirs }); setCs((p) => ({ ...p, scan })); } };
  const scanCrossSeed = () => effectiveCrossSeedDirs.length > 0 && void runSwarmOp(csOp, "scan", refreshCrossSeedScan);
  const ingestCrossSeed = (m: CrossSeedRepoMatchDto) => {
    uiOp.clearError(); setMsg(null);
    void runSwarmOp(csOp, `ingest:${m.infohashV2}`, async () => {
      const res = await cloakIpc.ingestCrossSeedMatch({ infohashV2: m.infohashV2, matchedFiles: m.matchedFiles });
      setMsg(`Staged ${res.repoId} into Verified Local Bundles (${res.cowClones > 0 ? plural(res.cowClones, "CoW clone", "CoW clones") : plural(res.filesIngested, "file", "files")}). Seeding stays off until you start it.`);
      await refreshStatus(); await refreshCrossSeedScan();
    });
  };
  const stopAll = (id?: string) => runShare(`stop:${id ?? "all"}`, async () => {
    const { stopped } = await cloakIpc.stopModelShare(id ?? null).finally(refreshStatus);
    setStopResult(stopped === 0 ? "No transfers stopped." : stopped === 1 ? "Stopped one transfer." : `Stopped ${stopped} transfers.`);
  }, true);
  const runShaFind = (sha256: string, includePirateface: boolean) => {
    setInsp((p) => ({ ...p, result: null, shaFind: includePirateface ? p.shaFind : null, lastSha: sha256 }));
    void runSeq(uiOp, includePirateface ? "shaOnline" : "sha", inspectSeq, inspectSeq.next(),
      () => cloakIpc.findOpenFaceSha256({ sha256, includePirateface, viaTor: includePirateface && effectiveTor }),
      (shaFind) => setInsp((p) => ({ ...p, shaFind })), friendlySwarmError);
  };
  const inspect = () => {
    const t = insp.input.trim(); if (!t) return;
    if (isHexSha256(t)) return runShaFind(t.toLowerCase(), false);
    setInsp((p) => ({ ...p, result: null, shaFind: null, lastSha: "" }));
    void runSeq(uiOp, "inspect", inspectSeq, inspectSeq.next(), () => cloakIpc.inspectLocalTorrent(t), (result) => setInsp((p) => ({ ...p, result })), friendlySwarmError);
  };

  const installs = Object.values(status?.coordinator.installs ?? {}).sort((a, b) => a.installId.localeCompare(b.installId));
  const pfQuantOptions = pf.lookup ? groupGgufQuantOptions(pf.lookup.files) : [];
  const pfSelectedOpt = pfQuantOptions.find((o) => o.id === pf.option);
  const pfIncompleteQuant = pfSelectedOpt?.isComplete === false;
  const pfIncludePatterns = pfSelectedOpt?.includePatterns ?? [];
  const pfTargetBytes = pf.option ? 0 : pf.sizeHint;
  const supportsHardLinks = status?.fsProbe?.supportsHardLinks ?? true;
  const pfDiskCheck = checkDownloadDiskSpace(pfTargetBytes, freeDiskBytes, supportsHardLinks);
  const pfDiskBlocked = pfDiskCheck.status === "insufficient";
  const pfActive = Boolean(pf.lookup && (sharing.isBusy(`pf:${pf.lookup.repoId}`) || inProgress(pf.lookup.infohash)));
  const pfPin: PendingPirateFaceP2p | null = pf.lookup ? { repoId: pf.lookup.repoId, expectedRevision: pf.lookup.revision, expectedInfohash: pf.lookup.infohash, expectedManifestFingerprint: pf.lookup.manifestFingerprint ?? null, quant: pf.lookup.activeQuant, includePatterns: pfIncludePatterns, licenseHint: pf.lookup.license ?? pf.licenseHint } : null;
  const pfP2pBtn = pfPin ? <button type="button" disabled={pfActive || !p2pAllowed || pfIncompleteQuant || pfDiskBlocked} onClick={() => setPendingP2p({ kind: "pirateface", pin: pfPin })} className="cloak-btn-secondary text-[11px]">Download via P2P…</button> : null;
  const browsing = uiOp.isBusy("browse"), loadingMore = uiOp.isBusy("more"), shaOnlineLoading = uiOp.isBusy("shaOnline");
  const browsePreset = (patch: { health: string; safeOnly?: boolean }) => { setFlt((p) => ({ ...p, ...patch })); runBrowse(patch); };
  const loadMoreBtn = (label: string, busyLabel: string) => <button type="button" disabled={loadingMore || !canBrowseCatalog} onClick={() => runBrowse({ append: true })} className="cloak-btn-secondary text-[11px]">{loadingMore ? busyLabel : label}</button>;
  const p2pInfo = pendingP2p?.kind === "pirateface"
    ? { title: "Join Pirate Face BitTorrent Swarm?", repoId: pendingP2p.pin.repoId, rev: pendingP2p.pin.expectedRevision, patterns: pendingP2p.pin.includePatterns, source: "the Pirate Face community swarm", note: "Cloak verifies every file’s SHA-256 inside OS confinement with uploads disabled during download." }
    : pendingP2p ? { title: "Join Public BitTorrent Swarm?", repoId: pendingP2p.selection.repoId, rev: pendingP2p.selection.revision, patterns: pendingP2p.includePatterns, source: pendingP2p.selection.mirrorUrl, note: "Cloak runs the worker inside OS confinement with model-payload upload disabled until every file passes full SHA-256 verification." } : null;
  const shaHits = insp.shaFind ? [
    ...insp.shaFind.openfaceHits.map((h) => ({ key: `of:${h.repoId}:${h.revision}:${h.filePath}`, title: `OpenFace Snapshot · ${h.repoId} · ${h.filePath}`, meta: `rev ${h.revision.slice(0, 12)} · ${formatBytes(h.sizeBytes)} · ${plural(h.locallyVerifiedWitnesses, "approved witness", "approved witnesses")} · ${h.license ?? "Unspecified"}` })),
    ...insp.shaFind.piratefaceHits.map((h) => ({ key: `pf:${h.repoId}:${h.path}:${h.sha256}`, title: `Pirate Face · ${h.repoId} · ${h.path}`, meta: h.revision ? `rev ${h.revision.slice(0, 12)}${h.infohash ? ` · ih ${h.infohash}` : ""}` : "" })),
  ] : [];
  const tor = insp.result?.torrent ?? null, mag = insp.result?.magnet ?? null;
  const torBytes = tor ? Number(tor.totalBytesDecimal) : 0, torPickles = tor?.pickleWarningFiles ?? [];
  const torSize = tor ? (Number.isFinite(torBytes) && torBytes >= 0 ? `${formatBytes(torBytes)} (${torBytes.toLocaleString()} bytes)` : `${tor.totalBytesDecimal} B`) : "";

  return (
    <>
      <Disclosure title="Community Model Downloads" subtitle="Verified HTTPS downloads · Peer sharing is opt-in" open={open} onToggle={() => setOpen((v) => !v)}>
        <div className="space-y-3 text-[12px] [overflow-wrap:anywhere]">
          {statusError ? <div role="alert" className="flex flex-wrap items-center gap-2 text-err"><span>Couldn’t refresh sharing status. {statusError}</span><button type="button" className="cloak-btn-secondary" onClick={refreshStatus}>Retry</button></div> : !status && <p role="status">Checking sharing status…</p>}
          {status && (
            <ItemRow className="" primary={<span className="text-[11.5px] font-normal text-sec" title={`${status.posture.sandboxMode} · ${status.capabilities.engineName} ${status.capabilities.engineVersion}`}><span className={p2pAllowed ? "font-medium text-ok" : "font-medium text-warn"}>{p2pAllowed ? "Peer sharing available" : "Peer sharing unavailable"}</span>{effectiveTor && <span className={torAllowed ? " text-ok" : " text-warn"}> · {torAllowed ? "Routing via Tor" : "Tor unavailable"}</span>}</span>}
              actions={ongoing.some((t) => canStop(t.phase)) ? <button type="button" disabled={sharing.hasBusyPrefix("stop:")} onClick={() => stopAll()} className="cloak-btn-secondary text-err">{sharing.isBusy("stop:all") ? "Stopping…" : "Stop All"}</button> : undefined} />
          )}
          {(unavailable || p2pAllowed) && <p className="text-[11.5px] text-sec">{unavailable ?? status?.posture.detail}</p>}
          {status?.fsProbe?.warning && <p role="status" className="text-[11.5px] text-warn">{status.fsProbe.warning}</p>}
          {stopResult && <p role="status" className="text-sec">{stopResult}</p>}
          <StatusNote error={sharing.error} />

          <SubtlePanel className="p-2.5 space-y-2">
            <span className="font-semibold text-[11.5px]">Community Spotlight</span>
            <p className="text-[11.5px] text-sec">Download verified open-weight models or help preserve models with few peers. Every file is verified before saving, and uploads stay off during downloads.</p>
            <div className="flex flex-wrap items-center gap-1.5">
              <button type="button" disabled={pfOp.isBusy("home") || !canQueryControlPlane} onClick={loadPirateFaceHome} className="cloak-btn-secondary text-[11px]">{pfOp.isBusy("home") ? "Loading Spotlight…" : "Load Live Spotlight"}</button>
              <button type="button" disabled={!canBrowseCatalog} onClick={() => browsePreset({ health: "endangered", safeOnly: true })} className="cloak-btn-secondary text-[11px]">Browse Low-Availability (&lt;3)</button>
              <button type="button" disabled={!canBrowseCatalog} onClick={() => browsePreset({ health: "all" })} className="cloak-btn-secondary text-[11px]">Browse All Verified Models</button>
            </div>
            <StatusNote error={pfOp.error} className="text-[11.5px]" />
            {pf.home && (
              <div className="space-y-1.5">
                {pf.home.spotlights.slice(0, 4).map((sp) => (
                  <SubtlePanel key={`${sp.repoId}:${sp.infohash}`} className="p-2 space-y-1 text-[11px]">
                    <p dir="auto" className="font-semibold">{sp.repoId}</p>
                    <ProgressBar percent={sp.progressPct} label={sp.repoId} tone="ok" />
                    <div className="flex flex-wrap items-center gap-1.5 text-muted tabular-nums">
                      <OrgTrustBadges isOfficial={sp.isOfficialOrg} typosquatOf={sp.typosquatOf} />
                      <span>{formatInt(sp.seeders)} / {formatInt(sp.targetSeeders)} peers ({sp.progressPct}%)</span>
                      {sp.sizeBytes > 0 && <span>· {formatBytes(sp.sizeBytes)}</span>}
                      <VerifiedBadge openface={sp.openfaceWitnessVerified} prefix="· " />
                      <span>· {sp.license?.trim() || "License unspecified"}</span>
                      <button type="button" disabled={pfOp.isBusy("lookup") || !canQueryControlPlane} onClick={() => inspectPirateFaceRepo(sp.repoId, null, sp.license, sp.sizeBytes)} className="cloak-btn-secondary text-[11px]">Inspect Versions</button>
                    </div>
                  </SubtlePanel>
                ))}
                {pf.home.needsSeeders.length > 0 && <div className="flex flex-wrap items-center gap-1"><span className="text-[11px] text-muted">Needs peers:</span>{pf.home.needsSeeders.slice(0, 6).map((n) => <button key={n.repoId} type="button" disabled={pfOp.isBusy("lookup") || !canQueryControlPlane} onClick={() => inspectPirateFaceRepo(n.repoId, null, null)} className="cloak-btn-secondary text-[11px]">{n.repoId} · {formatInt(n.requestCount)}</button>)}</div>}
                <p className="text-[10.5px] text-muted">{pf.home.note}</p>
              </div>
            )}
            {pfOp.isBusy("lookup") && <p role="status" className="text-[11px] text-sec">Checking available model versions…</p>}
            {pf.lookup && pfPin && (
              <SubtlePanel className="p-2.5 space-y-1.5 text-[11px]">
                <div className="flex items-center justify-between gap-2"><strong dir="auto">{pf.lookup.repoId}</strong><button type="button" onClick={closePirateFaceLookup} className="cloak-btn-secondary text-[10.5px]">Close</button></div>
                <p className="font-mono-cloak text-muted">rev {pf.lookup.revision.slice(0, 12)} · {plural(pf.lookup.seeders, "peer", "peers")} · {plural(pf.lookup.files.length, "file", "files")}</p>
                <div className="flex flex-wrap items-center gap-1.5"><OrgTrustBadges isOfficial={pf.lookup.isOfficialOrg} typosquatOf={pf.lookup.typosquatOf} /><VerifiedBadge openface={pf.lookup.openfaceWitnessVerified} /><CautionBadge pickleFiles={pf.lookup.pickleWarningFiles} hasPython={pf.lookup.hasPythonCode} pythonFiles={pf.lookup.pythonWarningFiles} /><span className="text-muted">License: {(pf.lookup.license ?? pf.licenseHint)?.trim() || "Unspecified (download-only)"}</span></div>
                {pf.lookup.quants.length > 1 && <div className="flex flex-wrap items-center gap-1.5"><select aria-label="Model version set" value={pf.quant} onChange={(e) => setPf((p) => ({ ...p, quant: e.target.value }))} className="cloak-input text-[11px] flex-1 min-w-0">{pf.lookup.quants.map((q) => <option key={q.quantId} value={q.quantId}>{q.label} ({q.quantId})</option>)}</select><button type="button" disabled={pfOp.isBusy("lookup") || !canQueryControlPlane} onClick={() => inspectPirateFaceRepo(pf.lookup!.repoId, pf.quant || null, pf.lookup!.license ?? pf.licenseHint, pf.sizeHint)} className="cloak-btn-secondary text-[11px]">Load Version</button></div>}
                <QuantSelect label="Select model file size" value={pf.option} allLabel={`All files (${pf.lookup.files.length})`} options={pfQuantOptions} onChange={(option) => setPf((p) => ({ ...p, option }))} />
                {pfIncompleteQuant && <p className="text-warn">Selected split GGUF is missing shards and cannot run. Choose another quant or All files.</p>}
                {pfDiskCheck.status === "insufficient" && <p className="text-warn tabular-nums">Not enough free disk space: needs {formatBytes(pfDiskCheck.requiredBytes)}{pfDiskCheck.requiresDoubleSpace ? " (2× copy headroom on this drive)" : " (including verification headroom)"}, only {formatBytes(pfDiskCheck.availableBytes)} free.</p>}
                <div className="flex flex-wrap items-center gap-2">{pf.lookup.hfBacked ? <button type="button" disabled={pfActive || !httpsAllowed || pfIncompleteQuant || pfDiskBlocked} onClick={() => startPirateFaceDl(pfPin, false)} className="cloak-btn-primary text-[11px]">Download</button> : pfP2pBtn}</div>
                {pf.lookup.hfBacked && posture.httpsBlockedReason && <p className="text-sec">{posture.httpsBlockedReason}</p>}
                {pf.lookup.hfBacked && <details className="text-[11px] text-sec"><summary className="block w-full cursor-pointer text-sec hover:text-ink">Advanced: Peer-to-peer download</summary><div className="mt-1.5 flex flex-wrap items-center gap-2">{pfP2pBtn}<span className="text-muted">{posture.p2pBlockedReason ?? "Uses public BitTorrent peers (requires confirmation)."}</span></div></details>}
                <p className="text-[10.5px] text-muted">{pf.lookup.note}</p>
              </SubtlePanel>
            )}
          </SubtlePanel>

          {checking.filter((c) => !live.some((t) => t.phase === "checking" && t.selection?.id === c.id)).map((c) =>
            <div role="status" className="[overflow-wrap:anywhere]" key={c.id}>Checking files for {c.repoId}…<OpenFaceSources selection={c} /></div>)}
          {live.length > 0 && (
            <div className="space-y-1.5 border-t border-hairline pt-2">
              <p className="font-semibold text-[11.5px]">Transfers</p>
              {[...ongoing, ...recent].map((t) => {
                const choice = t.selection, isSeed = t.kind === "seed", retryPatterns = (t.includePatterns ?? []).map((p) => p.trim()).filter(Boolean);
                const stopping = sharing.isBusy("stop:all") || sharing.isBusy(`stop:${t.id}`), reason = isSeed && t.phase === "completed" ? status?.coordinator.shares?.[t.id]?.pauseReasons[0] : null;
                return (
                  <SubtlePanel key={t.id} className="p-2 space-y-1 text-[11px]">
                    <ItemRow className="min-w-0" primary={<strong dir="auto" className="text-[11px]">{t.repoId || t.id}</strong>}
                      badge={<><span className="text-[11px] text-muted">{TRANSFER_KIND[t.kind] ?? t.kind}</span><StatusPill tone={t.phase === "failed" ? "amber" : t.phase === "completed" ? "green" : "neutral"}>{t.phase === "completed" && !isSeed ? "Verified" : (TRANSFER_PHASE[t.phase] ?? t.phase)}</StatusPill></>}
                      actions={canStop(t.phase) ? <button type="button" disabled={stopping} onClick={() => stopAll(t.id)} className="cloak-btn-secondary text-[11px]">{stopping ? "Stopping…" : "Stop"}</button> : undefined} />
                    {choice && <OpenFaceSources selection={choice} showRevision />}
                    {retryPatterns.length > 0 && <p className="font-mono-cloak text-muted [overflow-wrap:anywhere]">Selected files: {retryPatterns.join(", ")}</p>}
                    {choice && t.phase === "failed" && httpsAllowed && !inProgress(choice.infohashV1) && (t.kind === "download-https" || (p2pAllowed && status?.workerBinaryAvailable)) && <button type="button" className="cloak-btn-secondary" onClick={() => t.kind === "download-https" ? startDl(choice, retryPatterns, false) : setPendingP2p({ kind: "openface", selection: choice, includePatterns: retryPatterns })}>Retry {t.kind === "download-https" ? "Download" : "P2P"}</button>}
                    {!transferInProgress(t.phase) && <button type="button" className="cloak-btn-secondary" onClick={() => setDismissed((prev) => [...prev, t.id])}>Dismiss</button>}
                    {!isSeed && t.totalBytes > 0 && (t.phase === "downloading" || t.phase === "verifying") && <ProgressBar percent={Math.min(100, Math.max(0, (t.downloadedBytes / t.totalBytes) * 100))} label={t.repoId} tone="ok" />}
                    {t.phase === "verifying" && <p className="text-sec">Download finished. Cloak is checking the files. This step can’t be cancelled.</p>}
                    {reason && <p className="text-sec">{reason}</p>}
                    <p dir="ltr" className="tabular-nums text-muted">{!isSeed && <>↓{formatBytes(t.downloadedBytes)} / {formatBytes(t.totalBytes)} · </>}↑{formatBytes(t.uploadedBytes)} · {plural(t.livePeers, "peer", "peers")}</p>
                    {t.error && <p className="text-err [overflow-wrap:anywhere]">{friendlySwarmError(t.error)}</p>}
                  </SubtlePanel>
                );
              })}
            </div>
          )}

          <div className="space-y-2 border-t border-hairline pt-2.5">
            <form className="flex flex-wrap gap-1.5" onSubmit={(e) => { e.preventDefault(); if (canBrowseCatalog && !browsing) runBrowse(); }}>
              <input aria-label="Search OpenFace models" value={flt.query} onChange={(e) => patchFlt({ query: e.target.value })} maxLength={160} placeholder={flt.offlineOnly ? "Search local verified catalog (offline)…" : "Search community models (Qwen, Whisper, BGE)…"} className="cloak-input min-w-0 flex-auto" />
              <select aria-label="Filter model availability" value={flt.health} onChange={(e) => patchFlt({ health: e.target.value })} className="cloak-input w-32 shrink-0"><option value="all">All availability</option><option value="endangered">Low availability</option><option value="vulnerable">Limited peers</option></select>
              {([["safeOnly", "Hide pickle & Python"], ["officialOnly", "Official orgs only"]] as const).map(([key, label]) => <label key={key} className="inline-flex shrink-0 items-center gap-1 text-[11.5px] text-sec"><input type="checkbox" checked={flt[key]} onChange={(e) => patchFlt({ [key]: e.target.checked })} />{label}</label>)}
              <button type="submit" disabled={browsing || !canBrowseCatalog} className="cloak-btn-secondary shrink-0">{browsing ? "Loading…" : flt.offlineOnly ? "Search Local" : "Browse Catalog"}</button>
            </form>
            <div className="flex flex-wrap items-center gap-1.5 text-[11px]">
              {MIRROR_PRESETS.map((p) => <button key={p.label} type="button" onClick={() => applyPreset(p)} className="cloak-btn-secondary text-[11px]">{p.label}</button>)}
              <label className="inline-flex shrink-0 items-center gap-1 text-sec"><input type="checkbox" checked={flt.useTor} onChange={(e) => patchFlt({ useTor: e.target.checked })} />Route via Tor</label>
              <button type="button" disabled={uiOp.isBusy("sync") || !canQueryControlPlane} onClick={syncSnapshot} className="cloak-btn-secondary text-[11px]">{uiOp.isBusy("sync") ? "Syncing…" : "Sync Snapshot"}</button>
            </div>
            {snapshotInfo && <p className="text-[11px] tabular-nums text-muted">Local catalog: {formatInt(snapshotInfo.verifiedEntries)} verified{snapshotInfo.rejectedEntries > 0 ? ` · ${formatInt(snapshotInfo.rejectedEntries)} rejected` : ""}{snapshotInfo.notModified ? " · Up to date" : ""}{snapshotInfo.staleFallback ? " · Cached snapshot (offline fallback)" : ""}{snapshotInfo.viaTor ? " · via Tor" : ""}</p>}
            {!flt.offlineOnly && (
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="shrink-0 text-[11px] text-muted">Mirror:</span>
                <input aria-label="OpenFace mirror URL" dir="ltr" value={flt.mirrorUrl} onChange={(e) => patchFlt({ mirrorUrl: e.target.value })} maxLength={256} className="cloak-input font-mono-cloak text-[11px] min-w-0 flex-auto" />
                {flt.mirrorUrl.trim() !== "https://openface.co" && <button type="button" onClick={() => applyPreset(MIRROR_PRESETS[0])} className="cloak-btn-secondary shrink-0 text-[11px]">Reset</button>}
              </div>
            )}
            {!canBrowseCatalog && (
              <div className="space-y-1.5">
                {posture.catalogBlockedReason && <p className="text-sec">{posture.catalogBlockedReason}</p>}
                {(posture.canOfferClearnetOpenFaceSwitch || posture.canOfferLocalSnapshotSwitch) && (
                  <div className="flex flex-wrap items-center gap-1.5">
                    {posture.canOfferClearnetOpenFaceSwitch && <button type="button" onClick={() => applyPreset(MIRROR_PRESETS[0])} className="cloak-btn-secondary text-[11px]">Use openface.co</button>}
                    {posture.canOfferLocalSnapshotSwitch && <button type="button" onClick={() => applyPreset(MIRROR_PRESETS[2])} className="cloak-btn-secondary text-[11px]">Use Local Snapshot</button>}
                  </div>
                )}
              </div>
            )}
            {browse && (
              <div className="space-y-1.5">
                {browse.stats && <p className="text-[11px] tabular-nums text-muted">Catalog: {plural(browse.stats.verified_repos, "verified model", "verified models")} · {plural(browse.stats.active_swarm_seeders, "active peer", "active peers")} · {formatInt(browse.stats.endangered_count)} low availability</p>}
                {browse.items.length === 0 ? (
                  <SubtlePanel className="p-2.5 text-[11.5px] text-sec space-y-1">
                    <p>No listings on this page matched{flt.query.trim() ? ` "${flt.query.trim()}"` : ""}.{(flt.safeOnly || flt.officialOnly || flt.health !== "all") ? " Try turning off Official orgs only, showing pickle/Python files, or setting availability to All." : ""}</p>
                    {browse.hasMore && loadMoreBtn("Load next page", "Loading next page…")}
                  </SubtlePanel>
                ) : (
                  <>
                    {browse.items.slice(0, browseLimit).map((item) => {
                      const extraFmts = Math.max(0, item.formats.length - 4), { selection, downloadIssue } = item, active = inProgress(selection.infohashV1);
                      const quantOptions = groupGgufQuantOptions(item.files ?? []), selectedQuant = selectedQuantByItem[selection.id] ?? "";
                      const selectedOption = quantOptions.find((o) => o.id === selectedQuant);
                      const incompleteQuant = selectedOption?.isComplete === false;
                      const includePatterns = selectedOption?.includePatterns ?? [];
                      const targetBytes = selectedDownloadBytes(item.totalSizeBytes, selectedQuant, quantOptions);
                      const itemDiskCheck = checkDownloadDiskSpace(targetBytes, freeDiskBytes, supportsHardLinks);
                      const itemDiskBlocked = itemDiskCheck.status === "insufficient";
                      const peerIssue = !item.locallyVerifiedWitnesses ? "Peer download requires an approved OpenFace signature." : posture.p2pBlockedReason;
                      const healthKey = item.health.trim().toLowerCase(), healthText = HEALTH_LABEL[healthKey] ?? (healthKey ? `${healthKey[0].toUpperCase()}${healthKey.slice(1)}` : "Availability unknown");
                      const rescueHint = endangeredRescueHint(item.health, item.seederCount, item.seedingEligible);
                      return (
                        <SubtlePanel key={selection.id} className="p-2.5 space-y-1.5">
                          <ItemRow className="min-w-0" primary={<span dir="auto" className="font-semibold text-[12px]">{item.repoId}</span>}
                            actions={<><span className="text-[11px] tabular-nums text-muted">{formatBytes(targetBytes)}</span><button type="button" disabled={active || !!downloadIssue || !httpsAllowed || incompleteQuant || itemDiskBlocked} title="Verified HTTPS download (privacy-first default)" onClick={() => startDl(selection, includePatterns, false)} className="cloak-btn-primary text-[11px]">Download</button></>} />
                          {!downloadIssue && <QuantSelect label={`Select version for ${item.repoId}`} value={selectedQuant} allLabel={`All files (${formatBytes(item.totalSizeBytes)})`} options={quantOptions} showBytes onChange={(v) => setSelectedQuantByItem((prev) => ({ ...prev, [selection.id]: v }))} />}
                          <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[11px] text-muted tabular-nums">
                            <OrgTrustBadges isOfficial={item.isOfficialOrg} typosquatOf={item.typosquatOf} /><span className={healthKey === "endangered" ? "font-medium text-warn" : "text-sec"} title={rescueHint ?? undefined}>{healthText}</span><CautionBadge pickleFiles={item.pickleWarningFiles} hasPython={item.hasPythonCode} pythonFiles={item.pythonWarningFiles} />
                            <span>· {seederClarityLabel(item.seederCount)}</span><span>· License: {item.license?.trim() || "Unspecified"}</span><span title={item.verifiedWitnessLabels?.join(", ") || undefined}>· {item.locallyVerifiedWitnesses > 0 ? `Verified (${plural(item.locallyVerifiedWitnesses, "signer", "signers")})` : item.validSignatureCount ? "Unapproved signer" : "No verified signature"}</span>{item.formats.length > 0 && <span className="font-mono-cloak">· {item.formats.slice(0, 4).join(", ")}{extraFmts > 0 ? ` +${extraFmts}` : ""}</span>}
                          </div>
                          {downloadIssue ? <p className="text-sec">{downloadIssue}</p> : <>
                            {incompleteQuant && <p className="text-warn">Selected split GGUF is missing shards and cannot run. Choose another quant or All files.</p>}
                            {itemDiskCheck.status === "insufficient" && !active && <p className="text-warn tabular-nums">Not enough free disk space: needs {formatBytes(itemDiskCheck.requiredBytes)}{itemDiskCheck.requiresDoubleSpace ? " (2× copy headroom on this drive)" : " (including verification headroom)"}, only {formatBytes(itemDiskCheck.availableBytes)} free.</p>}
                            {active && <p className="text-sec">A download for these files is in progress.</p>}
                            {!active && posture.httpsBlockedReason && <p className="text-sec">{posture.httpsBlockedReason}</p>}
                            {!active && rescueHint && <p className="text-[11px] text-muted">{rescueHint}</p>}
                            <details className="text-[11px] text-sec">
                              <summary className="block w-full cursor-pointer text-sec hover:text-ink">Files ({formatInt(item.files.length)}) &amp; advanced options</summary>
                              <div className="mt-1.5 space-y-1.5">
                                <OpenFaceSources selection={selection} prefix={item.repoType} showRevision />
                                <div className="flex flex-wrap items-center gap-2"><button type="button" disabled={active || !!downloadIssue || !!peerIssue || incompleteQuant || itemDiskBlocked} onClick={() => setPendingP2p({ kind: "openface", selection, includePatterns })} className="cloak-btn-secondary text-[11px]" title={p2pAllowed ? "Join confined verified-first swarm (0 B upload until SHA-256)" : "Requires All modes + OS worker confinement"}>Download via P2P…</button>{peerIssue && <span className="text-muted">{peerIssue}</span>}</div>
                                {item.files.slice(0, 25).map((file) => <p key={file.path} className="[overflow-wrap:anywhere]"><OutsideLink href={file.url} label={file.path} variant="inline" className={INLINE_LINK} /> · {formatBytes(file.size)} · <span className="font-mono-cloak text-muted" title={`SHA-256: ${file.sha256}`}>sha256:{file.sha256.slice(0, 10)}…</span></p>)}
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
                      {browse.items.length <= browseLimit && browse.hasMore && loadMoreBtn("Load more", "Loading more…")}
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
              <PaginatedList items={installs} step={8} as="div" className="space-y-1" footerClassName="pt-1" renderItem={(inst) => {
                const starting = sharing.isBusy(`seed:${inst.installId}`), exportingHf = sharing.isBusy(`hf:${inst.installId}`), reason = seedBlock(inst.installId);
                return (
                  <ItemRow key={inst.installId} className="cloak-subtle p-2 text-[11px] min-w-0"
                    primary={<span dir="auto" className="font-semibold text-[11px]">{inst.repoId || inst.installId}</span>}
                    secondary={<><p dir="ltr" className="font-mono-cloak text-[11px] text-muted tabular-nums">{inst.installId}{inst.licenseSpdx?.trim() ? ` · ${inst.licenseSpdx.trim()}` : ""} · {formatBytes(inst.totalBytes)}</p>{!starting && reason && <p className="text-[11px] text-sec">{reason}</p>}</>}
                    actions={<>
                      <button type="button" aria-label={`Show ${inst.repoId ?? inst.installId} in ${fileManagerLabel(platform)}`} title={`Show in ${fileManagerLabel(platform)}`} onClick={() => { uiOp.clearError(); void cloakIpc.showModelShareInstall(inst.installId).catch((e) => uiOp.setError(errText(e))); }} className="cloak-btn-secondary"><FolderOpen aria-hidden="true" className="h-3.5 w-3.5" /></button>
                      <button type="button" disabled={exportingHf} onClick={() => exportHfCache(inst.installId)} className="cloak-btn-secondary text-[11px]" title="Export verified files to your standard Hugging Face cache using isolated copies">{exportingHf ? "Exporting…" : "Export to HF Cache"}</button>
                      <button type="button" disabled={!p2pAllowed || starting || Boolean(reason)} onClick={() => setPendingSeedId(inst.installId)} className="cloak-btn-secondary text-[11px]">{starting ? "Starting…" : "Share (1 MiB/s)"}</button>
                    </>} />
                );
              }} />
            </div>
          )}

          <div className="border-t border-hairline pt-2">
            <Disclosure title="Match Existing Local Models" subtitle="Scan Ollama, LM Studio, HF Cache, llama.cpp, or ComfyUI folders offline" open={cs.open} onToggle={() => { const next = !cs.open; setCs((p) => ({ ...p, open: next })); if (next && cs.roots.length === 0) loadCrossSeedRoots(); }}>
              <div className="space-y-2 text-[11.5px]">
                <p className="text-sec">Matches local model files offline against your local verified catalog. Complete permissive-license matches are copied safely into Cloak without enabling sharing.</p>
                {!snapshotInfo && (
                  <div className="flex flex-wrap items-center gap-2">
                    <p className="text-warn">Sync Local Snapshot first so Cloak can match models offline.</p>
                    {canQueryControlPlane && <button type="button" disabled={uiOp.isBusy("sync")} onClick={syncSnapshot} className="cloak-btn-secondary text-[11px]">{uiOp.isBusy("sync") ? "Syncing…" : "Sync Snapshot"}</button>}
                  </div>
                )}
                {cs.roots.length > 0 && <div className="space-y-1">{cs.roots.map((r) => <label key={r.path} className="flex items-start gap-1.5 text-[11px]"><input type="checkbox" checked={cs.selected.includes(r.path)} onChange={(e) => setCs((p) => ({ ...p, selected: e.target.checked ? [...p.selected, r.path] : p.selected.filter((x) => x !== r.path) }))} /><span className="min-w-0"><strong>{r.label}</strong> <span className="font-mono-cloak text-muted [overflow-wrap:anywhere]">{r.path}</span></span></label>)}</div>}
                <div className="flex flex-wrap gap-1.5">
                  <input aria-label="Optional extra folder for cross-seeding" value={cs.customDir} onChange={(e) => setCs((p) => ({ ...p, customDir: e.target.value }))} placeholder="Optional extra folder (external drive or NAS)…" className="cloak-input font-mono-cloak text-[11px] min-w-0 flex-1" />
                  <button type="button" onClick={async () => { const dir = await pickFolderDialog(); if (dir) setCs((p) => ({ ...p, customDir: dir })); }} className="cloak-btn-secondary text-[11px]">Browse…</button>
                  <button type="button" disabled={csOp.isBusy("roots")} onClick={loadCrossSeedRoots} className="cloak-btn-secondary text-[11px]">Refresh Folders</button>
                  <button type="button" disabled={csOp.isBusy("scan") || effectiveCrossSeedDirs.length === 0} onClick={scanCrossSeed} className="cloak-btn-secondary text-[11px]">{csOp.isBusy("scan") ? "Scanning…" : "Scan Selected"}</button>
                </div>
                <StatusNote error={csOp.error} className="text-[11.5px]" />
                {cs.scan && (
                  <div className="space-y-1.5">
                    <p className="text-[11px] tabular-nums text-muted">Scanned {plural(cs.scan.stats.filesVisited, "file", "files")} · {formatInt(cs.scan.stats.filesHashed)} hashed · {formatInt(cs.scan.stats.cacheHits)} cached · {plural(cs.scan.stats.fullRepos, "complete match", "complete matches")}</p>
                    {cs.scan.matches.length === 0 ? <p className="text-sec">No verified model files matched in the selected folders.</p> : cs.scan.matches.slice(0, 15).map((m) => (
                      <SubtlePanel key={`${m.infohashV2}:${m.revision}`} className="p-2 space-y-1 text-[11px]">
                        <p dir="auto" className="font-semibold">{m.repoId}</p>
                        <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                          <OrgTrustBadges isOfficial={m.isOfficialOrg} typosquatOf={m.typosquatOf} />
                          <span className={m.fullMatch ? "font-medium text-ok" : "text-sec"}>{m.fullMatch ? `Complete (${m.matchedFiles.length}/${m.totalFiles})` : `Partial (${m.matchedFiles.length}/${m.totalFiles})`}</span>
                          <span className="text-muted tabular-nums">{formatBytes(m.matchedBytes)} · {m.license?.trim() || "License unspecified"}</span>
                          {m.alreadyInstalled ? <span className="font-medium text-ok">Already in Cloak</span> : m.fullMatch && m.seedingEligible ? <button type="button" disabled={csOp.isBusy(`ingest:${m.infohashV2}`)} onClick={() => ingestCrossSeed(m)} className="cloak-btn-secondary text-[11px]">{csOp.isBusy(`ingest:${m.infohashV2}`) ? "Adding…" : "Add to Cloak"}</button> : <span className="text-muted">{!m.fullMatch ? "Partial match (complete model required)" : (m.seedingDenialReason ?? "Not eligible for sharing")}</span>}
                        </div>
                      </SubtlePanel>
                    ))}
                  </div>
                )}
              </div>
            </Disclosure>
          </div>

          <StatusNote notice={msg} error={uiOp.error} className="text-[11.5px]" />
          {downloadError && <div dir="ltr" role="alert" className="text-[11.5px] text-err [overflow-wrap:anywhere]">{downloadError.earlier ? <>Earlier {downloadError.attempt} Review the latest listing before retrying.<details><summary className="block w-full cursor-pointer font-medium">Original download error</summary>{downloadError.reason}</details></> : <>{downloadError.attempt} {downloadError.reason}</>}</div>}
          <form className="flex gap-1.5 border-t border-hairline pt-2.5" onSubmit={(e) => { e.preventDefault(); inspect(); }}>
            <input aria-label="Torrent file path, magnet URI, or 64-char SHA-256" value={insp.input} onChange={(e) => { inspectSeq.invalidate(); setInsp({ input: e.target.value, result: null, shaFind: null, lastSha: "" }); uiOp.clearError(); }} maxLength={2048} placeholder="Local .torrent, magnet: URI, or 64-char file SHA-256 (offline)…" className="cloak-input font-mono-cloak min-w-0 flex-1" />
            <button type="submit" disabled={!insp.input.trim()} className="cloak-btn-secondary shrink-0">Inspect</button>
          </form>
          {insp.shaFind && (
            <SubtlePanel className="p-2.5 space-y-1.5 text-[11.5px]">
              {shaHits.map((h) => <div key={h.key}><p dir="auto" className="font-semibold">{h.title}</p>{h.meta && <p className="font-mono-cloak text-[11px] text-muted">{h.meta}</p>}</div>)}
              {insp.shaFind.piratefaceStatus === "skipped" && insp.shaFind.openfaceHits.length === 0 && <p className="text-sec">No matches in the local OpenFace snapshot (offline lookup, zero network egress).</p>}
              {insp.shaFind.piratefaceStatus === "ok" && shaHits.length === 0 && <p className="text-sec">No provenance matches found in the local OpenFace snapshot or Pirate Face.</p>}
              {insp.shaFind.piratefaceStatus === "unavailable" && <p className="text-warn">Pirate Face unavailable: {insp.shaFind.piratefaceError ?? "Lookup failed."}</p>}
              {insp.shaFind.piratefaceStatus === "policyDenied" && <p className="text-sec">Pirate Face online lookup blocked: {insp.shaFind.piratefaceError ?? "Disallowed by current security profile."}</p>}
              {(insp.shaFind.piratefaceStatus === "skipped" || insp.shaFind.piratefaceStatus === "unavailable") && canQueryControlPlane && insp.lastSha && <button type="button" disabled={shaOnlineLoading} onClick={() => runShaFind(insp.lastSha, true)} className="cloak-btn-secondary text-[11px]">{insp.shaFind.piratefaceStatus === "unavailable" ? (shaOnlineLoading ? "Retrying Pirate Face…" : "Retry Pirate Face") : (shaOnlineLoading ? "Checking Pirate Face…" : insp.shaFind.openfaceHits.length > 0 ? "Also Search Pirate Face Online" : "Search Pirate Face Online")}</button>}
            </SubtlePanel>
          )}
          {(tor || mag) && (
            <SubtlePanel className="p-2.5 space-y-1 text-[11.5px]">
              <p dir={tor ? "auto" : undefined} className="font-semibold [overflow-wrap:anywhere]">{tor ? `${tor.name} · ${plural(tor.fileCount, "file", "files")} · ${torSize} · ${tor.isHybridV2 ? "Hybrid v1+v2" : "v1"}` : `${mag!.displayName ?? "Magnet URI"} · ${mag!.isHybridV2 ? "OpenFace Hybrid v1+v2" : "v1"}`} · Inspect Only</p>
              <InfohashLines v1={(tor ?? mag)!.infohashV1} v2={(tor ?? mag)!.infohashV2} />
              {tor ? (torPickles.length > 0 && <p className="text-[11px] text-warn [overflow-wrap:anywhere]" title={torPickles.join("\n")}>Caution: {plural(torPickles.length, "pickle file", "pickle files")} ({torPickles.slice(0, 3).join(", ")}{torPickles.length > 3 ? ` +${torPickles.length - 3} more` : ""})</p>) : <p className="text-[11px] text-sec">{mag!.note}</p>}
            </SubtlePanel>
          )}
          <div className="flex flex-wrap gap-1.5 pt-1">{SHARING_LINKS.map(([href, label]) => <OutsideLink key={href} href={href} label={label} />)}</div>
        </div>
      </Disclosure>
      <ConfirmModal open={p2pInfo !== null} title={p2pInfo?.title ?? ""} confirmLabel="Download via Confined P2P" onClose={() => setPendingP2p(null)} onConfirm={() => { if (pendingP2p?.kind === "pirateface") startPirateFaceDl(pendingP2p.pin, true); else if (pendingP2p) startDl(pendingP2p.selection, pendingP2p.includePatterns, true); setPendingP2p(null); }} body={p2pInfo && <p dir="ltr" className="text-[12.5px] text-sec [overflow-wrap:anywhere]">Downloading <strong>{p2pInfo.repoId} at {p2pInfo.rev}</strong>{p2pInfo.patterns.length > 0 ? ` (selected quant: ${p2pInfo.patterns.join(", ")})` : ""} from {p2pInfo.source} over BitTorrent exposes your IP address to public trackers and peers. {p2pInfo.note} Seeding stays OFF afterward unless you separately enable it.</p>} />
      <ConfirmModal open={pendingSeedId !== null && !seedBlocked} title="Share this model?" confirmLabel="Start Seeding" onClose={() => setPendingSeedId(null)} onConfirm={() => { if (pendingSeedId) startSeed(pendingSeedId); setPendingSeedId(null); }} body={<p className="text-[12.5px] text-sec [overflow-wrap:anywhere]">Cloak will share <strong>{status?.coordinator.installs?.[pendingSeedId ?? ""]?.repoId ?? pendingSeedId}</strong> read-only. Public BitTorrent peers and trackers can see your IP address. Uploads are capped at 1 MiB/s for up to 24 hours or 10 GiB. Click Stop or leave All modes to end sharing. Cloak waits up to three seconds for confirmation and warns you if it can’t confirm.</p>} />
    </>
  );
}

/** Approved Local Folders (RAG) manager, hosted inside Local -> Offline Packs -> Local Access. */
export function LocalFoldersSection({ platform, ragFolders, onRefreshRag, onAnnounce }: { platform: AppStateSnapshot["platform"]; ragFolders: RagFolderDto[]; onRefreshRag: () => Promise<RagFolderDto[]>; onAnnounce: (msg: string) => void }) {
  const [showManual, setShowManual] = useState(false), [manualPath, setManualPath] = useState(""), [ragSize, setRagSize] = useState<RagIndexSize | null>(null);
  const [query, setQuery] = useState(""), [hits, setHits] = useState<RagHitDto[] | null>(null), op = useKeyedAsync(), searchSeq = useSeqGuard();
  useEffect(() => { void cloakIpc.getRagIndexSize().then(setRagSize, (e) => op.setError(errText(e))); }, [ragFolders]);
  const addByPath = (raw: string) => { const t = raw.trim(); if (!t) return op.setError("Enter a valid folder path on this PC."); void op.run("add", async () => { const a = await cloakIpc.addRagFolder(t); await onRefreshRag(); setManualPath(""); setShowManual(false); onAnnounce(`Indexed ${a.name} (${plural(a.fileCount, "file", "files")}, ${plural(a.chunkCount, "passage", "passages")})`); }); };

  return (
    <>
      <SectionCard headingId="rag-heading" title="Local Folders" className="p-5 space-y-4" actions={<>
        <button type="button" onClick={() => { op.clearError(); setShowManual(true); }} className="cloak-btn-secondary">Enter path…</button>
        <button type="button" disabled={op.isBusy("add")} className="cloak-btn-primary inline-flex items-center gap-1.5" onClick={async () => { op.clearError(); if (!isTauriRuntime()) return setShowManual(true); try { const p = await pickFolderDialog(); if (p) addByPath(p); } catch (e) { op.setError(errText(e)); } }}><FolderPlus aria-hidden="true" className="h-3.5 w-3.5" />{op.isBusy("add") ? "Indexing…" : "Add folder…"}</button>
      </>}>
        <p className="text-[12.5px] text-sec">Indexes Markdown and plain-text notes, with their tags and links. Skips <code className="font-mono-cloak">.env</code> files, keys, <code className="font-mono-cloak">.git</code> and <code className="font-mono-cloak">.obsidian</code>. Your files never leave this PC.</p>
        <StatusNote error={op.error} className="text-[12.5px]" />
        <PaginatedList items={ragFolders} step={50} as="div" className="cloak-subtle divide-y divide-hairline"
          empty={<SubtlePanel className="p-4 text-[12.5px] text-sec">No folders yet. Click <strong>Add folder…</strong> so Local Chat can answer from your notes and cite the exact lines.</SubtlePanel>}
          renderItem={(f) => {
            const busy = op.isBusy(`re:${f.id}`), removing = op.isBusy(`rm:${f.id}`);
            return (
              <div key={f.id} className="p-3.5 space-y-2">
                <ItemRow className="items-start" primary={<span className="inline-flex items-center gap-2 text-[13.5px] font-semibold"><BookOpen aria-hidden="true" className="h-4 w-4 shrink-0 text-sec" />{f.name}</span>}
                  badge={f.watching ? <span className="text-[11.5px] font-medium text-ok">Watching</span> : undefined}
                  secondary={<span className="font-mono-cloak block truncate text-muted" title={f.path}>{f.path}</span>}
                  actions={<>
                    <RefreshButton busy={busy} disabled={removing} label="Reindex" busyLabel="Reindexing…" onClick={() => void op.run(`re:${f.id}`, async () => { const u = await cloakIpc.reindexRagFolder(f.id); await onRefreshRag(); onAnnounce(`Reindexed ${u.name} (${plural(u.chunkCount, "passage", "passages")})`); })} />
                    <button type="button" disabled={removing || busy} aria-label={`Remove ${f.name}`} className="cloak-btn-secondary inline-flex items-center gap-1" onClick={() => void op.run(`rm:${f.id}`, async () => { searchSeq.invalidate(); await cloakIpc.removeRagFolder(f.id); await onRefreshRag(); setHits(null); onAnnounce(`Removed ${f.name} from local index`); })}><Trash2 aria-hidden="true" className="h-3.5 w-3.5" />Remove</button>
                  </>} />
                <div className="flex flex-wrap items-center gap-3.5 text-[11.5px] tabular-nums text-sec"><span>{plural(f.fileCount, "file", "files")}</span><span>{plural(f.chunkCount, "passage", "passages")}</span><span className="inline-flex items-center gap-1"><Hash aria-hidden="true" className="h-3 w-3" />{plural(f.tagCount, "tag", "tags")}</span><span className="inline-flex items-center gap-1"><Link2 aria-hidden="true" className="h-3 w-3" />{plural(f.wikilinkCount, "link", "links")}</span>{f.lastIndexedAt && <span className="text-muted">Indexed {formatRelativeTime(f.lastIndexedAt)}</span>}</div>
              </div>
            );
          }} />
        {(ragFolders.length > 0 || (ragSize?.chunkCount ?? 0) > 0) && (
          <div className="flex flex-wrap items-center justify-between gap-2">
            <p className="text-[12px] tabular-nums text-sec">Index: {ragSize ? `${plural(ragSize.fileCount, "file", "files")} · ${plural(ragSize.chunkCount, "passage", "passages")} · ${formatBytes(ragSize.bytes)}` : "…"}</p>
            <button type="button" disabled={op.isBusy("clear") || !ragSize || ragSize.chunkCount === 0} className="cloak-btn-secondary inline-flex items-center gap-1" onClick={() => void op.run("clear", async () => { searchSeq.invalidate(); setRagSize(await cloakIpc.clearRagIndex()); await onRefreshRag(); setHits(null); onAnnounce("Cleared the folder index"); })}><Trash2 aria-hidden="true" className="h-3.5 w-3.5" />{op.isBusy("clear") ? "Clearing…" : "Clear Index"}</button>
          </div>
        )}
        <div className="space-y-3 border-t border-hairline pt-3">
          <form className="space-y-1.5" onSubmit={(e) => { e.preventDefault(); const q = query.trim(); if (!q) { searchSeq.invalidate(); return setHits(null); } void runSeq(op, "search", searchSeq, searchSeq.next(), () => cloakIpc.searchRag(q, 6), setHits); }}>
            <label htmlFor="rag-search-input" className="text-[12.5px] font-semibold block">Search notes</label>
            <div className="flex gap-2"><input id="rag-search-input" type="search" value={query} onChange={(e) => setQuery(e.target.value)} disabled={!ragFolders.length} placeholder={ragFolders.length ? "Search words, #tags or [[links]]…" : "Add a folder to search it…"} className="cloak-input min-w-0 flex-1" /><button type="submit" disabled={op.isBusy("search") || !ragFolders.length || !query.trim()} className="cloak-btn-secondary shrink-0 inline-flex items-center gap-1.5"><Search aria-hidden="true" className="h-3.5 w-3.5" />{op.isBusy("search") ? "Searching…" : "Search"}</button></div>
          </form>
          {hits !== null && (
            <div className="space-y-2">{!hits.length ? <p className="text-[12px] text-muted">No matches for &ldquo;{query}&rdquo;.</p> : hits.map((h, idx) => (
              <article key={`${h.folderId}-${h.relativePath}-${h.citation}-${idx}`} className="cloak-subtle p-3 space-y-1.5">
                <ItemRow className="" primary={<code className="font-mono-cloak text-[11.5px] font-semibold truncate text-ink" title={`${h.relativePath}#${h.citation}`}>{h.relativePath}#{h.citation}</code>}
                  badge={h.title ? <span className="text-[11.5px] text-sec">· {h.title}</span> : undefined}
                  actions={<span className="tabular-nums text-[11px] text-muted">Score {h.score.toFixed(2)}</span>} />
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
