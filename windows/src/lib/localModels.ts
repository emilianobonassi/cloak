import { useEffect, useRef, useState } from "react";
import type { GgufCatalogSnapshotDto, GgufModelStatusDto, ManagedLlamaStatusDto, ModelDownloadProgressEvent } from "../types/cloak";
import { cloakIpc } from "./ipc";
import { useTauriEvent } from "./hooks";

const ACTIVE_PHASES = new Set(["downloading", "verifying"]);
const TERMINAL_PHASES = new Set(["complete", "failed", "cancelled", "paused"]);

export const isGgufRunnable = (m: Pick<GgufModelStatusDto, "filename">): boolean => m.filename.toLowerCase().endsWith(".gguf");
export const isFeatured32GbModel = (m: Pick<GgufModelStatusDto, "id">): boolean => m.id === "qwen4-35b-a3b-ud-q3";

function syncActiveDownloadsFromCatalog(prev: Record<string, ModelDownloadProgressEvent>, catalog: GgufCatalogSnapshotDto) {
  const activeIds = new Set(catalog.activeDownloads ?? []), next: Record<string, ModelDownloadProgressEvent> = {};
  for (const [id, ev] of Object.entries(prev)) {
    if (ACTIVE_PHASES.has(ev.phase) && (catalog.activeDownloads === undefined || activeIds.has(id))) next[id] = ev;
  }
  for (const id of activeIds) {
    if (next[id]) continue;
    const model = catalog.models.find((m) => m.id === id), adapter = !model ? catalog.models.find((m) => m.unfiltered?.id === id)?.unfiltered : undefined;
    const downloadedBytes = model?.downloadedBytes ?? adapter?.downloadedBytes ?? 0, totalBytes = Math.max(1, model?.totalBytes ?? adapter?.totalBytes ?? 1);
    next[id] = { modelId: id, fileName: model?.filename ?? "", downloadedBytes, totalBytes, percent: Math.min(100, (downloadedBytes / totalBytes) * 100), phase: "downloading", message: "" };
  }
  return next;
}

/** Shared live GGUF download progress tracker across Local Models, Chat onboarding, and Tray Panel. */
export function useModelDownloads(catalog: GgufCatalogSnapshotDto | null, onTerminal?: (ev: ModelDownloadProgressEvent) => void, onSubscribed?: () => void) {
  const [downloads, setDownloads] = useState<Record<string, ModelDownloadProgressEvent>>({}), onTerminalRef = useRef(onTerminal);
  onTerminalRef.current = onTerminal;
  useEffect(() => { if (catalog) setDownloads((prev) => syncActiveDownloadsFromCatalog(prev, catalog)); }, [catalog]);
  useTauriEvent(cloakIpc.onModelDownloadProgress, (ev) => {
    setDownloads((prev) => {
      if (ACTIVE_PHASES.has(ev.phase)) return { ...prev, [ev.modelId]: ev };
      if (!(ev.modelId in prev)) return prev;
      const next = { ...prev }; delete next[ev.modelId]; return next;
    });
    if (TERMINAL_PHASES.has(ev.phase)) onTerminalRef.current?.(ev);
  }, onSubscribed);
  return { downloads, setDownloads };
}

export async function startManagedLlamaChecked(modelId: string): Promise<{ status: ManagedLlamaStatusDto | null; error: unknown | null }> {
  try { return { status: await cloakIpc.startManagedLlama(modelId), error: null }; }
  catch (error) { return { status: await cloakIpc.getManagedLlamaStatus().catch(() => null), error }; }
}

let startingAnswer: Promise<unknown> | null = null;
export async function startAnswerModel(): Promise<void> {
  const [managed, catalog, state] = await Promise.all([cloakIpc.getManagedLlamaStatus(), cloakIpc.listGgufCatalog(), cloakIpc.getAppState()]);
  if (state.localServerUrl !== null || managed.running) return;
  const installed = catalog.models.filter((m) => m.installed), model = installed.find((m) => m.name === state.defaultModel) ?? installed[0];
  if (model) await (startingAnswer ??= cloakIpc.startManagedLlama(model.id).finally(() => { startingAnswer = null; }));
}
