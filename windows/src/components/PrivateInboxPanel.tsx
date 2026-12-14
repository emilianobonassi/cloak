import { useCallback, useEffect, useState } from "react";
import { Archive, BookOpen, Brain, ClipboardPaste, FilePlus2, Inbox, Plus, Trash2, UserCheck } from "lucide-react";
import { formatRelativeTime, type PrivateInboxItem, type PrivateInboxStatus, type RagFolderDto } from "../types/cloak";
import { cloakIpc, isTauriRuntime, pickLocalFile } from "../lib/ipc";
import { errText, formatInt } from "../lib/format";
import { useNotifiedAction } from "../lib/hooks";
import { humanizeSlug } from "../lib/uiHelpers";
import { SegmentedControl, StatusPill } from "./Controls";
import { ExpandableText, PaginatedList, SectionCard, StatusNote } from "./primitives";

type FilterValue = "all" | PrivateInboxStatus;
const INBOX_TEXT_EXTS = ["txt", "md", "markdown", "json", "yaml", "yml", "toml", "csv", "log", "xml", "html", "htm", "rst", "rs", "ts", "tsx", "js", "jsx", "py", "go", "swift", "c", "cpp", "h", "sh", "sql"];
const BINARY_FILE_RE = /\.(docx?|xlsx?|pptx?|png|jpe?g|gif|webp|bmp|ico|zip|tar|gz|7z|exe|dll|so|bin|mp3|mp4|wav|mov)$/i;
const PROMOTE_TARGETS = [
  { id: "ai_profile" as const, btn: "Stage in Profile", Icon: UserCheck, done: "staged in AI Profile Needs Review" },
  { id: "memory" as const, btn: "Add to Memory", Icon: Brain, done: "added to Local Memory" },
  { id: "library" as const, btn: "Save to Library", Icon: BookOpen, done: "saved in your Library folder" },
];
const PROMOTE_LABEL: Record<string, string> = { ai_profile: "AI Profile", memory: "Local Memory", library: "Library" };

