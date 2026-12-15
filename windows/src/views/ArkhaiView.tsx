import { useEffect, useRef, useState } from "react";
import { Settings } from "lucide-react";
import { StatusPill } from "../components/Controls";
import { IntegrationLogo } from "../components/ProviderLogos";
import { AlertBanner, SectionCard, SubtlePanel } from "../components/primitives";
import { errText } from "../lib/format";
import { useCopyText, useQuoteCountdown } from "../lib/hooks";
import { cloakIpc } from "../lib/ipc";
import {
  arkhaiNetworks, brief, cents, cleanDisplay, compare, createArkhaiEpochGate, formatBroadcastStatus, formatDealStage, gpus, grouped,
  guardedHardwareProbeCommand, initialDraft, networkMeta, nextDealDeadlineMs, plural, quoteFormat, readDraft, requestIssue,
  sampleHardwareProbe, shortHash, tabs, usd, validHours,
  type AlkahestDealDto, type ArkhaiEpochDomain, type ArkhaiNetworkId, type ArkhaiSnapshotDto, type ArkhaiWalletStatusDto,
  type BountyMarginReportDto, type ComputeRouteRecommendationDto, type Draft, type EphemeralNodeSpecDto,
  type LiveOrderbookSnapshotDto, type Quote, type QuoteExtractionResultDto, type ShieldedFundingPlanDto,
} from "../lib/arkhai";
import { SECURITY_PROFILE_META, type AppStateSnapshot } from "../types/cloak";

const MCP_TOOLS = [
  "cloak_arkhai_compare_quotes", "cloak_arkhai_route_intent", "cloak_arkhai_propose_deal",
  "cloak_arkhai_verify_hardware", "cloak_arkhai_deal_status", "cloak_arkhai_fetch_live_listings",
] as const;

