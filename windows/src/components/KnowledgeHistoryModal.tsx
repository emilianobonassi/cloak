import { useCallback, useEffect, useState } from "react";
import { Camera, History, RotateCcw } from "lucide-react";
import type { KnowledgeSnapshotKind, KnowledgeSnapshotMeta } from "../types/cloak";
import { cloakIpc } from "../lib/ipc";
import { errText, formatBytes, formatDateTime } from "../lib/format";
import { useNotifiedAction } from "../lib/hooks";
import { humanizeSlug } from "../lib/uiHelpers";
import { Modal } from "./Controls";
import { ItemRow, PaginatedList, StatusNote } from "./primitives";

const SCOPES: Array<[KnowledgeSnapshotKind, string]> = [["combined", "Combined (Profile + Memory)"], ["profile", "AI Profile"], ["memory", "Local Memory"], ["inbox", "Private Inbox"], ["projects", "Projects"]];
const SCOPE_LABEL: Record<string, string> = { combined: "Profile & Memory", profile: "AI Profile", memory: "Local Memory", inbox: "Private Inbox", projects: "Projects" };

export function KnowledgeHistoryModal({ open, onClose, onRestored }: { open: boolean; onClose: () => void; onRestored?: () => void }) {
  const [snapshots, setSnapshots] = useState<KnowledgeSnapshotMeta[]>([]), [label, setLabel] = useState(""), [kind, setKind] = useState<KnowledgeSnapshotKind>("combined");
  const act = useNotifiedAction();
  const load = useCallback(async () => { try { setSnapshots(await cloakIpc.listKnowledgeSnapshots()); } catch (err) { act.setError(errText(err)); } }, [act.setError]);
  useEffect(() => { if (open) { act.clearNotice(); act.clearError(); void load(); } }, [open, load, act.clearNotice, act.clearError]);

  return (
    <Modal open={open} title="Knowledge Version History" subtitle="Local backups on this PC (up to 50). Every restore is reversible." onClose={onClose} maxWidth="max-w-xl">
      <div className="space-y-4">
        <div className="flex flex-wrap items-center gap-2">
          <select aria-label="Snapshot scope" value={kind} onChange={(e) => setKind(e.target.value as KnowledgeSnapshotKind)} className="cloak-input">{SCOPES.map(([v, text]) => <option key={v} value={v}>{text}</option>)}</select>
          <input type="text" value={label} onChange={(e) => setLabel(e.target.value)} placeholder="Snapshot label (optional)" aria-label="Snapshot label" className="cloak-input min-w-[160px] flex-1" />
          <button type="button" className="cloak-btn-primary inline-flex items-center gap-1.5" disabled={act.busy} onClick={() => void act.run(async () => { const c = await cloakIpc.captureKnowledgeSnapshot(kind, label.trim() || null); setLabel(""); await load(); return `Captured snapshot "${c.label}" (${c.sha256.slice(0, 10)}…).`; })}><Camera aria-hidden="true" className="h-3.5 w-3.5" />Capture</button>
        </div>
        <StatusNote notice={act.notice} error={act.error} />
        <PaginatedList items={snapshots} className="max-h-72 space-y-2 overflow-y-auto overscroll-contain pr-0.5" empty={<div className="flex flex-col items-center gap-1.5 py-6 text-center text-muted"><History aria-hidden="true" className="h-5 w-5" /><p className="text-[12.5px]">No snapshots yet. Edits to your AI Profile or Inbox capture automatically.</p></div>} renderItem={(snap) => (
          <li key={snap.id}>
            <ItemRow
              className="cloak-subtle p-3"
              primary={snap.label}
              badge={<span className="text-[11.5px] text-muted">{humanizeSlug(snap.kind, SCOPE_LABEL)}</span>}
              secondary={<span className="font-mono-cloak text-[11px] tabular-nums text-muted">{formatDateTime(snap.createdAt)} · {formatBytes(snap.byteLen)} · {snap.sha256.slice(0, 12)}…</span>}
              actions={
                <button type="button" className="cloak-btn-secondary inline-flex shrink-0 items-center gap-1 text-[11.5px]" disabled={act.busy} onClick={() => void act.run(async () => { await cloakIpc.rollbackKnowledgeSnapshot(snap.id); await load(); onRestored?.(); return `Rolled back "${snap.label}". A pre-rollback backup was saved automatically.`; })}>
                  <RotateCcw aria-hidden="true" className="h-3 w-3" />Restore
                </button>
              }
            />
          </li>
        )} />
      </div>
    </Modal>
  );
}