export function PrivateInboxPanel({ folders, onPromoted, onAnnounce }: { folders: RagFolderDto[]; onPromoted?: () => void; onAnnounce: (msg: string) => void }) {
  const [items, setItems] = useState<PrivateInboxItem[]>([]), [filter, setFilter] = useState<FilterValue>("inbox");
  const [titleDraft, setTitleDraft] = useState(""), [contentDraft, setContentDraft] = useState("");
  const act = useNotifiedAction(onAnnounce);
  const load = useCallback(async () => { try { setItems(await cloakIpc.listPrivateInbox()); } catch (err) { act.setError(errText(err)); } }, [act.setError]);
  useEffect(() => { void load(); }, [load]);

  const visible = items.filter((i) => filter === "all" || i.status === filter);

  return (
    <div className="space-y-4">
      <SectionCard headingId="private-inbox-capture-heading" title="Capture locally to Private Inbox" className="p-5 space-y-3"
        subtitle="Stored privately on this PC. Secret files and keys are blocked automatically. Supports plain-text files (.txt, .md, .json, .csv, code)."
        actions={<>
          <button type="button" className="cloak-btn-secondary inline-flex items-center gap-1.5" disabled={act.busy} onClick={() => void act.run(async () => { const text = await navigator.clipboard.readText(); if (!text.trim()) throw new Error("Clipboard has no text to capture."); await cloakIpc.addPrivateInboxItem(null, text, "clipboard", "Clipboard"); await load(); return "Captured clipboard snippet into Private Inbox."; })}><ClipboardPaste aria-hidden="true" className="h-3.5 w-3.5" />Paste clipboard</button>
          <button type="button" className="cloak-btn-secondary inline-flex items-center gap-1.5" disabled={act.busy} onClick={() => void act.run(async () => { const chosen = isTauriRuntime() ? await pickLocalFile("Capture plain-text file into Private Inbox", INBOX_TEXT_EXTS) : "meeting-notes.md"; if (!chosen) return; if (BINARY_FILE_RE.test(chosen)) throw new Error("Private Inbox supports plain-text files only. Copy or extract text from Office documents, images, or binaries instead."); await cloakIpc.addPrivateInboxFile(chosen); await load(); return `Captured ${chosen.split(/[\\/]/).pop()} locally.`; })}><FilePlus2 aria-hidden="true" className="h-3.5 w-3.5" />Add text file…</button>
        </>}>
        <div className="space-y-2">
          <input type="text" maxLength={200} value={titleDraft} onChange={(e) => setTitleDraft(e.target.value)} placeholder="Optional title" aria-label="Private Inbox note title" className="cloak-input w-full" />
          <textarea dir="auto" rows={3} maxLength={64000} value={contentDraft} onChange={(e) => setContentDraft(e.target.value)} placeholder="Jot down a thought, excerpt, or research snippet to triage later…" aria-label="Private Inbox note content" className="cloak-input w-full resize-y" />
          <div className="flex flex-wrap items-center justify-between gap-2">
            <span className="text-[11.5px] text-muted">Promote captured items to your AI Profile, Local Memory, or Library folders. <span className="tabular-nums">({formatInt(contentDraft.length)} / 64,000)</span></span>
            <button type="button" className="cloak-btn-primary inline-flex items-center gap-1.5" disabled={act.busy || !contentDraft.trim()} onClick={() => contentDraft.trim() && void act.run(async () => { await cloakIpc.addPrivateInboxItem(titleDraft.trim() || null, contentDraft, "note", null); setTitleDraft(""); setContentDraft(""); await load(); return "Saved note locally to Private Inbox."; })}><Plus aria-hidden="true" className="h-3.5 w-3.5" />Save to Inbox</button>
          </div>
        </div>
        <StatusNote notice={act.notice} error={act.error} />
      </SectionCard>

      <SectionCard headingId="private-inbox-items-heading" title={`Captured items (${formatInt(visible.length)})`} icon={<Inbox aria-hidden="true" className="h-4 w-4 text-sec" />} className="p-5 space-y-3.5"
        actions={<SegmentedControl ariaLabel="Filter Private Inbox status" value={filter} onChange={setFilter} options={[{ value: "inbox", label: "Inbox" }, { value: "triaged", label: "Triaged" }, { value: "archived", label: "Archived" }, { value: "all", label: "All" }]} />}>
        <PaginatedList items={visible} resetKey={filter} className="space-y-2.5" empty={<p className="py-4 text-center text-[12.5px] text-muted">No items in this view yet.</p>} renderItem={(item) => (
          <li key={item.id} className="rounded-[9px] bg-subtle border border-hairline p-3.5 space-y-2">
            <div className="flex flex-wrap items-start justify-between gap-2">
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-2">
                  <span dir="auto" className="text-[13px] font-semibold [overflow-wrap:anywhere]">{item.title}</span>
                  <span className="text-[11px] font-medium text-muted">{humanizeSlug(item.status)}</span>
                  {(item.content.match(/\uFFFD/g)?.length ?? 0) > 2 && <StatusPill tone="amber">Unreadable text</StatusPill>}
                  {item.promotedTo.length > 0 && <span className="text-[11px] font-medium text-ok">→ {item.promotedTo.map((t) => humanizeSlug(t, PROMOTE_LABEL)).join(", ")}</span>}
                </div>
                <ExpandableText text={item.content} threshold={220} className="mt-1 whitespace-pre-wrap [overflow-wrap:anywhere] text-[12.5px] text-sec" />
              </div>
              <span className="shrink-0 text-[11px] text-muted">{formatRelativeTime(item.createdAt)}</span>
            </div>
            <div className="flex flex-wrap items-center gap-1.5 pt-1">
              {PROMOTE_TARGETS.map(({ id, btn, Icon, done }) => (
                <button key={id} type="button" className="cloak-btn-secondary inline-flex items-center gap-1 text-[11.5px]" disabled={act.busy || (id === "library" && !folders.length)} title={id === "library" ? (!folders.length ? "Add an approved Library folder first" : "Save as Markdown file in Library") : undefined}
                  onClick={() => void act.run(async () => { await cloakIpc.promoteInboxItem(item.id, id, undefined, folders[0]?.id ?? null); await load(); onPromoted?.(); return `Item ${done}.`; })}><Icon aria-hidden="true" className="h-3 w-3" />{btn}</button>
              ))}
              {item.status !== "archived" && <button type="button" className="cloak-btn-secondary inline-flex items-center gap-1 text-[11.5px] ml-auto" disabled={act.busy} onClick={() => void act.run(async () => { await cloakIpc.setPrivateInboxStatus(item.id, "archived"); await load(); })}><Archive aria-hidden="true" className="h-3 w-3" />Archive</button>}
              <button type="button" className="cloak-btn-secondary inline-flex items-center gap-1 text-[11.5px]" aria-label={`Delete ${item.title}`} disabled={act.busy} onClick={() => void act.run(async () => { await cloakIpc.deletePrivateInboxItem(item.id); await load(); })}><Trash2 aria-hidden="true" className="h-3 w-3" />Delete</button>
            </div>
          </li>
        )} />
      </SectionCard>
    </div>
  );
}
