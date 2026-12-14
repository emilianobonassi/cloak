import { useEffect, useRef, useState } from "react";
import { Settings } from "lucide-react";
import { StatusPill } from "../components/Controls";
import { AlertBanner, SectionCard, SubtlePanel } from "../components/primitives";
import { errText } from "../lib/format";
import { useCopyText, useQuoteCountdown } from "../lib/hooks";
import { cloakIpc } from "../lib/ipc";
import {
  brief, cents, compare, gpus, guardedHardwareProbeCommand, initialDraft, quoteFormat, readDraft,
  requestIssue, sampleHardwareProbe, tabs, usd, validHours,
  type AlkahestDealDto, type ArkhaiSnapshotDto, type BountyMarginReportDto, type ComputeRouteRecommendationDto,
  type Draft, type EphemeralNodeSpecDto, type Quote, type QuoteExtractionResultDto, type ShieldedFundingPlanDto,
} from "../lib/arkhai";
import { SECURITY_PROFILE_META, type AppStateSnapshot } from "../types/cloak";

const MCP_TOOLS = [
  "cloak_arkhai_compare_quotes", "cloak_arkhai_route_intent", "cloak_arkhai_propose_deal",
  "cloak_arkhai_verify_hardware", "cloak_arkhai_deal_status",
] as const;

const SAMPLE_SLACK = "rack-west: 1x H200 for 4h at $3.15/hr plus $1.50 fee, dedicated non-preemptible, valid 3h\ncluster-eu: 1x H200 4h $2.95/hr $4.00 fees auto-renew warning, expires in 2h";
const AGENT_PROMPT = "Use Cloak MCP tools cloak_arkhai_route_intent and cloak_arkhai_compare_quotes to check whether my workload fits locally or needs an Arkhai H200 burst, then call cloak_arkhai_propose_deal (never spend autonomously) so I can approve before locking.";

interface Props {
  state: AppStateSnapshot;
  chatAvailable: boolean;
  openChat: (brief: string) => void;
  onAnnounce: (text: string) => void;
}

export function ArkhaiView(props: Props) {
  const { securityProfile, activeProjectId } = props.state;
  const storageKey = "cloak.arkhai.v1." + securityProfile + "." + (activeProjectId ?? "global");
  return <Planner key={storageKey} storageKey={storageKey} {...props} />;
}

function QuoteSummary({ quote }: { quote: Quote }) {
  return (
    <div className="min-w-0 space-y-1">
      {quote.id > 0 && <p dir="ltr" className="font-medium">Row {quote.id}{quote.reference && <> · <bdi>{quote.reference}</bdi></>}</p>}
      {quote.total !== undefined && <><p dir="ltr" className="font-semibold tabular-nums">{usd(quote.total)} total</p>
        <p dir="ltr" className="text-sec tabular-nums">{quote.detail}</p></>}
      {quote.reason && <p dir="auto" className="text-sec">Excluded · {quote.reason}</p>}
    </div>
  );
}

const fields = "grid gap-3 grid-cols-[repeat(auto-fit,minmax(min(100%,9rem),1fr))]";
const label = "flex min-w-0 flex-col gap-1 font-medium";
const row = "flex flex-wrap items-center justify-between gap-2";
const unknowns = "Availability, delivery, preemption and settlement are unverified.";

