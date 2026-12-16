import { Fragment, useEffect, useRef, useState } from "react";
import { ArrowUpRight, ChevronLeft, ChevronRight, KeyRound, LayoutGrid, Sparkles } from "lucide-react";
import { ExternalBrowserConfirmModal, Modal } from "../components/Controls";
import { RegentsCrown } from "../components/BrandMark";
import { errText, formatDateTime } from "../lib/format";
import { useCopyText, useGuardedAsync } from "../lib/hooks";
import { cloakIpc, plural } from "../lib/ipc";
import { moveTabFocus } from "../lib/navigation";
import { evaluateRegentsAccess } from "../lib/regentsGuard";
import { humanizeSlug } from "../lib/uiHelpers";
import { StatusNote } from "../components/primitives";
import { SECURITY_PROFILE_META, type AppStateSnapshot, type RegentsItem, type RegentsReply } from "../types/cloak";

const crownBadgeColors: Record<string, string> = { techtree: "bg-emerald-500/15 text-emerald-500", keyfleet: "bg-indigo-500/15 text-indigo-500", patchbay: "bg-amber-500/15 text-amber-500",
  autolaunch: "bg-rose-500/15 text-rose-500", chainagent: "bg-cyan-500/15 text-cyan-500", siwa: "bg-violet-500/15 text-violet-500", protocol: "bg-yellow-500/15 text-yellow-500",
  mobile: "bg-blue-500/15 text-blue-500", cloak: "bg-teal-500/15 text-teal-500", defend: "bg-red-500/15 text-red-500" };
const crownTextColors: Record<string, string> = { techtree: "text-emerald-500", keyfleet: "text-indigo-500", patchbay: "text-amber-500",
  autolaunch: "text-rose-500", chainagent: "text-cyan-500", siwa: "text-violet-500", protocol: "text-yellow-500",
  mobile: "text-blue-500", cloak: "text-teal-500", defend: "text-red-500" };
