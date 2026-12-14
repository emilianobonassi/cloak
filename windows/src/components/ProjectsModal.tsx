import { useEffect, useState } from "react";
import { Check, FolderKanban, FolderPlus, Plus, Trash2 } from "lucide-react";
import type { AppStateSnapshot, ProjectProfileDto, ProjectRoutePreference, RagFolderDto } from "../types/cloak";
import { formatInt } from "../lib/format";
import { useKeyedAsync } from "../lib/hooks";
import { cloakIpc, isTauriRuntime, pickFolderDialog, plural } from "../lib/ipc";
import { Modal, StatusPill } from "./Controls";
import { ConfirmActionBar, FormRow, ItemRow, PaginatedList, StatusNote } from "./primitives";

const ROUTES: Array<[ProjectRoutePreference, string]> = [["keepCurrent", "Keep current"], ["local", "Local AI"], ["near", "NEAR Private Cloud"], ["venice", "Venice"], ["tempo", "Boundless"], ["zkapi", "Anonymous Cloud"]];
const NOTES_LIMIT = 1500;
interface Draft { id: string | "new"; name: string; approvedFolders: string[]; privateTerms: string; route: ProjectRoutePreference; doorModelOverride: string; localNotes: string }

export function ProjectsModal({ open, state, ragFolders, onStateUpdated, onAnnounce, onClose }: {
  open: boolean; state: AppStateSnapshot; ragFolders: RagFolderDto[]; onStateUpdated: (next: AppStateSnapshot) => void; onAnnounce: (msg: string) => void; onClose: () => void;
}) {
  const [draft, setDraft] = useState<Draft | null>(null), [extraFolders, setExtraFolders] = useState<RagFolderDto[]>([]);
  const op = useKeyedAsync();
  const addingFolder = op.isBusy("folder"), saving = op.isBusy("state");
  useEffect(() => { if (!open) { setDraft(null); setExtraFolders([]); op.clearError(); } }, [open, op.clearError]);

  const allFolders = [...ragFolders, ...extraFolders.filter((e) => !ragFolders.some((r) => r.id === e.id))];
  const patch = (p: Partial<Draft>) => setDraft((d) => (d ? { ...d, ...p } : d));
  const openDraft = (p: ProjectProfileDto | null) => { op.clearError(); setDraft({ id: p?.id ?? "new", name: p?.name ?? "", approvedFolders: p ? [...p.approvedFolders] : [], privateTerms: p?.privateTerms ?? "", route: p?.route ?? "keepCurrent", doorModelOverride: p?.doorModelOverride ?? "", localNotes: p?.localNotes ?? "" }); };
  const runState = (fn: () => Promise<AppStateSnapshot>, after: (next: AppStateSnapshot) => void) => void op.run("state", async () => { const next = await fn(); onStateUpdated(next); after(next); });
  const handleAddFolder = () => {
    if (addingFolder || !isTauriRuntime()) return;
    void op.run("folder", async () => {
      const picked = await pickFolderDialog();
      if (!picked) return;
      const added = await cloakIpc.addRagFolder(picked);
      setExtraFolders((prev) => (prev.some((f) => f.id === added.id) ? prev : [...prev, added]));
      setDraft((d) => (d && !d.approvedFolders.includes(added.path) ? { ...d, approvedFolders: [...d.approvedFolders, added.path] } : d));
      onAnnounce(`Added folder "${added.name}"`);
    });
  };

  return (
    <Modal open={open} title="Projects" subtitle="Scope local folders, private words, and local notes by project." onClose={onClose} maxWidth="max-w-2xl" footer={!draft ? <div className="flex justify-end"><button type="button" onClick={onClose} className="cloak-btn-primary">Done</button></div> : undefined}>
      <div className="space-y-4">
        {draft ? (
          <form className="space-y-3.5" onSubmit={(e) => {
            e.preventDefault(); if (!draft.name.trim()) return op.setError("Enter a project name.");
            runState(() => cloakIpc.upsertProjectProfile({ id: draft.id === "new" ? null : draft.id, name: draft.name.trim(), approvedFolders: draft.approvedFolders, privateTerms: draft.privateTerms, route: draft.route, doorModelOverride: draft.doorModelOverride, localNotes: draft.localNotes.slice(0, NOTES_LIMIT) }), () => { setDraft(null); onAnnounce(`Saved project "${draft.name.trim()}"`); });
          }}>
            <FormRow label="Project name" htmlFor="project-name-input"><input id="project-name-input" type="text" data-autofocus value={draft.name} maxLength={80} placeholder="e.g. Client Audit" onChange={(e) => patch({ name: e.target.value })} className="cloak-input w-full" /></FormRow>
            <FormRow label="Folders" hint="Local AI searches only these folders while this project is active." actions={isTauriRuntime() ? <button type="button" disabled={op.busy} onClick={handleAddFolder} className="cloak-btn-secondary inline-flex items-center gap-1 py-0.5 px-2 text-[11px]"><FolderPlus aria-hidden="true" className="h-3 w-3" />{addingFolder ? "Adding…" : "Add Folder…"}</button> : undefined}>
              {!allFolders.length ? (
                <div className="flex flex-wrap items-center justify-between gap-2 rounded-[8px] border border-hairline bg-subtle px-3 py-2">
                  <p className="text-[12px] text-muted">No folders added yet.</p>
                  {isTauriRuntime() && <button type="button" disabled={op.busy} onClick={handleAddFolder} className="cloak-btn-secondary inline-flex items-center gap-1 text-[11.5px]"><FolderPlus aria-hidden="true" className="h-3.5 w-3.5" />{addingFolder ? "Adding…" : "Add Folder…"}</button>}
                </div>
              ) : (
                <div className="flex flex-wrap gap-1.5">{allFolders.map((f) => { const on = draft.approvedFolders.includes(f.path); return <button key={f.id} type="button" aria-pressed={on} title={f.name} onClick={() => patch({ approvedFolders: on ? draft.approvedFolders.filter((x) => x !== f.path) : [...draft.approvedFolders, f.path] })} className={`max-w-full truncate rounded-full px-3 py-1 text-[11.5px] font-medium cursor-pointer transition-colors ${on ? "bg-cta text-cta-text" : "bg-subtle border border-strong text-sec"}`}>{f.name}</button>; })}</div>
              )}
            </FormRow>
            <FormRow label="Extra private words" htmlFor="project-terms-input" hint="Added to Privacy Shield whenever this project is active."><textarea id="project-terms-input" rows={2} value={draft.privateTerms} onChange={(e) => patch({ privateTerms: e.target.value })} placeholder="Comma or newline separated names, codenames, or clients" className="cloak-input w-full resize-none" /></FormRow>
            <div className="grid gap-3 sm:grid-cols-2">
              <FormRow label="Preferred route" htmlFor="project-route-select"><select id="project-route-select" value={draft.route} onChange={(e) => patch({ route: e.target.value as ProjectRoutePreference })} className="cloak-input w-full">{ROUTES.map(([v, l]) => <option key={v} value={v}>{l}</option>)}</select></FormRow>
              <FormRow label="Custom model" htmlFor="project-model-input"><input id="project-model-input" type="text" value={draft.doorModelOverride} onChange={(e) => patch({ doorModelOverride: e.target.value })} placeholder="Optional custom model" className="cloak-input font-mono-cloak w-full" /></FormRow>
            </div>
            <FormRow label="Local notes" htmlFor="project-notes-input" hint="Stays strictly on this PC. Never sent to cloud providers." actions={<span className="tabular-nums text-[11px] text-muted">{formatInt(draft.localNotes.length)} / {formatInt(NOTES_LIMIT)}</span>}><textarea id="project-notes-input" rows={4} maxLength={NOTES_LIMIT} value={draft.localNotes} onChange={(e) => patch({ localNotes: e.target.value.slice(0, NOTES_LIMIT) })} placeholder="Context given to Local AI when this project is active" className="cloak-input w-full resize-none" /></FormRow>
            <StatusNote error={op.error} />
            <ConfirmActionBar cancelLabel="Back" confirmLabel="Save" busyLabel="Saving…" busy={saving} disabled={!draft.name.trim()} submitType="submit" onCancel={() => setDraft(null)} />
          </form>
        ) : (<>
          <div className="flex items-center justify-between gap-2"><p className="text-[12.5px] text-sec">Active project applies in Chat and as the default for Connected Apps.</p><button type="button" onClick={() => openDraft(null)} className="cloak-btn-primary inline-flex shrink-0 items-center gap-1.5"><Plus aria-hidden="true" className="h-3.5 w-3.5" />New Project</button></div>
          <div className="divide-y divide-hairline rounded-[8px] border border-hairline bg-subtle">
            <ItemRow
              className="px-3.5 py-2.5"
              primary={<span className="inline-flex items-center gap-2"><FolderKanban aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-muted" />All folders (Default)</span>}
              badge={state.activeProjectId === null ? <StatusPill tone="green">Active</StatusPill> : undefined}
              secondary="Global private words and all indexed local folders."
              actions={state.activeProjectId !== null ? <button type="button" disabled={saving} className="cloak-btn-secondary shrink-0" onClick={() => runState(() => cloakIpc.setActiveProjectProfile(null), () => onAnnounce("Active project: Global default"))}>Use</button> : undefined}
            />
            <PaginatedList items={state.projectProfiles} resetKey={open} as="div" className="divide-y divide-hairline" footerClassName="p-2" renderItem={(p) => {
              const active = state.activeProjectId === p.id, summary = [p.approvedFolders.length ? plural(p.approvedFolders.length, "folder", "folders") : "No folders", p.privateTerms && "Extra private words", p.localNotes && "Local notes", p.doorModelOverride && `Model: ${p.doorModelOverride}`].filter(Boolean).join(" · ");
              return (
                <ItemRow
                  key={p.id} className="px-3.5 py-2.5" primary={p.name} secondary={summary}
                  badge={active ? <StatusPill tone="green" icon={<Check aria-hidden="true" className="h-3 w-3" />}>Active</StatusPill> : undefined}
                  actions={<>
                    {!active && <button type="button" disabled={saving} className="cloak-btn-secondary" onClick={() => runState(() => cloakIpc.setActiveProjectProfile(p.id), (next) => onAnnounce(`Active project: ${next.projectProfiles.find((x) => x.id === p.id)?.name ?? "Project"}`))}>Use</button>}
                    <button type="button" disabled={saving} onClick={() => openDraft(p)} className="cloak-btn-secondary">Edit</button>
                    <button type="button" disabled={saving} aria-label={`Delete ${p.name}`} className="cloak-btn-secondary inline-flex items-center justify-center px-2" onClick={() => runState(() => cloakIpc.deleteProjectProfile(p.id), () => onAnnounce(`Removed project "${p.name}"`))}><Trash2 aria-hidden="true" className="h-3.5 w-3.5" /></button>
                  </>}
                />
              );
            }} />
          </div>
          <StatusNote error={op.error} />
        </>)}
      </div>
    </Modal>
  );
}