function Planner({ state, storageKey, chatAvailable, openChat, onAnnounce }: Props & { storageKey: string }) {
  const [saved, setSaved] = useState(() => {
    try { return { draft: readDraft(storageKey), error: "", unreadable: false }; }
    catch { return { draft: initialDraft, unreadable: true, error: "Cloak couldn’t load this draft. Clear it in Settings to start again." }; }
  });
  const [settings, setSettings] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const [confirmingJournal, setConfirmingJournal] = useState(false);
  const activeTab = useRef<HTMLButtonElement>(null);
  const [pasteRejected, setPasteRejected] = useState(false);
  const [notice, setNotice] = useState("");
  const [snapshot, setSnapshot] = useState<ArkhaiSnapshotDto | null>(null);
  const [routeRec, setRouteRec] = useState<ComputeRouteRecommendationDto | null>(null);
  const [extraction, setExtraction] = useState<QuoteExtractionResultDto | null>(null);
  const [ephemeralSpec, setEphemeralSpec] = useState<{ dealId: string; spec: EphemeralNodeSpecDto } | null>(null);
  const [fundingPlan, setFundingPlan] = useState<{ dealId: string; plan: ShieldedFundingPlanDto } | null>(null);
  const [bountyMargin, setBountyMargin] = useState<BountyMarginReportDto | null>(null);
  const [actionErr, setActionErr] = useState("");
  const [busy, setBusy] = useState(false);
  const [rawPaste, setRawPaste] = useState("");
  const [routerVramGb, setRouterVramGb] = useState(141);
  const [routerPrivateWeights, setRouterPrivateWeights] = useState(true);
  const [routerDedicatedVm, setRouterDedicatedVm] = useState(true);
  const [probeByDeal, setProbeByDeal] = useState<Record<string, string>>({});
  const [fallbackAuthDealId, setFallbackAuthDealId] = useState<string | null>(null);
  const [bountyPayout, setBountyPayout] = useState("500.00");
  const [bountyCompute, setBountyCompute] = useState("120.00");
  const { copy } = useCopyText(onAnnounce);
  const { draft, error } = saved;
  const project = state.projectProfiles.find((p) => p.id === state.activeProjectId);
  const issue = requestIssue(draft);
  const quotes = compare(draft, Date.now());
  const selected = quotes.find((q) => q.id === draft.review);
  const text = brief(draft, quotes);
  const rate = cents(draft.floor);
  const nextExpiry = Math.min(...quotes.map((q) => q.expiry ?? Infinity));
  useQuoteCountdown(!settings && draft.tab !== "Sell" && Number.isFinite(nextExpiry) ? nextExpiry / 1000 : null);

  useEffect(() => {
    let cancelled = false;
    void cloakIpc.arkhaiAction<ArkhaiSnapshotDto>("snapshot")
      .then((snap) => { if (!cancelled) setSnapshot(snap); })
      .catch(() => {});
    return () => { cancelled = true; };
  }, [state.securityProfile, state.offlineSessionEnforced]);

  async function runAction<T>(action: string, params: Record<string, unknown>, onOk: (res: T) => void, refreshSnap = false) {
    setBusy(true);
    setActionErr("");
    try {
      const res = await cloakIpc.arkhaiAction<T>(action, params);
      onOk(res);
      if (refreshSnap) setSnapshot(await cloakIpc.arkhaiAction<ArkhaiSnapshotDto>("snapshot"));
    } catch (e) {
      const msg = errText(e);
      if (
        action === "approve_step_b" &&
        /isn't set up|isn't installed|is not installed|no (?:polkit )?authentication agent|requires os owner re-authentication/i.test(msg)
      ) {
        setFallbackAuthDealId(String(params.dealId ?? ""));
      }
      setActionErr(msg);
    } finally {
      setBusy(false);
    }
  }

  function stageQuoteDeal(q: Quote) {
    if (!q.rateCents) return;
    void runAction<AlkahestDealDto>("create_deal", {
      reference: q.reference || `quote-${q.id}`,
      gpu: q.gpuModel ?? draft.gpu,
      gpuCount: q.gpuCount ?? (Number(draft.count) || 1),
      hours: q.termHours ?? (Number(draft.hours) || 1),
      hourlyVmCents: q.rateCents,
      feesCents: q.feeCents ?? 0,
      liveBroadcast: false,
    }, (deal) => {
      setNotice(`Staged Alkahest demand ${deal.dealId} (local simulation).`);
      show("My deals");
    }, true);
  }

  function save(next: Draft, clear = false) {
    try {
      if (clear) localStorage.removeItem(storageKey);
      else localStorage.setItem(storageKey, JSON.stringify(next));
      setSaved({ draft: next, error: "", unreadable: false });
      return true;
    } catch {
      if (clear) setSaved({ ...saved, error: "Couldn’t clear this draft. Check your storage and try again." });
      else setSaved({ ...saved, error: "Cloak couldn’t save this change. The previous draft is unchanged." });
      return false;
    }
  }

  function edit(patch: Partial<Draft>) {
    if (patch.quotes !== undefined && new TextEncoder().encode(patch.quotes).length > 4096) {
      setPasteRejected(true);
      return;
    }
    if (patch.quotes !== undefined) setPasteRejected(false);
    else if (Object.values(patch).some((v) => typeof v === "string" && new TextEncoder().encode(v).length > 16)) {
      setNotice("Entry rejected. Use up to 16 characters per number. Use digits 0–9 and a period for decimals.");
      return;
    }
    const reset = draft.review !== null && draft.tab === "Market";
    setNotice(reset ? "Terms changed. Choose a quote again to review it." : "");
    save({ ...draft, ...patch, review: reset ? null : draft.review });
  }

  function show(tab: Draft["tab"], review = draft.review) {
    setNotice("");
    setPasteRejected(false);
    save({ ...draft, tab, review });
    if (tab !== draft.tab) requestAnimationFrame(() => activeTab.current?.focus());
    onAnnounce("Arkhai SCM · " + tab);
  }

  function handoff(toChat: boolean) {
    if (text !== brief(draft, compare(draft, Date.now()))) {
      setNotice("A quote expired. Check the updated brief.");
      return;
    }
    if (toChat) openChat(text);
    else void copy(text, "review brief");
  }

  function numberField(key: "count" | "hours" | "ceiling" | "floor" | "sellHours", title: string, placeholder = "") {
    return <label className={label}>{title}
      <input className="cloak-input min-w-0 tabular-nums" dir="ltr" placeholder={placeholder}
        inputMode={key === "ceiling" || key === "floor" ? "decimal" : "numeric"}
        value={draft[key]} onChange={(event) => edit({ [key]: event.target.value })} />
    </label>;
  }

  const market = <button className="cloak-btn-secondary" onClick={() => show("Market")}>Open Market</button>;
  const prepare = <button className="cloak-btn-secondary" onClick={() => show("Agents & activity")}>Prepare review brief</button>;
  const pendingProps = (snapshot?.proposals ?? []).filter((p) => p.status === "pendingOwnerApproval");
  const deals = snapshot?.deals ?? [];
  const postureText = snapshot?.posture.summary
    ?? (SECURITY_PROFILE_META[state.securityProfile].title + (state.offlineSessionEnforced ? " · Offline" : ""));
  return (
    <div className="min-w-0 space-y-3 text-[13px] select-text [overflow-wrap:anywhere]">
      <div className={row}>
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          <h2 className="text-[15px] font-semibold">Arkhai SCM</h2>
          <StatusPill tone="neutral">Local simulation</StatusPill>
          <span className="text-sec">{postureText} · Alkahest contract unpinned (zero on-chain spend)</span>
        </div>
        <button className="cloak-btn-secondary inline-flex items-center gap-1.5" aria-expanded={settings}
          onClick={() => { setSettings(!settings); setConfirming(false); setConfirmingJournal(false); setPasteRejected(false); setNotice(""); }}>
          <Settings aria-hidden="true" size={14} />{settings ? "Done" : "Settings"}
        </button>
      </div>
      {error && <AlertBanner tone="err" title={error} />}
      {actionErr && <AlertBanner tone="err" title={actionErr} />}
      {notice && <AlertBanner role="status" title={notice} />}
      {settings ? (
        <SectionCard title="Draft & simulation storage">
          <p dir="auto">Requests, quotes, reviews, and the 0600 Alkahest simulation journal stay on this device for <bdi className="font-medium">{project?.name || "No project"}</bdi> in this privacy mode. Enter public terms only.</p>
          <p dir="auto" className="text-sec">No live Alkahest contract is pinned yet; live writes fail closed. Coding agents access Arkhai through Permission Center (zero wallet balance access).</p>
          <div className="flex flex-wrap gap-2">
            {draft === initialDraft && !error ? <p dir="auto" className="text-sec">No draft saved in this mode.</p>
              : confirming ? <SubtlePanel className="space-y-2">
              <p dir="auto">Clear this project’s draft in this mode? Copies in Chat and on the clipboard stay separate.</p>
              <div className="flex flex-wrap gap-2">
                <button className="cloak-btn-secondary" onClick={() => setConfirming(false)}>Cancel</button>
                <button className="cloak-btn-danger" onClick={() => {
                  if (save(initialDraft, true)) {
                    setConfirming(false);
                    setSettings(false);
                    onAnnounce("Local draft cleared.");
                  }
                }}>Clear local draft</button>
              </div>
            </SubtlePanel> : <button className="cloak-btn-danger" onClick={() => setConfirming(true)}>Clear local draft…</button>}
            {deals.length === 0 && (snapshot?.proposals.length ?? 0) === 0 ? null : confirmingJournal ? (
              <SubtlePanel className="space-y-2">
                <p dir="auto">Clear all staged simulation deals and pending agent proposals on this device?</p>
                <div className="flex flex-wrap gap-2">
                  <button className="cloak-btn-secondary" disabled={busy} onClick={() => setConfirmingJournal(false)}>Cancel</button>
                  <button className="cloak-btn-danger" disabled={busy} onClick={() => void runAction("clear_journal", {}, () => {
                    setConfirmingJournal(false);
                    setEphemeralSpec(null);
                    setFundingPlan(null);
                    setNotice("Local Alkahest simulation journal cleared.");
                    onAnnounce("Local Alkahest simulation journal cleared.");
                  }, true)}>Clear simulation journal</button>
                </div>
              </SubtlePanel>
            ) : (
              <button className="cloak-btn-danger" disabled={busy} onClick={() => setConfirmingJournal(true)}>Clear simulation journal…</button>
            )}
          </div>
        </SectionCard>
      ) : saved.unreadable ? null : <>
        <div role="group" aria-label="Arkhai SCM sections" className="flex w-fit max-w-full flex-wrap gap-1 rounded-lg border border-hairline bg-subtle p-1">
          {tabs.map((tab) => <button key={tab} ref={draft.tab === tab ? activeTab : null} aria-pressed={draft.tab === tab} onClick={() => show(tab)}
            className={"rounded-md px-3 py-1.5 font-medium transition-none " + (tab === draft.tab ? "bg-cta text-cta-text" : "text-sec hover:bg-hover hover:text-ink")}>{tab}</button>)}
        </div>
        {draft.tab === "Market" && <>
          <SectionCard title="Compute Intent Router" subtitle="Compare running locally ($0) vs. bursting to Arkhai SCM, Private Cloud, or Antseed.">
            <div className="flex flex-wrap items-center gap-2">
              {[24, 80, 141, 320].map((gb) => (
                <button key={gb} className={routerVramGb === gb ? "cloak-btn-primary" : "cloak-btn-secondary"} disabled={busy}
                  onClick={() => {
                    setRouterVramGb(gb);
                    void runAction<ComputeRouteRecommendationDto>("route_intent", {
                      requiredVramGb: gb, hours: Number(draft.hours) || 4, maxBudgetCents: cents(draft.ceiling) ?? 0,
                      preferPrivateWeights: routerPrivateWeights, needsDedicatedVm: routerDedicatedVm,
                    }, setRouteRec);
                  }}>{gb} GB VRAM</button>
              ))}
              <label className="inline-flex items-center gap-1.5 text-[12px]"><input type="checkbox" checked={routerPrivateWeights} onChange={(e) => setRouterPrivateWeights(e.target.checked)} />Private weights</label>
              <label className="inline-flex items-center gap-1.5 text-[12px]"><input type="checkbox" checked={routerDedicatedVm} onChange={(e) => setRouterDedicatedVm(e.target.checked)} />Dedicated VM</label>
              <button className="cloak-btn-secondary" disabled={busy} onClick={() => void runAction<ComputeRouteRecommendationDto>("route_intent", {
                requiredVramGb: routerVramGb, hours: Number(draft.hours) || 4, maxBudgetCents: cents(draft.ceiling) ?? 0,
                preferPrivateWeights: routerPrivateWeights, needsDedicatedVm: routerDedicatedVm,
              }, setRouteRec)}>Compare 4 Rails</button>
            </div>
            {routeRec && <SubtlePanel className="space-y-2">
              <p className="font-semibold">{routeRec.headline}</p>
              <p className="text-sec">{routeRec.rationale}</p>
              <div className="grid gap-2 sm:grid-cols-2">
                {routeRec.rails.map((r) => (
                  <div key={r.rail} className="rounded border border-hairline bg-card p-2.5 space-y-1">
                    <div className="flex flex-wrap items-center justify-between gap-1">
                      <span className="font-medium">{r.title}</span>
                      <span className="tabular-nums text-[12px] font-semibold">{r.estimatedTotalCents === 0 ? "$0" : usd(r.estimatedTotalCents)}</span>
                    </div>
                    <p className="text-[12px] text-sec">{r.privacyPosture} · {r.summary}</p>
                    {r.blockReason && <p className="text-[12px] text-warn">{r.blockReason}</p>}
                  </div>
                ))}
              </div>
            </SubtlePanel>}
          </SectionCard>
          <SectionCard title="Fixed-term VM" subtitle="One VM · No renewal · Total includes fees">
            <div className="space-y-2">
              <label className="block space-y-1">
                <span className="text-[12px] text-sec">Paste unstructured Slack, Telegram, Discord, or JSON quotes to extract & disclosure-scrub locally (up to 16,384 B).</span>
                <textarea aria-label="Raw unstructured quotes" className="cloak-input block w-full resize-y font-mono-cloak text-[12px]" dir="ltr" rows={2}
                  spellCheck={false} value={rawPaste} onChange={(e) => setRawPaste(e.target.value)} />
              </label>
              <div className="flex flex-wrap gap-2">
                <button className="cloak-btn-primary" disabled={busy || !rawPaste.trim()} onClick={() => {
                  const terms = (project?.privateTerms ?? "").split(/[,\n]/).map((s) => s.trim()).filter(Boolean);
                  void runAction<QuoteExtractionResultDto>("extract_quotes", {
                    rawInput: rawPaste, defaultGpu: draft.gpu, defaultCount: Number(draft.count) || 1,
                    defaultHours: Number(draft.hours) || 4, privateTerms: terms,
                  }, (ex) => {
                    setExtraction(ex);
                    if (ex.canonicalQuotesText) {
                      edit({ quotes: ex.canonicalQuotesText });
                      setNotice("Extracted and scrubbed quotes locally.");
                    } else if (!ex.injectionFlagged && !ex.disclosureBlocked) {
                      setNotice("No valid GPU quotes found in pasted text. Include an hourly USD price (e.g. $3.15/hr).");
                    }
                  });
                }}>Extract & Scrub Locally</button>
                <button className="cloak-btn-secondary" onClick={() => setRawPaste(SAMPLE_SLACK)}>Sample Slack Quotes</button>
              </div>
              {extraction?.injectionFlagged && <AlertBanner tone="err" title={`Prompt injection blocked: ${extraction.injectionReasons.join("; ")}`} />}
              {extraction?.disclosureBlocked && <AlertBanner tone="err" title={`Disclosure Firewall blocked sensitive data: ${extraction.disclosureFindings.join("; ")}`} />}
            </div>
            <div className={fields}>
              <label className={label}>GPU
                <select className="cloak-input min-w-0" value={draft.gpu} onChange={(e) => edit({ gpu: e.target.value as Draft["gpu"] })}>
                  {gpus.map((gpu) => <option key={gpu}>{gpu}</option>)}
                </select>
              </label>
              {numberField("count", "GPU count", "1")}
              {numberField("hours", "Hours", "2")}
              {numberField("ceiling", "Total limit (USD)", "8.00")}
            </div>
            {issue ? <p dir="auto" role="status" className="text-sec">{issue}</p> : prepare}
          </SectionCard>
          <SectionCard title="Public quotes" subtitle="Paste up to three normalized quotes, one per line. Use ? for unknown terms.">
            <label className="block space-y-2">
              <span dir="ltr" className="block font-mono-cloak text-[12px]">{quoteFormat}</span>
              <textarea aria-label="Public VM quotes" className="cloak-input block w-full resize-y font-mono-cloak" dir="ltr" rows={3}
                spellCheck={false} value={draft.quotes} onChange={(e) => edit({ quotes: e.target.value })} />
            </label>
            {pasteRejected && <AlertBanner tone="err" title="Paste rejected">
              <p dir="auto">Use at most 4 KB. The previous draft remains unchanged.</p>
            </AlertBanner>}
            <p dir="auto" className="text-sec">Use USD per whole VM, total fees for the term, and a UTC expiry (YYYY-MM-DDTHH:mmZ). Edits clear your review.</p>
          </SectionCard>
          {quotes.length > 0 && <SectionCard title="Comparison" subtitle={"Sorted by total including fees. " + unknowns}>
            <ul className="divide-y divide-hairline" aria-live="polite">
              {quotes.map((quote) => <li key={quote.id} className={row + " py-3"}>
                <QuoteSummary quote={quote} />
                {!quote.reason && <div className="flex flex-wrap gap-2">
                  <button className="cloak-btn-secondary" aria-label={(draft.review === quote.id ? "Open review " : "Review quote ") + quote.id} onClick={() => {
                    if (quote.expiry! <= Date.now()) setNotice("Quote expired. Get a fresh quote.");
                    else show("My deals", quote.id);
                  }}>{draft.review === quote.id ? "Open review" : "Review quote"}</button>
                  <button className="cloak-btn-primary" disabled={busy} onClick={() => stageQuoteDeal(quote)}>Stage Alkahest Deal</button>
                </div>}
              </li>)}
            </ul>
          </SectionCard>}
        </>}
        {draft.tab === "My deals" && <>
          <SectionCard title="Local quote review">
            {selected ? <>
              <QuoteSummary quote={selected} />
              {!selected.reason && <p dir="ltr">{draft.count} × {draft.gpu} · {draft.hours} h · {usd(cents(draft.ceiling)!)} limit · No renewal</p>}
              <p dir="auto" className="text-sec">{unknowns}</p>
            </> : <p dir="auto">Choose a matching quote in Market to review or stage an Alkahest deal.</p>}
            <div className="flex flex-wrap gap-2">
              {selected && !selected.reason && <button className="cloak-btn-primary" disabled={busy} onClick={() => stageQuoteDeal(selected)}>Stage Alkahest Deal</button>}
              {selected && !selected.reason && prepare}
              {selected && <button className="cloak-btn-secondary" onClick={() => show("My deals", null)}>Clear review</button>}
              {market}
            </div>
          </SectionCard>
          <SectionCard title="Alkahest Escrow Deals & Hardware Truth Verifier" subtitle="Local simulation · Alkahest contract not yet pinned — zero on-chain funds moved.">
            {deals.length === 0 ? <p className="text-sec">No staged deals yet. Stage an eligible quote from Market to run the two-step approval and hardware verification flow.</p>
              : <div className="space-y-3">{deals.slice(0, 20).map((deal) => {
                const probe = probeByDeal[deal.dealId] ?? "";
                return (
                  <SubtlePanel key={deal.dealId} className="space-y-2">
                    <div className={row}>
                      <p dir="ltr" className="font-semibold">{deal.dealId}{deal.reference ? <> · <bdi>{deal.reference}</bdi></> : null}</p>
                      <div className="flex flex-wrap items-center gap-2">
                        <StatusPill tone={deal.stage === "fulfilled" || deal.stage === "settled" || deal.stage === "reclaimed" ? "green" : deal.stage === "disputed" ? "red" : "neutral"}>{deal.stage}</StatusPill>
                        <span className="font-semibold tabular-nums">{usd(deal.totalCents)}</span>
                      </div>
                    </div>
                    <p dir="ltr" className="text-[12px] text-sec tabular-nums">{deal.gpuCount} × {deal.gpu} · {deal.hours} h · Reclaim deadline {deal.reclaimDeadlineUtc}</p>
                    {deal.stage === "demand" && <div className="space-y-1 text-[11px] font-mono-cloak text-sec">
                      <p className="break-all">Step A digest: {deal.approvalDigestA}</p>
                      <p className="break-all">Step B digest: {deal.approvalDigestB}</p>
                      <p className="break-all">Exact U256 cap: {deal.capU256Hex}</p>
                    </div>}
                    <div className="flex flex-wrap gap-2">
                      {deal.stage === "demand" && !deal.stepAApprovedAtUtc && (
                        <button className="cloak-btn-primary" disabled={busy} onClick={() => void runAction<AlkahestDealDto>("approve_step_a", { dealId: deal.dealId, expectedDigestA: deal.approvalDigestA }, () => setNotice("Step A demand digest verified (zero funds moved)."), true)}>Approve Step A Demand (Zero Funds)</button>
                      )}
                      {deal.stage === "demand" && deal.stepAApprovedAtUtc && (
                        <button className="cloak-btn-primary" disabled={busy} onClick={() => void runAction<AlkahestDealDto>("approve_step_b", { dealId: deal.dealId, expectedDigestB: deal.approvalDigestB }, (u) => { setFallbackAuthDealId(null); setNotice(`Simulated escrow locked (${u.dealId}). Zero on-chain funds moved.`); }, true)}>Verify & Lock Escrow</button>
                      )}
                      {fallbackAuthDealId === deal.dealId && deal.stage === "demand" && deal.stepAApprovedAtUtc && (
                        <button className="cloak-btn-secondary" disabled={busy} onClick={() => void runAction<AlkahestDealDto>("approve_step_b", { dealId: deal.dealId, expectedDigestB: deal.approvalDigestB, ownerAuthFallback: true }, (u) => { setFallbackAuthDealId(null); setNotice(`Simulated escrow locked (${u.dealId}) without OS biometric agent. Zero on-chain funds moved.`); }, true)}>Confirm Local Simulation (No OS Auth)</button>
                      )}
                      {deal.stage === "fulfilled" && (
                        <button className="cloak-btn-primary" disabled={busy} onClick={() => void runAction<AlkahestDealDto>("settle_or_reclaim", { dealId: deal.dealId, action: "settle" }, (u) => setNotice(`Deal ${u.dealId} settled in local simulation.`), true)}>Settle Simulated Escrow</button>
                      )}
                      {(deal.stage === "reclaimable" || deal.stage === "disputed") && (
                        <button className="cloak-btn-primary" disabled={busy} onClick={() => void runAction<AlkahestDealDto>("settle_or_reclaim", { dealId: deal.dealId, action: "reclaim" }, (u) => setNotice(`Deal ${u.dealId} reclaimed ($0 loss).`), true)}>Reclaim 100% Escrow</button>
                      )}
                      <button className="cloak-btn-secondary" disabled={busy} onClick={() => void runAction<EphemeralNodeSpecDto>("ephemeral_node_spec", { dealId: deal.dealId }, (spec) => setEphemeralSpec({ dealId: deal.dealId, spec }))}>Ephemeral vLLM Spec</button>
                      <button className="cloak-btn-secondary" disabled={busy} onClick={() => void runAction<ShieldedFundingPlanDto>("shielded_funding_plan", { dealId: deal.dealId }, (plan) => setFundingPlan({ dealId: deal.dealId, plan }))}>Shielded Funding Plan</button>
                    </div>
                    {["escrowLocked", "arbiterCheck", "disputed"].includes(deal.stage) && (
                      <div className="space-y-2 pt-1">
                        <textarea aria-label={`Hardware probe for ${deal.dealId}`} className="cloak-input block w-full resize-y font-mono-cloak text-[12px]" dir="ltr" rows={2}
                          placeholder="Paste nvidia-smi CSV output (one GPU per line)" value={probe}
                          onChange={(e) => setProbeByDeal((prev) => ({ ...prev, [deal.dealId]: e.target.value }))} />
                        <div className="flex flex-wrap gap-2">
                          <button className="cloak-btn-primary" disabled={busy || !probe.trim()} onClick={() => void runAction<AlkahestDealDto>("verify_hardware", { dealId: deal.dealId, rawText: probe }, (u) => setNotice(u.hardwareReport?.passed ? "Hardware Truth PASS — JCS receipt & redacted proof minted." : "Hardware Truth FAIL — deal moved to Disputed and eligible for reclaim."), true)}>Verify Hardware</button>
                          <button className="cloak-btn-secondary" onClick={() => void copy(guardedHardwareProbeCommand(deal.reference, deal.dealId), "nvidia-smi probe command")}>Copy nvidia-smi Probe</button>
                          <button className="cloak-btn-secondary" onClick={() => {
                            const s = sampleHardwareProbe(deal.gpu, deal.gpuCount);
                            setProbeByDeal((prev) => ({ ...prev, [deal.dealId]: s.text }));
                          }}>Sample Matching Probe</button>
                          <button className="cloak-btn-secondary" onClick={() => setProbeByDeal((prev) => ({ ...prev, [deal.dealId]: "NVIDIA L40S, 48 GiB, ECC Off" }))}>Sample Spoofed GPU</button>
                        </div>
                      </div>
                    )}
                    {deal.hardwareReport && (
                      <AlertBanner tone={deal.hardwareReport.passed ? "ok" : "err"} title={deal.hardwareReport.passed ? "Hardware Truth PASS" : "Hardware Truth FAIL"}>
                        <p className="tabular-nums">Delivered: {deal.hardwareReport.deliveredCount} × {deal.hardwareReport.deliveredGpu || "Unknown"} · {deal.hardwareReport.deliveredVramGb} GB VRAM</p>
                        {deal.hardwareReport.failureReasons.map((r, i) => <p key={i}>• {r}</p>)}
                        {deal.receipt && <div className="flex flex-wrap gap-2 pt-1">
                          <button className="cloak-btn-secondary" onClick={() => void copy(deal.receipt!.shareableMarkdown, "redacted proof")}>Copy Redacted Keyfleet Proof</button>
                          <button className="cloak-btn-secondary" onClick={() => void copy(deal.receipt!.receiptSha256, "JCS receipt hash")}>Copy Receipt SHA-256</button>
                        </div>}
                      </AlertBanner>
                    )}
                  </SubtlePanel>
                );
              })}</div>}
            {ephemeralSpec && <SubtlePanel className="space-y-1.5">
              <p className="font-semibold">Ephemeral Node Spec ({ephemeralSpec.spec.engine.toUpperCase()}) · {ephemeralSpec.dealId}</p>
              <p className="text-[12px] text-sec">{ephemeralSpec.spec.transport} · Auto-teardown {ephemeralSpec.spec.leaseExpiresUtc}</p>
              {ephemeralSpec.spec.blockReason ? <AlertBanner tone="err" title={ephemeralSpec.spec.blockReason} /> : <>
                <pre className="overflow-auto rounded bg-card p-2 font-mono-cloak text-[11px]">{ephemeralSpec.spec.launchCommand}</pre>
                <button className="cloak-btn-secondary" onClick={() => void copy(ephemeralSpec.spec.launchCommand, "launch command")}>Copy Launch Command</button>
              </>}
            </SubtlePanel>}
            {fundingPlan && <SubtlePanel className="space-y-1.5">
              <p className="font-semibold">Shielded Escrow Funding Plan · {fundingPlan.dealId}</p>
              <p className="text-[12px] text-sec">{fundingPlan.plan.privacyRail} · {fundingPlan.plan.ephemeralBuyerNote}</p>
              <p className="break-all font-mono-cloak text-[11px]">Exact U256: {fundingPlan.plan.exactU256Hex}</p>
            </SubtlePanel>}
          </SectionCard>
        </>}
        {draft.tab === "Sell" && <SectionCard title="Seller estimate" subtitle="No marketplace connected. This estimate reserves no capacity and publishes no listing.">
          <div className={fields}>
            {numberField("floor", "VM hourly floor (USD)")}
            {numberField("sellHours", "Hours")}
          </div>
          <p dir="auto" role="status" className="font-medium tabular-nums">{rate && validHours(draft.sellHours)
            ? usd(rate * Number(draft.sellHours)) + " gross before fees"
            : "Enter a positive hourly price with up to two decimals and 1–9,999 whole hours."}</p>
        </SectionCard>}
        {draft.tab === "Agents & activity" && <>
          <SectionCard title="Coding Agent MCP Control Plane (5 Tools)" subtitle="Permission Center gated · Zero autonomous spend · Zero wallet balance access">
            <p className="font-mono-cloak text-[12px] text-sec">http://127.0.0.1:{state.doorPort}/v1/context/mcp</p>
            <div className="flex flex-wrap gap-1.5">
              {MCP_TOOLS.map((t) => <code key={t} className="rounded bg-subtle px-2 py-0.5 font-mono-cloak text-[11px]">{t}</code>)}
            </div>
            <button className="cloak-btn-primary" onClick={() => void copy(AGENT_PROMPT, "coding-agent MCP prompt")}>Copy Claude Code / Codex Prompt</button>
          </SectionCard>
          <SectionCard title={`Pending Agent Proposals (${pendingProps.length})`}>
            {pendingProps.length === 0 ? <p className="text-sec">No pending agent proposals. Calls to cloak_arkhai_propose_deal queue here for owner approval.</p>
              : pendingProps.slice(0, 20).map((p) => (
                <SubtlePanel key={p.proposalId} className="space-y-1.5">
                  <div className={row}>
                    <span className="font-semibold"><bdi>{p.callerLabel}</bdi> → <bdi>{p.reference}</bdi></span>
                    <span className="font-semibold tabular-nums">{usd(p.totalCents)}</span>
                  </div>
                  <p className="text-[12px] text-sec">{p.gpuCount} × {p.gpu} · {p.hours} h · {p.rationale}</p>
                  <div className="flex flex-wrap gap-2">
                    <button className="cloak-btn-primary" disabled={busy} onClick={() => void runAction("resolve_proposal", { proposalId: p.proposalId, approve: true }, () => { setNotice("Proposal staged in My deals for owner approval."); show("My deals"); }, true)}>Stage for Approval</button>
                    <button className="cloak-btn-secondary" disabled={busy} onClick={() => void runAction("resolve_proposal", { proposalId: p.proposalId, approve: false }, () => setNotice("Agent proposal rejected."), true)}>Reject</button>
                  </div>
                </SubtlePanel>
              ))}
          </SectionCard>
          <SectionCard title="Bounty-Compute Margin Guardrail (60% max compute share)">
            <div className={fields}>
              <label className={label}>Bounty payout (USD)<input className="cloak-input tabular-nums" dir="ltr" value={bountyPayout} onChange={(e) => setBountyPayout(e.target.value)} /></label>
              <label className={label}>Compute cap (USD)<input className="cloak-input tabular-nums" dir="ltr" value={bountyCompute} onChange={(e) => setBountyCompute(e.target.value)} /></label>
            </div>
            <button className="cloak-btn-secondary" disabled={busy} onClick={() => {
              const p = cents(bountyPayout);
              const c = cents(bountyCompute);
              if (!p || c === null) { setNotice("Enter valid USD amounts."); return; }
              void runAction<BountyMarginReportDto>("check_bounty_margin", { bountyId: "regents-bounty", bountyPayoutCents: p, computeCostCents: c }, setBountyMargin);
            }}>Check Bounty Margin</button>
            {bountyMargin && <AlertBanner tone={bountyMargin.withinSafeMargin ? "ok" : "warn"} title={bountyMargin.rationale} />}
          </SectionCard>
          <SectionCard title="Isolated Local Chat review brief">
            {selected && <p dir="auto" role="status" className="font-medium">{selected.reason
              ? "Row " + selected.id + " excluded from this brief. " + selected.reason
              : "Row " + selected.id + " under review · No agreement or payment"}</p>}
            {text ? <>
              <SubtlePanel className="select-text whitespace-pre-wrap"><p dir="ltr">{text}</p></SubtlePanel>
              <p dir="auto" className="text-sec">Only matching terms enter the brief. Seller references stay here. Nothing is sent and no access is granted. Unsent drafts persist per conversation in Chat.</p>
              <div className="flex flex-wrap gap-2">
                <button className="cloak-btn-primary" disabled={!chatAvailable} onClick={() => handoff(true)}>Draft in Local Chat</button>
                <button className="cloak-btn-secondary" onClick={() => handoff(false)}>Copy brief</button>
                {market}
              </div>
              {!chatAvailable && <p dir="auto">Local Chat is busy. Copy the brief or try again when Chat is ready.</p>}
              <p dir="auto" className="text-sec">Paste public quote lines back into Market for comparison.</p>
            </> : <><p dir="auto">Complete the request in Market before preparing a brief.</p>{market}</>}
          </SectionCard>
        </>}
      </>}
    </div>
  );
}