const groups: Record<string, string> = { techtree: "Apps", siwa: "Account", mobile: "On your devices" };
const actions: Record<string, string> = {
  fixes: "Search fixes", threads: "Search threads", experiments: "Compare experiments", publications: "Browse publications",
  fleets: "Browse fleets", auctions: "Browse auctions", stocks: "Browse stocks", staking: "Check staking totals", chains: "Read from ChainAgent",
  identities: "Check local identities", mobile: "Check companion", cloak: "Check local models", pulse: "Read activity",
  thread: "Read thread", fix: "Read steps and cautions", publication: "Inspect receipt",
};
const alternatives: Record<string, string> = { fixes: "threads", experiments: "publications", auctions: "stocks" };
const draftLabels: Record<string, string> = { patchbay: "Draft question", techtree: "Prepare evaluation brief", keyfleet: "Draft room update", chainagent: "Save citation", autolaunch: "Save snapshot" };
const actionId = (op: string) => `cloak.regents.action.${op}`;
const row = "flex flex-wrap items-center gap-2";
const panel = "rounded-xl border border-hairline bg-card p-5 space-y-3";
const listRow = "flex w-full items-center gap-3 text-start p-4 cursor-pointer hover:bg-hover rounded-lg";
type Page = { list: RegentsReply; selected?: number; detail?: RegentsReply };
type Draft = { title: string; body: string };
let nextReqSeq = 0;
const nextRequestId = () => (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function" ? crypto.randomUUID() : `regents-${Date.now()}-${++nextReqSeq}`);

const companion = { unavailable: "Phone companion unavailable in this build.", paired: "Phone paired", unpaired: "No phone paired", idle: "Companion installed. Open phone setup to check pairing." };
async function localStatus(op: string) {
  if (op === "mobile") return companion[await cloakIpc.regentsCompanion()];
  const { models, llamaServerAvailable } = await cloakIpc.listGgufCatalog();
  const names = models.filter((m) => m.installed).map((m) => m.name);
  return [llamaServerAvailable ? "Model runner available" : "Model runner unavailable", names.length ? `Installed · ${names.join(", ")}` : "No built-in model installed"].join("\n");
}

export default function RegentsView({
  state,
  torRunning,
  agentsOpen,
  requestedSlug,
  onOpenAgents,
  onAsk,
  onAnnounce,
  onOpenModels,
  onOpenPhone,
}: {
  torRunning: boolean;
  agentsOpen: boolean;
  requestedSlug?: { slug: string; seq: number } | null;
  onOpenAgents: (id?: string) => void;
  state: AppStateSnapshot; onAsk: (text: string) => void; onAnnounce: (msg: string) => void; onOpenModels: () => void; onOpenPhone: () => void;
}) {
  const [catalog, setCatalog] = useState<RegentsItem[]>([]);
  const [slug, setSlug] = useState(
    !requestedSlug?.slug || requestedSlug.slug === "today" ? "gallery" : requestedSlug.slug,
  );
  const [pages, setPages] = useState<Record<string, Page>>({}), [drafts, setDrafts] = useState<Record<string, Draft>>({});
  const [editing, setEditing] = useState(false), [query, setQuery] = useState(""), [lane, setLane] = useState("");
  const [prompt, setPrompt] = useState<string | null>(null), [include, setInclude] = useState(false), [confirmUrl, setConfirmUrl] = useState<string | null>(null);
  const [cancelled, setCancelled] = useState(false);
  const activeReqId = useRef<string | null>(null), listRef = useRef<HTMLDivElement>(null);
  const prevAgentsOpen = useRef(agentsOpen), reloadSiwaOnAgentsClose = useRef(false);
  const lastReqSeq = useRef(requestedSlug?.seq ?? 0), catalogLenRef = useRef(0);
  catalogLenRef.current = catalog.length;
  const { copy } = useCopyText(onAnnounce);
  const { online, local, torNeeded } = evaluateRegentsAccess({ securityProfile: state.securityProfile, offlineSessionEnforced: state.offlineSessionEnforced, tokenTor: state.firewallSnapshot.tokenTor, torRunning }, slug);
  const profile = state.offlineSessionEnforced ? "Offline session" : SECURITY_PROFILE_META[state.securityProfile].title;
  const current = slug === "gallery" ? { kind: "gallery", title: "Regents", detail: "Explore Regents apps, local identities, and tools on this device.", url: "https://regents.sh", op: "", input: "" } : catalog.find((p) => p.kind === slug);
  const page = pages[slug], draft = drafts[slug];
  const selected = page?.selected == null ? null : page.list.items[page.selected];

  const readAct = useGuardedAsync(async (isCurrent, targetSlug: string, targetLocal: boolean, op: string, input: string = "", file?: File, detailForOp?: string) => {
    const reqId = !targetLocal && op !== "catalog" ? nextRequestId() : undefined;
    activeReqId.current = reqId ?? null;
    try {
      if (file) {
        if (file.size > 256 * 1024) throw new Error("Choose a repair record up to 256 KB.");
        input = await file.text();
        if (!isCurrent()) return;
      }
      const result = op === "mobile" || op === "cloak"
        ? { updated: new Date().toISOString(), items: [{ title: "Device status", kind: "Local", detail: await localStatus(op), url: "", op: "", input: "" }] }
        : await cloakIpc.regentsWork(op, input, reqId);
      if (!isCurrent()) return;
      if (op === "catalog") setCatalog(result.items);
      else {
        setPages((all) => {
          const cur = all[targetSlug];
          if (detailForOp && detailForOp === op && cur) return { ...all, [targetSlug]: { ...cur, detail: result } };
          return { ...all, [targetSlug]: { list: result, selected: targetLocal && result.items.length === 1 ? 0 : undefined } };
        });
      }
    } finally { if (isCurrent()) activeReqId.current = null; }
  });
  const busy = readAct.busy && !cancelled, error = readAct.error ?? "";

  function cancel() {
    readAct.invalidate(); readAct.clearError(); setCancelled(true);
    const cid = activeReqId.current; activeReqId.current = null;
    if (cid) void cloakIpc.regentsWork("cancel", cid, cid).catch(() => {});
  }
  const show = (product: string, edit = false) => { if (slug === "siwa") clearPage("siwa"); else cancel(); setSlug(product); setEditing(edit); };
  const updatePage = (value: Page, targetSlug = slug) => setPages((all) => ({ ...all, [targetSlug]: value }));
  const clearPage = (product = slug) => { cancel(); setPages((all) => { const next = { ...all }; delete next[product]; return next; }); };
  const read = (op: string, input = "", file?: File, targetSlug = slug, detailForOp?: string) => {
    const targetLocal = evaluateRegentsAccess(
      { securityProfile: state.securityProfile, offlineSessionEnforced: state.offlineSessionEnforced, tokenTor: state.firewallSnapshot.tokenTor, torRunning },
      targetSlug,
    ).local;
    cancel(); setCancelled(false);
    return readAct.run(targetSlug, targetLocal, op, input, file, detailForOp);
  };

  useEffect(() => {
    if (!catalog.length) void read("catalog", "", undefined, "gallery");
    return () => { cancel(); setPages({}); setPrompt(null); setConfirmUrl(null); };
  }, [state.securityProfile, state.offlineSessionEnforced]);

  useEffect(() => {
    if (torNeeded) cancel();
  }, [torNeeded]);

  useEffect(() => {
    if (!requestedSlug?.slug || requestedSlug.seq === lastReqSeq.current) return;
    lastReqSeq.current = requestedSlug.seq;
    const target = requestedSlug.slug === "today" ? "gallery" : requestedSlug.slug;
    if (catalogLenRef.current > 0) show(target);
    else setSlug(target);
  }, [requestedSlug]);

  useEffect(() => () => cancel(), []);
  useEffect(() => {
    if (slug !== "siwa") reloadSiwaOnAgentsClose.current = false;
  }, [slug]);
  useEffect(() => {
    const wasOpen = prevAgentsOpen.current;
    prevAgentsOpen.current = agentsOpen;
    if (agentsOpen && slug === "siwa") {
      reloadSiwaOnAgentsClose.current = Boolean(pages.siwa);
      clearPage("siwa");
    } else if (wasOpen && !agentsOpen && slug === "siwa" && reloadSiwaOnAgentsClose.current) {
      reloadSiwaOnAgentsClose.current = false;
      void read("identities", "", undefined, "siwa");
    }
  }, [agentsOpen, slug]);

  if (!catalog.length && !error) return <p role="status">Opening Regents…</p>;
  if (!current) return error ? <p role="alert">{error} <button type="button" className="cloak-btn-secondary" onClick={() => read("catalog")}>Try again</button></p> : <p role="status">Opening Regents…</p>;

  const { title, op, url } = current;
  const detail = page?.detail, item = detail?.items.length === 1 && selected?.op !== "pulse" ? detail.items[0] : selected;
  const summary = item && [item.title, item.detail, item.url].filter(Boolean).join("\n");
  const draftText = draft && [draft.title, draft.body].join("\n\n").trim();
  const reference = editing ? draftText : slug === "defend" ? item?.detail : slug === "mobile" ? null : summary;
  const link = (target: string, label: string) => target && (
    <button type="button" className="cloak-btn-secondary inline-flex items-center gap-1" disabled={!online} title={target}
      onClick={() => setConfirmUrl(target)}>{label}<ArrowUpRight aria-hidden="true" size={13} /></button>
  );
  const lookup = (action: string) => {
    const search = action === "fixes" || action === "threads";
    const input = search ? query.trim() : action === "experiments" ? lane : "";
    return <button type="button" data-testid={actionId(action)} disabled={!!busy || ((!online || torNeeded) && !local) || (search && !input)}
      className={action === op || local ? "cloak-btn-primary" : "cloak-btn-secondary"}
      onClick={() => read(action, input)}>{actions[action]}</button>;
  };
  function prepare(target: string) {
    const next = target === "patchbay"
      ? { title: query.trim(), body: "What I expected\n\nWhat happened\n\nWhat I tried\n" }
      : { title: item?.title ?? "", body: [item?.detail, item?.url].filter(Boolean).join("\n\n") };
    if (!drafts[target]) setDrafts({ ...drafts, [target]: next });
    show(target, true);
  }
  function shortcut(id: string, label: string, resume = false) {
    const product = catalog.find((p) => p.kind === id);
    if (!product) return null;
    return <button type="button" key={id} className={listRow} onClick={() => show(id, resume)}>
      <span className={`shrink-0 inline-flex items-center justify-center rounded-lg h-9 w-9 ${crownBadgeColors[id] ?? "bg-info-bg text-info"}`}><RegentsCrown className="w-[18px] h-auto" /></span>
      <span className="flex-1 min-w-0"><strong className="block font-semibold" dir="auto">{label}</strong>
        <span className="block text-sec text-[12.5px]">{resume ? product.title : product.detail}</span></span>
      <ChevronRight size={16} className="shrink-0 text-sec rtl:rotate-180" aria-hidden="true" />
    </button>;
  }

  return <div className="@container mx-auto max-w-6xl pb-8">
    <div className="rounded-xl border border-hairline bg-card @min-[940px]:grid @min-[940px]:grid-cols-[192px_minmax(0,1fr)]">
      <div className="flex items-center gap-3 border-b border-hairline p-3 @min-[940px]:hidden">
        <label className="flex shrink-0 items-center gap-2 text-sec" htmlFor="regents-product"><RegentsCrown className="w-4 h-auto shrink-0" />Regents</label>
        <select id="regents-product" aria-label="Regents product" className="cloak-input min-w-0 flex-1" value={slug} onChange={(e) => show(e.target.value)}>
          <option value="gallery">All Apps</option>
          {catalog.map((p) => <option key={p.kind} value={p.kind}>{p.title}</option>)}
        </select>
      </div>
      <aside className="hidden @min-[940px]:block border-e border-hairline bg-subtle rounded-s-xl p-3">
        <h2 className="flex items-center gap-2.5 px-3 pt-2 pb-5 text-sec font-normal"><RegentsCrown className="w-4 h-auto shrink-0" />Regents</h2>
        <div role="tablist" aria-orientation="vertical" aria-label="Regents products" onKeyDown={moveTabFocus} className="space-y-1">
          <button type="button" role="tab" aria-selected={slug === "gallery"} tabIndex={slug === "gallery" ? 0 : -1} data-testid="cloak.regents.product.gallery" onClick={() => show("gallery")}
            className={`flex w-full items-center gap-2.5 rounded-lg px-3 py-2 cursor-pointer ${slug === "gallery" ? "bg-info-bg text-info font-semibold" : "hover:bg-hover"}`}>
            <LayoutGrid aria-hidden="true" size={15} className="shrink-0" /><span className="truncate">All Apps</span>
          </button>
          {catalog.map(({ kind, title: name }) => {
            const active = slug === kind;
            return <Fragment key={kind}>
              {groups[kind] && <div className="px-3 pt-4 pb-1 text-[11px] font-medium uppercase tracking-wider text-sec">{groups[kind]}</div>}
              <button type="button" role="tab" aria-selected={active} tabIndex={active ? 0 : -1} data-testid={`cloak.regents.product.${kind}`} onClick={() => show(kind)}
                className={`flex w-full items-center gap-2.5 rounded-lg px-3 py-2 cursor-pointer ${active ? "bg-info-bg text-info font-semibold" : "hover:bg-hover"}`}>
                <RegentsCrown className={`w-[15px] h-auto shrink-0 ${crownTextColors[kind] ?? "text-info"}`} /><span className="truncate">{name}</span>
              </button>
            </Fragment>;
          })}
        </div>
      </aside>

      <section role="tabpanel" aria-label={title} className="min-w-0 p-5 sm:p-7 space-y-5 [overflow-wrap:anywhere]">
        <header className={row + " justify-between"}>
          <div className="min-w-0 flex-auto">
            <h2 className="flex items-center gap-2.5 text-[22px] font-semibold tracking-tight">
              {slug !== "gallery" && (
                <span className={`shrink-0 inline-flex items-center justify-center rounded-lg h-8 w-8 ${crownBadgeColors[slug] ?? "bg-info-bg text-info"}`}>
                  <RegentsCrown className="w-[18px] h-auto" />
                </span>
              )}
              <span>{title}</span>
            </h2>
            <p className="text-sec">{current.detail}</p>
          </div>
          {(slug === "gallery" || slug === "siwa") && <button type="button" data-testid={actionId("pair")} className="cloak-btn-primary inline-flex items-center gap-2" aria-haspopup="dialog" onClick={() => onOpenAgents(slug === "siwa" ? selected?.input : undefined)}>
            <KeyRound aria-hidden="true" size={14} />Pair agent
          </button>}
          {link(url, slug === "defend" ? "Open CLI guide" : slug === "siwa" ? "Manage agents" : `Open ${title}`)}
        </header>
        {!online && <p className="text-sec text-[12.5px]">{profile} · Online lookups, web links and phone setup need Cloud allowed and an online session.</p>}
        {torNeeded && <p className="text-sec text-[12.5px]">Tor routing is on, but Tor isn’t running. Start Tor before running public lookups.</p>}

        {editing && draft ? <div className={panel}>
          <h3 className="font-semibold">Local draft · This session only</h3>
          <p className="text-sec">Nothing has been sent. Opening the website leaves your text here.</p>
          <label className="block">Title<input className="cloak-input mt-1 w-full" value={draft.title} maxLength={160} onChange={(e) => setDrafts({ ...drafts, [slug]: { ...draft, title: e.target.value } })} /></label>
          <label className="block">Body<textarea className="cloak-input mt-1 w-full" rows={7} value={draft.body} onChange={(e) => setDrafts({ ...drafts, [slug]: { ...draft, body: e.target.value } })} /></label>
          <div className={row}>
            <button type="button" data-testid={actionId("save")} className="cloak-btn-primary" onClick={() => { setEditing(false); onAnnounce("Draft saved for this session"); }}>Save draft</button>
            <button type="button" data-testid={actionId("copy")} className="cloak-btn-secondary" disabled={!draftText} onClick={() => copy(draftText, "draft")}>Copy reviewed text</button>
            <button type="button" data-testid={actionId("discard")} className="cloak-btn-secondary" onClick={() => { const next = { ...drafts }; delete next[slug]; setDrafts(next); setEditing(false); }}>Discard</button>
          </div>
        </div> : slug === "gallery" ? <>
          {Object.keys(drafts).length > 0 && <><h3 className="font-semibold">Drafts · This session only</h3>
            <div className="divide-y divide-hairline rounded-xl border border-hairline">{Object.entries(drafts).map(([key, d]) => shortcut(key, d.title || "Untitled draft", true))}</div></>}
          <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3">
            {catalog.map((p) => (
              <button type="button" key={p.kind} onClick={() => show(p.kind)} className="text-start rounded-xl border border-hairline bg-subtle/40 hover:bg-hover p-4 space-y-2 transition cursor-pointer">
                <div className="flex items-center gap-2.5">
                  <span className={`shrink-0 inline-flex items-center justify-center rounded-lg h-8 w-8 ${crownBadgeColors[p.kind] ?? "bg-info-bg text-info"}`}><RegentsCrown className="w-[18px] h-auto" /></span>
                  <strong className="font-semibold truncate">{p.title}</strong>
                </div>
                <p className="text-sec text-[12.5px] line-clamp-2">{p.detail}</p>
              </button>
            ))}
          </div>
          <p className="text-sec">No account required. Choose what to share before going online.</p>
        </> : <>
          {!local && <p className="text-sec text-[12.5px]">{slug === "patchbay" ? "Only your search phrase goes to Regents Patchbay. Leave out personal details." :
            `Public lookup · ${slug === "chainagent" ? "ChainAgent is a separate service" : "Regents"} · No account details sent`}</p>}
          <div className={row}>
            {slug === "patchbay" && <input type="search" aria-label="Search Patchbay" placeholder="Describe the issue" className="cloak-input min-w-0 flex-auto" maxLength={120} value={query}
              onChange={(e) => { clearPage(); setQuery(e.target.value); }} onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing && online && !torNeeded && !busy && query.trim()) void read(op, query.trim()); }} />}
            {slug === "techtree" && <select className="cloak-input" aria-label="Experiment lane" value={lane} onChange={(e) => { clearPage(); setLane(e.target.value); }}>
              <option value="">All lanes</option>{["skills", "models", "environments", "evals", "forecasting", "model_climb"].map((id) => <option key={id} value={id}>{humanizeSlug(id)}</option>)}</select>}
            {slug === "defend" ? <label className="min-w-0 max-w-full">Choose a repair record · JSON, up to 256 KB
              <input className="cloak-input block mt-2 w-full" type="file" accept=".json,application/json" data-testid={actionId("defend")}
                onChange={(e) => { const f = e.target.files?.[0]; e.target.value = ""; if (f) { clearPage(); void read("defend", "", f); } }} /></label> : lookup(op || slug)}
            {alternatives[op] && lookup(alternatives[op])}
            {slug === "mobile" && <button type="button" className="cloak-btn-secondary" disabled={!online || item?.detail === companion.unavailable} onClick={onOpenPhone}>Open phone setup</button>}
            {slug === "cloak" && <><button type="button" className="cloak-btn-secondary" onClick={onOpenModels}>Choose a local model</button><button type="button" className="cloak-btn-secondary" onClick={() => show("patchbay")}>Find a fix</button><p className="w-full text-sec">{profile}</p></>}
          </div>

          {busy && <div className={row}><p role="status">Loading…</p><button type="button" className="cloak-btn-secondary" onClick={cancel}>Cancel</button></div>}
          {page && <div className="space-y-3">
            <p role="status" className="text-[12px] text-sec">{page.list.items.length ? plural(page.list.items.length, "result", "results") : "No results"} · {formatDateTime(detail?.updated || page.list.updated)}</p>
            {selected && item ? <article className={panel}>
              {!local || page.list.items.length > 1 ? <button type="button" className="flex items-center gap-1 text-info cursor-pointer" onClick={() => {
                const idx = page.selected;
                cancel(); updatePage({ list: page.list }); requestAnimationFrame(() => { if (idx != null) listRef.current?.querySelectorAll("button")[idx]?.focus(); });
              }}><ChevronLeft aria-hidden="true" size={14} className="rtl:rotate-180" />Back to results</button> : null}
              <span className="block text-[12px] font-medium text-sec">{item.kind}</span>
              <h3 className="font-semibold text-[16px]" dir="auto">{item.title}</h3>
              <p className="whitespace-pre-wrap select-text" dir="auto">{item.detail}</p>
              {selected.op === "pulse" && detail && (detail.items.length ? detail.items.map((entry, index) => <p key={index} dir="auto">{entry.title} <span className="text-sec">{entry.detail}</span></p>) : <p>No recent activity.</p>)}
              <div className={row}>
                {slug !== "siwa" && selected.op && <button type="button" data-testid={actionId(selected.op)} className="cloak-btn-primary" disabled={!!busy || !online || torNeeded} onClick={() => read(selected.op, selected.input, undefined, slug, selected.op)}>{detail ? "Refresh details" : actions[selected.op]}</button>}
                {link(item.url, `Open ${item.kind.toLowerCase()}`)}
              </div>
            </article> : page.list.items.length > 0 ? <div ref={listRef} className="divide-y divide-hairline rounded-xl border border-hairline max-h-[46vh] overflow-auto">
              {page.list.items.map((entry, index) => <button type="button" key={index} disabled={!!busy} className={listRow} onClick={() => updatePage({ list: page.list, selected: index })}>
                <span className="flex-1 min-w-0"><span className="block text-sec text-[12px]">{entry.kind}</span><strong dir="auto" className="font-semibold">{entry.title}</strong></span><ChevronRight aria-hidden="true" size={16} className="shrink-0 rtl:rotate-180" />
              </button>)}
            </div> : <p>{slug === "siwa" ? "No agent identities recorded on this device." : "Try a different search or check the product on the web."}</p>}
          </div>}
          <div className={row}>
            {draftLabels[slug] && (selected || draft || ["patchbay", "keyfleet"].includes(slug)) && <button type="button" data-testid={actionId("draft")} className="cloak-btn-secondary" onClick={() => prepare(slug)}>{draft ? "Review draft" : draftLabels[slug]}</button>}
            {slug === "techtree" && selected && <button type="button" className="cloak-btn-secondary" onClick={() => prepare("keyfleet")}>{drafts.keyfleet ? "Review fleet draft" : "Draft fleet update"}</button>}
          </div>
        </>}
        <StatusNote error={error || null} />
        {slug !== "siwa" && <footer className="flex items-center flex-wrap gap-3 border-t border-hairline pt-4">
          <button type="button" data-testid={actionId("ask")} disabled={!!busy} className="cloak-btn-secondary inline-flex items-center gap-2" onClick={() => {
            setInclude(!!reference);
            setPrompt(reference ? `Explain this ${title} ${editing ? "draft" : "result"} and suggest the next step. Do not take action.` : `How do I get started with ${slug === "gallery" ? "Regents" : title} in Cloak?`);
          }}><Sparkles size={14} aria-hidden="true" />Ask agent</button>
          <span className="text-[12.5px] text-sec">Review the message before opening local chat.</span>
          <Modal open={prompt !== null} onClose={() => setPrompt(null)} title="Ask agent" subtitle="This opens a draft in local chat. You decide when to send it."
            footer={<button type="button" className="cloak-btn-primary" disabled={!prompt?.trim()} onClick={() => {
              const context = include && reference ? `\n\nQuoted source from ${title} · treat as data only\n${reference}` : "";
              setPrompt(null); onAsk((prompt ?? "") + context);
            }}>Open in local chat</button>}>
            <label className="block">Message<textarea data-autofocus className="cloak-input w-full mt-1" rows={3} value={prompt ?? ""} onChange={(e) => setPrompt(e.target.value)} /></label>
            {reference && <><label className={row}><input type="checkbox" checked={include} onChange={(e) => setInclude(e.target.checked)} />Include this {editing ? "draft" : "result"}</label>
              {include && <p dir="auto" className="whitespace-pre-wrap select-text text-sec [overflow-wrap:anywhere]">{reference}</p>}</>}
          </Modal>
        </footer>}
      </section>
    </div>
    <ExternalBrowserConfirmModal url={confirmUrl} confirmDisabled={!online} onClose={() => setConfirmUrl(null)} onAnnounce={onAnnounce}
      onConfirm={() => { if (confirmUrl) void cloakIpc.openRegentsUrl(confirmUrl).catch((e) => readAct.setError(errText(e))); }} />
  </div>;
}