const SAMPLE_SLACK = "rack-west: 1x H200 for 4h at $3.15/hr plus $1.50 fee, dedicated non-preemptible, valid 3h\ncluster-eu: 1x H200 4h $2.95/hr $4.00 fees auto-renew warning, expires in 2h";
const AGENT_PROMPT = "Use Cloak MCP tools cloak_arkhai_fetch_live_listings, cloak_arkhai_route_intent, and cloak_arkhai_compare_quotes to check whether my workload fits locally or needs an Arkhai H200 burst, then call cloak_arkhai_propose_deal (never spend autonomously) so I can approve before locking.";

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
  const [walletStatus, setWalletStatus] = useState<ArkhaiWalletStatusDto | null>(null);
  const [orderbook, setOrderbook] = useState<LiveOrderbookSnapshotDto | null>(null);
  const [routeRec, setRouteRec] = useState<ComputeRouteRecommendationDto | null>(null);
  const [extraction, setExtraction] = useState<QuoteExtractionResultDto | null>(null);
  const [ephemeralSpec, setEphemeralSpec] = useState<{ dealId: string; spec: EphemeralNodeSpecDto } | null>(null);
  const [fundingPlan, setFundingPlan] = useState<{ dealId: string; plan: ShieldedFundingPlanDto } | null>(null);
  const [bountyMargin, setBountyMargin] = useState<BountyMarginReportDto | null>(null);
  const [actionErr, setActionErr] = useState("");
  const [busy, setBusy] = useState(false);
  const inFlightRef = useRef(0);
  const mountedRef = useRef(true);
  const epochGateRef = useRef(createArkhaiEpochGate());
  const lastSyncedRegRef = useRef("");
  const lastSyncedRpcRef = useRef("");
  const [rawPaste, setRawPaste] = useState("");
  const [registryUrl, setRegistryUrl] = useState("");
  const [registryReadKey, setRegistryReadKey] = useState("");
  const [customRpcUrl, setCustomRpcUrl] = useState("");
  const [routerVramGb, setRouterVramGb] = useState(141);
  const [routerPrivateWeights, setRouterPrivateWeights] = useState(true);
  const [routerDedicatedVm, setRouterDedicatedVm] = useState(true);
  const [probeByDeal, setProbeByDeal] = useState<Record<string, string>>({});
  const [bountyPayout, setBountyPayout] = useState("500.00");
  const [bountyCompute, setBountyCompute] = useState("120.00");
  const [listingsLimit, setListingsLimit] = useState(20);
  const [dealsLimit, setDealsLimit] = useState(20);
  const [proposalsLimit, setProposalsLimit] = useState(20);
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
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      epochGateRef.current.invalidateAll();
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    epochGateRef.current.invalidateAll();
    if (state.offlineSessionEnforced || state.securityProfile !== "privateCloud") {
      setWalletStatus(null);
      setOrderbook(null);
    }
    const loadSnap = () => {
      const snapTok = epochGateRef.current.begin("snapshot");
      void cloakIpc.arkhaiAction<ArkhaiSnapshotDto>("snapshot")
        .then((snap) => {
          if (cancelled || !mountedRef.current || !epochGateRef.current.isCurrent("snapshot", snapTok)) return;
          setSnapshot(snap);
          const nextReg = snap.config?.registryUrl ?? "";
          setRegistryUrl((cur) => {
            if (cur === lastSyncedRegRef.current) { lastSyncedRegRef.current = nextReg; return nextReg; }
            return cur;
          });
          const nextRpc = snap.config?.customRpcUrl ?? "";
          setCustomRpcUrl((cur) => {
            if (cur === lastSyncedRpcRef.current) { lastSyncedRpcRef.current = nextRpc; return nextRpc; }
            return cur;
          });
        })
        .catch(() => {});
    };
    loadSnap();
    if (!import.meta.env.DEV || typeof window === "undefined") return () => { cancelled = true; };
    const onPreset = () => {
      setListingsLimit(20); setDealsLimit(20); setProposalsLimit(20);
      loadSnap();
      const wTok = epochGateRef.current.begin("wallet");
      const oTok = epochGateRef.current.begin("orderbook");
      void cloakIpc.arkhaiAction<ArkhaiWalletStatusDto>("wallet_status", { network: "ethereumMainnet" })
        .then((w) => { if (!cancelled && mountedRef.current && epochGateRef.current.isCurrent("wallet", wTok)) setWalletStatus(w); }).catch(() => {});
      void cloakIpc.arkhaiAction<LiveOrderbookSnapshotDto>("fetch_live_listings", { registryUrl: "https://registry.example.org", defaultHours: 4 })
        .then((b) => { if (!cancelled && mountedRef.current && epochGateRef.current.isCurrent("orderbook", oTok)) setOrderbook(b); }).catch(() => {});
    };
    window.addEventListener("cloak-break-ui-preset-changed", onPreset);
    return () => { cancelled = true; window.removeEventListener("cloak-break-ui-preset-changed", onPreset); };
  }, [state.securityProfile, state.offlineSessionEnforced]);

  const activeNet = networkMeta(snapshot?.config?.network);
  const liveMode = Boolean(snapshot?.config?.liveMode);
  const isLiveArmed = liveMode && activeNet.liveEscrowSupported;

  async function runAction<T>(
    action: string,
    params: Record<string, unknown>,
    onOk: (res: T) => void,
    refreshSnap = false,
    domain?: ArkhaiEpochDomain,
  ): Promise<boolean> {
    const snapTok = refreshSnap ? epochGateRef.current.begin("snapshot") : 0;
    const domTok = domain ? epochGateRef.current.begin(domain) : 0;
    inFlightRef.current += 1;
    setBusy(true);
    setActionErr("");
    try {
      if (refreshSnap) {
        const env = await cloakIpc.arkhaiAction<{ result: T; snapshot: ArkhaiSnapshotDto }>(action, { ...params, includeSnapshot: true });
        if (!mountedRef.current || !epochGateRef.current.isCurrent("snapshot", snapTok)) return false;
        setSnapshot(env.snapshot);
        setEphemeralSpec((cur) => (cur && env.snapshot.deals.some((d) => d.dealId === cur.dealId && d.stage !== "reclaimed") ? cur : null));
        setFundingPlan((cur) => (cur && env.snapshot.deals.some((d) => d.dealId === cur.dealId && d.stage !== "reclaimed") ? cur : null));
        onOk(env.result);
      } else {
        const res = await cloakIpc.arkhaiAction<T>(action, params);
        if (!mountedRef.current || (domain && !epochGateRef.current.isCurrent(domain, domTok))) return false;
        onOk(res);
      }
      return true;
    } catch (e) {
      if (mountedRef.current && (!domain || epochGateRef.current.isCurrent(domain, domTok))) {
        setActionErr(errText(e));
      }
      return false;
    } finally {
      inFlightRef.current = Math.max(0, inFlightRef.current - 1);
      if (mountedRef.current) setBusy(inFlightRef.current > 0);
    }
  }

  function stageDealParams(reference: string, gpu: string, gpuCount: number, hours: number, hourlyVmCents: number, feesCents: number) {
    const live = liveMode && activeNet.liveEscrowSupported;
    void runAction<AlkahestDealDto>("create_deal", {
      reference, gpu, gpuCount, hours, hourlyVmCents, feesCents,
      chainId: activeNet.chainId, liveBroadcast: live,
    }, (deal) => {
      setNotice(deal.liveBroadcast
        ? `Staged LIVE Alkahest deal ${deal.dealId} on ${networkMeta(deal.network).label}.`
        : `Staged Alkahest demand ${deal.dealId} (local simulation).`);
      show("My deals");
    }, true);
  }

  function stageQuoteDeal(q: Quote) {
    if (!q.rateCents) return;
    stageDealParams(
      q.reference || `quote-${q.id}`, q.gpuModel ?? draft.gpu,
      q.gpuCount ?? (Number(draft.count) || 1), q.termHours ?? (Number(draft.hours) || 1),
      q.rateCents, q.feeCents ?? 0,
    );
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
  const nextDealDeadline = nextDealDeadlineMs(deals, Date.now());
  useEffect(() => {
    if (nextDealDeadline === null) return;
    const delay = Math.min(2_147_483_647, Math.max(250, nextDealDeadline - Date.now() + 250));
    const timer = window.setTimeout(() => {
      const tok = epochGateRef.current.begin("snapshot");
      void cloakIpc.arkhaiAction<ArkhaiSnapshotDto>("snapshot")
        .then((snap) => { if (mountedRef.current && epochGateRef.current.isCurrent("snapshot", tok)) setSnapshot(snap); })
        .catch(() => {});
    }, delay);
    return () => window.clearTimeout(timer);
  }, [nextDealDeadline]);
  const postureText = snapshot?.posture.summary
    ?? (SECURITY_PROFILE_META[state.securityProfile].title + (state.offlineSessionEnforced ? " · Offline" : ""));

  return (
    <div className="min-w-0 space-y-3 text-[13px] select-text [overflow-wrap:anywhere]">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="flex min-w-0 flex-1 items-start gap-2.5">
          <span className="mt-0.5 inline-flex h-[30px] w-[30px] shrink-0 items-center justify-center rounded-[8px] bg-subtle text-main">
            <IntegrationLogo id="arkhai" className="h-[18px] w-[18px]" />
          </span>
          <div className="min-w-0 space-y-0.5">
            <div className="flex flex-wrap items-center gap-2">
              <h2 className="text-[15px] font-semibold">Arkhai SCM</h2>
              <StatusPill tone={isLiveArmed ? "amber" : "neutral"}>{isLiveArmed ? `Live · ${activeNet.label}` : "Simulation"}</StatusPill>
            </div>
            <p className="text-sec">{isLiveArmed ? `${postureText} · Direct HTTPS escrow` : "Compare GPU offers, verify hardware, and lock Alkahest escrow."}</p>
          </div>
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
        <SectionCard title="Project, Network & Privacy">
          <p dir="auto">Drafts, offers, and deal history stay private on this device for <bdi className="font-medium">{project?.name || "Default"}</bdi>. Enter public offer terms only.</p>
          <p dir="auto" className="text-sec">Live Alkahest escrow supports Ethereum Mainnet and Base Sepolia over regular internet in Private Cloud. Base Mainnet is USDC balance read-only until Alkahest deploys there. Tor routing for Anon only is coming next.</p>
          <div className={fields}>
            <label className={label}>Optional custom HTTPS RPC URL
              <input className="cloak-input" dir="ltr" placeholder="https://sepolia.base.org" value={customRpcUrl} onChange={(e) => setCustomRpcUrl(e.target.value)} />
            </label>
          </div>
          <div className="flex flex-wrap gap-2">
            <button className="cloak-btn-secondary" disabled={busy} onClick={() => {
              epochGateRef.current.begin("wallet");
              setWalletStatus(null);
              void runAction("update_config", { customRpcUrl }, () => { lastSyncedRpcRef.current = customRpcUrl.trim(); setNotice("Saved custom RPC override."); }, true);
            }}>Save RPC Override</button>
            <button className="cloak-btn-secondary" onClick={() => void copy("https://regents.sh/cloak/guides/arkhai-scm", "Arkhai SCM guide URL")}>Copy Guide URL</button>
            {draft === initialDraft && !error ? <p dir="auto" className="text-sec">No draft saved in this mode.</p>
              : confirming ? <SubtlePanel className="space-y-2">
                <p dir="auto">Clear this project’s draft in this mode? Copies in Chat and on the clipboard stay separate.</p>
                <div className="flex flex-wrap gap-2">
                  <button className="cloak-btn-secondary" onClick={() => setConfirming(false)}>Cancel</button>
                  <button className="cloak-btn-danger" onClick={() => { if (save(initialDraft, true)) { setConfirming(false); setSettings(false); onAnnounce("Local draft cleared."); } }}>Clear local draft</button>
                </div>
              </SubtlePanel> : <button className="cloak-btn-danger" onClick={() => setConfirming(true)}>Clear local draft…</button>}
            {deals.length === 0 && (snapshot?.proposals.length ?? 0) === 0 ? null : confirmingJournal ? (
              <SubtlePanel className="space-y-2">
                <p dir="auto">Clear all staged deals and pending agent proposals on this device?</p>
                <div className="flex flex-wrap gap-2">
                  <button className="cloak-btn-secondary" disabled={busy} onClick={() => setConfirmingJournal(false)}>Cancel</button>
                  <button className="cloak-btn-danger" disabled={busy} onClick={() => {
                    epochGateRef.current.invalidateNetworkBound();
                    void runAction("clear_journal", {}, () => {
                      setConfirmingJournal(false); setEphemeralSpec(null); setFundingPlan(null); setOrderbook(null);
                      setNotice("Local Alkahest journal and orderbook cache cleared."); onAnnounce("Local Alkahest journal cleared.");
                    }, true);
                  }}>Clear journal</button>
                </div>
              </SubtlePanel>
            ) : <button className="cloak-btn-danger" disabled={busy} onClick={() => setConfirmingJournal(true)}>Clear journal…</button>}
          </div>
        </SectionCard>
      ) : saved.unreadable ? null : <>
        <div role="group" aria-label="Arkhai SCM sections" className="flex w-full flex-wrap gap-1 rounded-[10px] border border-subtle bg-subtle p-1">
          {tabs.map((tab) => (
            <button key={tab} ref={draft.tab === tab ? activeTab : null} aria-pressed={draft.tab === tab} onClick={() => show(tab)}
              className={"flex-1 whitespace-nowrap rounded-[7px] px-3 py-1.5 text-[12px] font-medium "
                + (draft.tab === tab ? "bg-surface text-main shadow-sm" : "text-sec hover:text-main")}>{tab}</button>
          ))}
        </div>
        {draft.tab === "Market" && <>
          <SectionCard title="Network & Wallet" subtitle="Uses regular internet in Private Cloud today · Tor routing for Anon only coming next">
            <div className={fields}>
              <label className={label}>Mode
                <select className="cloak-input" value={liveMode ? "live" : "sim"} disabled={busy}
                  onChange={(e) => void runAction("update_config", { liveMode: e.target.value === "live" }, () => { setWalletStatus(null); setNotice(e.target.value === "live" ? "Live mode enabled." : "Simulation mode active."); }, true)}>
                  <option value="sim">Simulation (No Funds)</option>
                  <option value="live">Live On-Chain</option>
                </select>
              </label>
              <label className={label}>Network
                <select className="cloak-input" value={activeNet.id} disabled={busy}
                  onChange={(e) => {
                    const nextNet = e.target.value as ArkhaiNetworkId;
                    epochGateRef.current.begin("wallet");
                    setWalletStatus(null);
                    void runAction("update_config", { network: nextNet }, () => { setNotice(`Switched network to ${networkMeta(nextNet).label}.`); }, true);
                  }}>
                  {arkhaiNetworks.map((n) => <option key={n.id} value={n.id}>{n.label}</option>)}
                </select>
              </label>
            </div>
            {liveMode && !activeNet.liveEscrowSupported && (
              <AlertBanner tone="warn" title="Alkahest escrow is not deployed on Base Mainnet yet. Choose Ethereum Mainnet or Base Sepolia to lock live USDC." />
            )}
            <div className="flex flex-wrap items-center gap-2">
              <button className="cloak-btn-secondary" disabled={busy} onClick={() => void runAction<ArkhaiWalletStatusDto>("wallet_status", { network: activeNet.id }, setWalletStatus, false, "wallet")}>Refresh Balances</button>
              {walletStatus && (walletStatus.hasWallet ? (
                <>
                  <StatusPill tone="green">{walletStatus.walletLabel} · {walletStatus.walletAddress?.slice(0, 6)}…{walletStatus.walletAddress?.slice(-4)}</StatusPill>
                  <span className="shrink-0 whitespace-nowrap tabular-nums"><StatusPill tone="green">{walletStatus.usdcBalanceDisplay}</StatusPill></span>
                  <span className="shrink-0 whitespace-nowrap tabular-nums"><StatusPill tone={walletStatus.hasMinimumGas ? "neutral" : "amber"}>{walletStatus.ethBalanceDisplay}</StatusPill></span>
                </>
              ) : <span className="text-sec">{walletStatus.message}</span>)}
            </div>
          </SectionCard>
          <SectionCard title="Live Registry" subtitle="Optional · Connect any SCM Registry HTTPS URL for real-time listings">
            <div className={fields}>
              <label className={label}>Registry HTTPS URL
                <input className="cloak-input" dir="ltr" placeholder="https://registry.example.org" value={registryUrl} onChange={(e) => setRegistryUrl(e.target.value)} />
              </label>
              <label className={label}>Read API key (optional, never saved)
                <input className="cloak-input" type="password" value={registryReadKey} onChange={(e) => setRegistryReadKey(e.target.value)} />
              </label>
            </div>
            <div className="flex flex-wrap gap-2">
              <button className="cloak-btn-primary" disabled={busy || !registryUrl.trim()} onClick={() => void (async () => {
                const url = registryUrl.trim();
                epochGateRef.current.begin("orderbook");
                setOrderbook(null);
                const savedOk = await runAction("update_config", { registryUrl: url }, () => { lastSyncedRegRef.current = url; }, true);
                if (!savedOk) return;
                await runAction<LiveOrderbookSnapshotDto>("fetch_live_listings", {
                  registryUrl: url, readApiKey: registryReadKey.trim() || undefined,
                  defaultHours: Number(draft.hours) || 4, forceRefresh: true,
                }, (book) => {
                  setListingsLimit(20);
                  setOrderbook(book);
                  setNotice(`Loaded ${plural(book.listings.length, "listing")}${book.droppedInjectionCount ? ` (${plural(book.droppedInjectionCount, "unsafe row")} filtered)` : ""}.`);
                }, false, "orderbook");
              })()}>Fetch Listings</button>
            </div>
            {orderbook && (
              <div className="space-y-2">
                {orderbook.descriptor && <p className="text-[12px] text-sec"><bdi>{cleanDisplay(orderbook.descriptor.name) ?? cleanDisplay(orderbook.descriptor.registryUrl) ?? "SCM Registry"}</bdi> · {plural(orderbook.listings.length, "open listing")}</p>}
                {orderbook.listings.length === 0 ? <p className="text-sec">No matching GPU listings returned by this registry.</p> : <>
                  {orderbook.listings.slice(0, listingsLimit).map((item) => {
                    const refLabel = cleanDisplay(item.reference) ?? "Provider";
                    return (
                      <SubtlePanel key={item.listingId} className="space-y-1.5">
                        <div className={row}>
                          <span className="min-w-0 font-semibold"><bdi>{refLabel}</bdi> · <span className="tabular-nums">{grouped(item.gpuCount)} × {item.gpu}</span></span>
                          <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                            <span className="whitespace-nowrap tabular-nums"><StatusPill tone="green">{usd(item.hourlyVmCents)}/hr</StatusPill></span>
                            {item.alkahestSupported && <StatusPill tone="green">Alkahest Escrow</StatusPill>}
                          </div>
                        </div>
                        <div className="flex flex-wrap gap-2">
                          <button className="cloak-btn-primary" disabled={busy} onClick={() => stageDealParams(item.reference, item.gpu, item.gpuCount, Math.min(Number(draft.hours) || 4, item.maxHours), item.hourlyVmCents, item.feesCents)}>Start Escrow</button>
                          <button className="cloak-btn-secondary" onClick={() => {
                            const existing = draft.quotes.split(/\r?\n/).filter((l) => l.trim());
                            edit({ quotes: [...existing.slice(0, 2), item.canonicalQuoteLine].join("\n") });
                            setNotice(`Added ${refLabel} to comparison.`);
                          }}>Compare</button>
                        </div>
                      </SubtlePanel>
                    );
                  })}
                  {orderbook.listings.length > 20 && (
                    <div className={row}>
                      <span className="text-[12px] text-sec tabular-nums">Showing {grouped(Math.min(listingsLimit, orderbook.listings.length))} of {plural(orderbook.listings.length, "listing")}</span>
                      <div className="flex gap-2">
                        {listingsLimit < orderbook.listings.length && <button className="cloak-btn-secondary" onClick={() => setListingsLimit((n) => n + 20)}>Show more</button>}
                        {listingsLimit > 20 && <button className="cloak-btn-secondary" onClick={() => setListingsLimit(20)}>Show fewer</button>}
                      </div>
                    </div>
                  )}
                </>}
              </div>
            )}
          </SectionCard>
          <SectionCard title="This Device vs. Arkhai" subtitle="Choose the best place to run your workload">
            <div className={fields}>
              <label className={label}>Required VRAM (GB)
                <input className="cloak-input tabular-nums" dir="ltr" type="number" min={1} max={2048} value={routerVramGb} onChange={(e) => setRouterVramGb(Math.max(1, Number(e.target.value) || 1))} />
              </label>
              <label className="flex items-center gap-2 pt-5"><input type="checkbox" checked={routerPrivateWeights} onChange={(e) => setRouterPrivateWeights(e.target.checked)} />Private weights</label>
              <label className="flex items-center gap-2 pt-5"><input type="checkbox" checked={routerDedicatedVm} onChange={(e) => setRouterDedicatedVm(e.target.checked)} />Dedicated VM</label>
            </div>
            <button className="cloak-btn-secondary" disabled={busy} onClick={() => void runAction<ComputeRouteRecommendationDto>("route_intent", {
              requiredVramGb: routerVramGb, hours: Number(draft.hours) || 4, maxBudgetCents: cents(draft.ceiling) ?? 0,
              preferPrivateWeights: routerPrivateWeights, needsDedicatedVm: routerDedicatedVm,
            }, setRouteRec, false, "route")}>Compare Options</button>
            {routeRec && (
              <div className="space-y-2">
                <p className="font-semibold">{routeRec.headline}</p>
                <p className="text-sec">{routeRec.rationale}</p>
                {routeRec.rails.map((r) => (
                  <SubtlePanel key={r.rail} className="space-y-0.5">
                    <div className={row}>
                      <span className="font-medium">{r.title}{r.recommended ? " ★" : ""}</span>
                      <span className="tabular-nums">{r.estimatedTotalCents === 0 ? "$0" : usd(r.estimatedTotalCents)}</span>
                    </div>
                    <p className="text-[12px] text-sec">{r.privacyPosture} · {r.summary}</p>
                    {r.blockReason && <p className="text-[12px] text-amber-500">{r.blockReason}</p>}
                  </SubtlePanel>
                ))}
              </div>
            )}
          </SectionCard>
          <SectionCard title="Compare Offers" subtitle="Fixed-term VM · No auto-renewal · Total includes fees">
            <div className="space-y-2">
              <p className="text-sec">Paste offers from Slack, Discord, or JSON. Cloak removes private details locally.</p>
              <textarea aria-label="Raw unstructured offers" rows={3} className="cloak-input w-full font-mono-cloak text-[12px]" value={rawPaste} onChange={(e) => setRawPaste(e.target.value)} />
              <div className="flex flex-wrap gap-2">
                <button className="cloak-btn-primary" disabled={busy || !rawPaste.trim()} onClick={() => void runAction<QuoteExtractionResultDto>("extract_quotes", {
                  rawInput: rawPaste, defaultGpu: draft.gpu, defaultCount: Number(draft.count) || 1, defaultHours: Number(draft.hours) || 4,
                  privateTerms: project?.privateTerms ? project.privateTerms.split(/[,\n]/).map((s) => s.trim()).filter(Boolean) : [],
                }, (ex) => {
                  setExtraction(ex);
                  if (ex.canonicalQuotesText) { edit({ quotes: ex.canonicalQuotesText }); setNotice("Compared offers locally."); }
                  else if (!ex.injectionFlagged && !ex.disclosureBlocked) setNotice("No GPU offers found. Include an hourly USD price.");
                })}>Compare Offers</button>
                <button className="cloak-btn-secondary" onClick={() => setRawPaste(SAMPLE_SLACK)}>Try Example Offers</button>
              </div>
              {extraction?.injectionFlagged && <AlertBanner tone="err" title={`Untrusted instructions blocked: ${extraction.injectionReasons.join("; ")}`} />}
              {extraction?.disclosureBlocked && <AlertBanner tone="err" title={`Private details blocked: ${extraction.disclosureFindings.join("; ")}`} />}
            </div>
            <div className={fields}>
              <label className={label}>GPU
                <select className="cloak-input" value={draft.gpu} onChange={(event) => edit({ gpu: event.target.value as Draft["gpu"] })}>
                  {gpus.map((gpu) => <option key={gpu} value={gpu}>{gpu}</option>)}
                </select>
              </label>
              {numberField("count", "GPU count", "1")}
              {numberField("hours", "Hours", "2")}
              {numberField("ceiling", "Total limit (USD)", "8.00")}
            </div>
            {issue ? <p dir="auto" className="text-sec">{issue}</p> : prepare}
          </SectionCard>
          <SectionCard title="Public quotes" subtitle="Paste up to three normalized quotes, one per line. Use ? for unknown terms.">
            <p dir="ltr" className="font-mono-cloak text-[12px] text-sec">{quoteFormat}</p>
            <textarea aria-label="Public quotes" dir="ltr" rows={4} className="cloak-input min-h-[112px] w-full font-mono-cloak text-[12px]"
              value={draft.quotes} onChange={(event) => edit({ quotes: event.target.value })} />
            {pasteRejected && <AlertBanner tone="err" title="Paste rejected. Use at most 4,096 bytes. The previous draft remains unchanged." />}
          </SectionCard>
          {quotes.length > 0 && <SectionCard title="Comparison" subtitle={"Sorted by total including fees. " + unknowns}>
            <div className="space-y-2">{quotes.map((quote) => (
              <SubtlePanel key={quote.id} className={row}>
                <QuoteSummary quote={quote} />
                {!quote.reason && <div className="flex flex-wrap gap-2">
                  <button className="cloak-btn-primary" disabled={busy || !quote.rateCents} onClick={() => stageQuoteDeal(quote)}>
                    {isLiveArmed ? "Stage Live Deal" : "Stage Alkahest Deal"}
                  </button>
                  <button className="cloak-btn-secondary" onClick={() => show("My deals", quote.id)}>
                    {draft.review === quote.id ? "Reviewing" : "Review this quote"}
                  </button>
                </div>}
              </SubtlePanel>
            ))}</div>
          </SectionCard>}
        </>}
        {draft.tab === "My deals" && <>
          <SectionCard title="Escrow Deals" subtitle={snapshot?.honestyNotice ?? "Simulation mode — no funds leave your wallet."}>
            {deals.length === 0 ? <p className="text-sec">No deals yet. Compare an offer in Market and select Start Escrow.</p>
              : <>
                {deals.slice(0, dealsLimit).map((d) => {
                  const probe = probeByDeal[d.dealId] ?? "";
                  const live = Boolean(d.liveBroadcast);
                  const refLabel = cleanDisplay(d.reference) ?? d.dealId;
                  const bsTone = (d.broadcastStatus === "confirmed" || d.broadcastStatus === "reclaimed") ? "green"
                    : (d.broadcastStatus === "reverted" || d.broadcastStatus === "approveReverted" || d.broadcastStatus === "reclaimReverted") ? "red" : "amber";
                  return (
                    <SubtlePanel key={d.dealId} className="space-y-2">
                      <div className={row}>
                        <span className="min-w-0 font-semibold"><bdi>{refLabel}</bdi></span>
                        <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                          <StatusPill tone={live ? "amber" : "neutral"}>{live ? networkMeta(d.network).label : "Simulation"}</StatusPill>
                          {live && d.broadcastStatus && <StatusPill tone={bsTone}>{formatBroadcastStatus(d.broadcastStatus)}</StatusPill>}
                          <StatusPill tone="neutral">{formatDealStage(d.stage)}</StatusPill>
                          <span className="whitespace-nowrap font-semibold tabular-nums">{usd(d.totalCents)}</span>
                        </div>
                      </div>
                      <p className="text-[12px] text-sec tabular-nums">{grouped(d.gpuCount)} × {d.gpu} · {grouped(d.hours)} h{cleanDisplay(d.reclaimDeadlineUtc) ? ` · Reclaim after ${d.reclaimDeadlineUtc}` : ""}</p>
                      <div className="flex flex-wrap gap-2 text-[11px] font-mono-cloak text-sec">
                        {d.approveTxHash && <button type="button" title={d.approveTxHash} className="underline decoration-dotted" onClick={() => void copy(d.approveTxHash!, "approve tx hash")}>Approve Tx: {shortHash(d.approveTxHash)}</button>}
                        {d.escrowTxHash && <button type="button" title={d.escrowTxHash} className="underline decoration-dotted" onClick={() => void copy(d.escrowTxHash!, "escrow tx hash")}>Escrow Tx: {shortHash(d.escrowTxHash)}</button>}
                        {d.escrowUid && <button type="button" title={d.escrowUid} className="underline decoration-dotted" onClick={() => void copy(d.escrowUid!, "escrow UID")}>UID: {shortHash(d.escrowUid)}</button>}
                        {d.reclaimTxHash && <button type="button" title={d.reclaimTxHash} className="underline decoration-dotted" onClick={() => void copy(d.reclaimTxHash!, "reclaim tx hash")}>Reclaim Tx: {shortHash(d.reclaimTxHash)}</button>}
                      </div>
                      <details className="text-[11px] text-sec">
                        <summary className="cursor-pointer">Cryptographic details</summary>
                        <div className="mt-1 space-y-0.5 font-mono-cloak" dir="ltr">
                          {d.escrowContract && <p>Contract: {d.escrowContract}</p>}
                          <p>Step A: {d.approvalDigestA}</p>
                          <p>Step B: {d.approvalDigestB}</p>
                        </div>
                      </details>
                    <div className="flex flex-wrap gap-2">
                      {d.stage === "demand" && !d.stepAApprovedAtUtc && (
                        <button className="cloak-btn-secondary" disabled={busy} onClick={() => void runAction("approve_step_a", { dealId: d.dealId, expectedDigestA: d.approvalDigestA }, () => setNotice("Compute terms confirmed."), true)}>Confirm Terms</button>
                      )}
                      {d.stage === "demand" && d.stepAApprovedAtUtc && (
                        live ? (
                          <button className="cloak-btn-primary" disabled={busy} onClick={() => void runAction("live_lock_escrow", { dealId: d.dealId, expectedDigestB: d.approvalDigestB }, () => setNotice(`Escrow broadcast for ${d.dealId}.`), true)}>Approve & Lock USDC</button>
                        ) : (
                          <button className="cloak-btn-primary" disabled={busy} onClick={() => void runAction("approve_step_b", { dealId: d.dealId, expectedDigestB: d.approvalDigestB, liveBroadcast: false }, () => setNotice(`Simulated escrow locked (${d.dealId}). No funds left your wallet.`), true)}>Approve & Lock Simulation</button>
                        )
                      )}
                      {live && (d.escrowTxHash || d.approveTxHash || d.reclaimTxHash) && (
                        <button className="cloak-btn-secondary" disabled={busy} onClick={() => void runAction<{ receipt: { status: string; txHash: string } }>("reconcile_onchain", { dealId: d.dealId }, (r) => setNotice(`Transaction ${r.receipt.txHash.slice(0, 12)}… is ${r.receipt.status}.`), true)}>Check Status</button>
                      )}
                      {d.stage === "fulfilled" && !live && (
                        <button className="cloak-btn-primary" disabled={busy} onClick={() => void runAction("settle_or_reclaim", { dealId: d.dealId, action: "settle" }, () => setNotice(`Simulated escrow settled.`), true)}>Settle Escrow</button>
                      )}
                      {(d.stage === "reclaimable" || d.stage === "disputed") && (
                        live ? (
                          <button className="cloak-btn-primary" disabled={busy || !d.escrowUid} onClick={() => void runAction("live_reclaim_escrow", { dealId: d.dealId }, () => setNotice(`Reclaim broadcast for ${d.dealId}.`), true)}>Reclaim USDC</button>
                        ) : (
                          <button className="cloak-btn-primary" disabled={busy} onClick={() => void runAction("settle_or_reclaim", { dealId: d.dealId, action: "reclaim" }, () => setNotice(`Simulated escrow reclaimed.`), true)}>Reclaim Full Escrow</button>
                        )
                      )}
                      <button className="cloak-btn-secondary" disabled={busy} onClick={() => void runAction<EphemeralNodeSpecDto>("ephemeral_node_spec", { dealId: d.dealId, modelId: "Qwen/Qwen3-32B-FP8", engine: "vllm" }, (spec) => setEphemeralSpec({ dealId: d.dealId, spec }))}>Private Node Setup</button>
                      <button className="cloak-btn-secondary" disabled={busy} onClick={() => void runAction<ShieldedFundingPlanDto>("shielded_funding_plan", { dealId: d.dealId }, (plan) => setFundingPlan({ dealId: d.dealId, plan }))}>Private Funding Plan</button>
                    </div>
                    {["escrowLocked", "arbiterCheck", "disputed"].includes(d.stage) && (
                      <div className="space-y-1.5 border-t border-subtle pt-2">
                        <textarea aria-label={`Hardware probe for ${d.dealId}`} rows={2} className="cloak-input w-full font-mono-cloak text-[11px]"
                          placeholder="Paste nvidia-smi --query-gpu=name,memory.total,ecc.mode.current --format=csv,noheader"
                          value={probe} onChange={(e) => setProbeByDeal((prev) => ({ ...prev, [d.dealId]: e.target.value }))} />
                        <div className="flex flex-wrap gap-2">
                          <button className="cloak-btn-primary" disabled={busy || !probe.trim()} onClick={() => void runAction<AlkahestDealDto>("verify_hardware", { dealId: d.dealId, rawText: probe }, (u) => setNotice(u.hardwareReport?.passed ? "Hardware verified. Proof and receipt ready to copy." : "Hardware mismatch — escrow eligible for reclaim."), true)}>Verify Hardware</button>
                          <button className="cloak-btn-secondary" onClick={() => void copy(guardedHardwareProbeCommand(d.reference, d.dealId), "hardware check command")}>Copy SSH Command</button>
                          <button className="cloak-btn-secondary" onClick={() => { const s = sampleHardwareProbe(d.gpu, d.gpuCount); setProbeByDeal((prev) => ({ ...prev, [d.dealId]: s.text })); }}>Try Valid {d.gpu}</button>
                          <button className="cloak-btn-secondary" onClick={() => setProbeByDeal((prev) => ({ ...prev, [d.dealId]: "NVIDIA L40S, 48 GiB, ECC Off" }))}>Try Spoofed GPU</button>
                        </div>
                      </div>
                    )}
                    {d.hardwareReport && (
                      <AlertBanner tone={d.hardwareReport.passed ? "ok" : "err"} title={d.hardwareReport.passed
                        ? `Hardware Verified: ${d.hardwareReport.deliveredCount} × ${d.hardwareReport.deliveredGpu} (${d.hardwareReport.deliveredVramGb} GB)`
                        : `Hardware Mismatch: ${d.hardwareReport.failureReasons.join("; ")}`} />
                    )}
                    {d.receipt && (
                      <div className="flex flex-wrap gap-2">
                        <button className="cloak-btn-secondary" onClick={() => void copy(d.receipt!.shareableMarkdown, "verification proof")}>Copy Proof</button>
                        <button className="cloak-btn-secondary" onClick={() => void copy(d.receipt!.receiptSha256, "receipt hash")}>Copy Receipt Hash</button>
                      </div>
                    )}
                    </SubtlePanel>
                  );
                })}
                {deals.length > 20 && (
                  <div className={row}>
                    <span className="text-[12px] text-sec tabular-nums">Showing {grouped(Math.min(dealsLimit, deals.length))} of {plural(deals.length, "deal")}</span>
                    <div className="flex gap-2">
                      {dealsLimit < deals.length && <button className="cloak-btn-secondary" onClick={() => setDealsLimit((n) => n + 20)}>Show more</button>}
                      {dealsLimit > 20 && <button className="cloak-btn-secondary" onClick={() => setDealsLimit(20)}>Show fewer</button>}
                    </div>
                  </div>
                )}
              </>}
            {ephemeralSpec && (
              <SubtlePanel className="space-y-1">
                <p className="font-semibold">Ephemeral {ephemeralSpec.spec.engine.toUpperCase()} Node · {ephemeralSpec.dealId}</p>
                <p className="text-[12px] text-sec">{ephemeralSpec.spec.transport} · Auto-teardown {ephemeralSpec.spec.leaseExpiresUtc}</p>
                {ephemeralSpec.spec.blockReason ? <AlertBanner tone="err" title={ephemeralSpec.spec.blockReason} /> : (
                  <><pre className="overflow-x-auto font-mono-cloak text-[11px]">{ephemeralSpec.spec.launchCommand}</pre>
                    <button className="cloak-btn-secondary" onClick={() => void copy(ephemeralSpec.spec.launchCommand, "launch command")}>Copy Launch Command</button></>
                )}
              </SubtlePanel>
            )}
            {fundingPlan && (
              <SubtlePanel className="space-y-1">
                <p className="font-semibold">Shielded Funding Plan · {fundingPlan.dealId}</p>
                <p className="text-[12px] text-sec">{fundingPlan.plan.privacyRail} · {fundingPlan.plan.ephemeralBuyerNote}</p>
                <p className="font-mono-cloak text-[11px]">{fundingPlan.plan.exactU256Hex}</p>
              </SubtlePanel>
            )}
          </SectionCard>
          <SectionCard title="Local quote review">
            {selected && !selected.reason ? <>
              <QuoteSummary quote={selected} />
              <p dir="auto" className="text-sec">{unknowns}</p>
              <div className="flex flex-wrap gap-2">{prepare}{market}
                <button className="cloak-btn-secondary" onClick={() => edit({ review: null })}>Clear review</button></div>
            </> : <>
              <p dir="auto">{selected ? "Row " + selected.id + " is excluded: " + selected.reason
                : draft.review ? "Row " + draft.review + " is no longer in your quotes."
                  : "No quote under review. Choose a matching quote in Market."}</p>
              <div className="flex flex-wrap gap-2">{market}
                {draft.review && <button className="cloak-btn-secondary" onClick={() => edit({ review: null })}>Clear review</button>}</div>
            </>}
          </SectionCard>
        </>}
        {draft.tab === "Sell" && <SectionCard title="Local gross estimate" subtitle="Estimate only · Does not publish a listing or offer capacity">
          <div className={fields}>
            {numberField("floor", "Minimum VM price (USD/hour)", "3.50")}
            {numberField("sellHours", "Fixed term (hours)", "24")}
          </div>
          <p dir="ltr" className="tabular-nums">{rate && validHours(draft.sellHours)
            ? usd(rate * Number(draft.sellHours)) + " gross before power, idle time and fees"
            : "Enter a positive hourly price with up to two decimals and 1–9,999 whole hours."}</p>
        </SectionCard>}
        {draft.tab === "Agents & activity" && <>
          <SectionCard title="Coding Agents" subtitle="Agents can compare offers and draft escrow proposals. Only you can approve spend.">
            <p className="font-mono-cloak text-[12px] text-sec">http://127.0.0.1:{state.doorPort}/v1/context/mcp</p>
            <div className="flex flex-wrap gap-1.5">
              {MCP_TOOLS.map((t) => <code key={t} className="rounded bg-subtle px-2 py-0.5 font-mono-cloak text-[11px]">{t}</code>)}
            </div>
            <button className="cloak-btn-primary" onClick={() => void copy(AGENT_PROMPT, "agent prompt")}>Copy Agent Prompt</button>
          </SectionCard>
          <SectionCard title={pendingProps.length ? `Pending Proposals (${grouped(pendingProps.length)})` : "Pending Proposals"}>
            {pendingProps.length === 0 ? <p className="text-sec">No pending proposals from connected agents.</p>
              : <>
                {pendingProps.slice(0, proposalsLimit).map((p) => (
                  <SubtlePanel key={p.proposalId} className="space-y-1.5">
                    <div className={row}>
                      <span className="min-w-0 font-semibold"><bdi>{cleanDisplay(p.callerLabel) ?? "Connected Agent"}</bdi> → <bdi>{cleanDisplay(p.reference) ?? "Offer"}</bdi></span>
                      <span className="shrink-0 whitespace-nowrap font-semibold tabular-nums">{usd(p.totalCents)}</span>
                    </div>
                    <p className="text-[12px] text-sec tabular-nums">{grouped(p.gpuCount)} × {p.gpu} · {grouped(p.hours)} h{cleanDisplay(p.rationale) ? ` · ${p.rationale}` : ""}</p>
                    <div className="flex flex-wrap gap-2">
                      <button className="cloak-btn-primary" disabled={busy} onClick={() => void runAction("resolve_proposal", { proposalId: p.proposalId, approve: true }, () => { setNotice("Proposal staged in simulation mode in Deals."); show("My deals"); }, true)}>Review & Stage</button>
                      <button className="cloak-btn-secondary" disabled={busy} onClick={() => void runAction("resolve_proposal", { proposalId: p.proposalId, approve: false }, () => setNotice("Proposal declined."), true)}>Decline</button>
                    </div>
                  </SubtlePanel>
                ))}
                {pendingProps.length > 20 && (
                  <div className={row}>
                    <span className="text-[12px] text-sec tabular-nums">Showing {grouped(Math.min(proposalsLimit, pendingProps.length))} of {plural(pendingProps.length, "proposal")}</span>
                    <div className="flex gap-2">
                      {proposalsLimit < pendingProps.length && <button className="cloak-btn-secondary" onClick={() => setProposalsLimit((n) => n + 20)}>Show more</button>}
                      {proposalsLimit > 20 && <button className="cloak-btn-secondary" onClick={() => setProposalsLimit(20)}>Show fewer</button>}
                    </div>
                  </div>
                )}
              </>}
          </SectionCard>
          <SectionCard title="Bounty Margin" subtitle="Keep compute costs under 60% of a bounty payout">
            <div className={fields}>
              <label className={label}>Bounty payout (USD)<input className="cloak-input tabular-nums" dir="ltr" value={bountyPayout} onChange={(e) => setBountyPayout(e.target.value)} /></label>
              <label className={label}>Compute cap (USD)<input className="cloak-input tabular-nums" dir="ltr" value={bountyCompute} onChange={(e) => setBountyCompute(e.target.value)} /></label>
            </div>
            <button className="cloak-btn-secondary" disabled={busy} onClick={() => {
              const p = cents(bountyPayout);
              const c = cents(bountyCompute);
              if (!p || c === null) { setNotice("Enter valid USD amounts."); return; }
              void runAction<BountyMarginReportDto>("check_bounty_margin", { bountyId: "regents-bounty", bountyPayoutCents: p, computeCostCents: c }, setBountyMargin);
            }}>Check Margin</button>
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
