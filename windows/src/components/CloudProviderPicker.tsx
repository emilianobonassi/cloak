import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Check, ChevronDown, Laptop, Lock } from "lucide-react";
import {
  routeAllowedInProfile, type AppStateSnapshot, type ChainBalanceSummaryDto, type DoorRoute,
  type OrbioSuiteStatusDto, type Phase3RuntimeStatusDto, type ProviderCredentialsStatusDto, type VeniceCreditBalanceDto,
} from "../types/cloak";
import { cloakIpc } from "../lib/ipc";
import { useDismissOnOutsideOrEscape } from "../lib/hooks";
import type { CloudProviderTab } from "../lib/navigation";
import { CLOUD_PROVIDERS, evaluateCloudProviderState, type OgOpgLite, type OgStatusLite } from "../lib/cloudPickerState";
import { CloudProviderLogo } from "./ProviderLogos";

const SHOW_CREDITS_KEY = "sh.regents.cloak.pickerShowCredits";
const readShowCredits = () => {
  try { return window.localStorage.getItem(SHOW_CREDITS_KEY) === "true"; } catch { return false; }
};

const ROW_CLS = "flex items-center gap-2 rounded-[8px] px-2 py-1.5 transition-colors";
const GROUP_HDR = "px-2 text-[10.5px] font-semibold uppercase tracking-wide text-muted";
const CFG_BTN =
  "shrink-0 rounded-[6px] border border-strong bg-card px-2 py-0.5 text-[11px] font-medium text-ink " +
  "shadow-xs cursor-pointer transition-opacity opacity-0 pointer-events-none group-hover:opacity-100 " +
  "group-hover:pointer-events-auto focus-visible:opacity-100 " +
  "focus-visible:pointer-events-auto hover:bg-hover";
const TRIGGER_CLS =
  "inline-flex h-[32px] max-w-[260px] items-center gap-2 rounded-[7px] border border-strong bg-card " +
  "px-2.5 text-[12px] font-medium text-ink cursor-pointer transition-colors hover:bg-hover";
const MENU_CLS =
  "absolute start-0 top-full z-50 mt-1.5 w-[392px] max-w-[calc(100vw-2rem)] " +
  "max-h-[min(560px,calc(100vh-140px))] overflow-y-auto rounded-[12px] border border-strong " +
  "bg-card p-2.5 shadow-[var(--shadow-float)] space-y-2.5";
const ROW_BTN_CLS =
  "flex min-w-0 flex-1 items-center gap-2 text-left cursor-pointer " +
  "disabled:opacity-45 disabled:cursor-not-allowed";
const SWITCH_CLS =
  "relative inline-flex h-[18px] w-[32px] shrink-0 items-center rounded-full " +
  "transition-colors cursor-pointer";
const ReadyDot = ({ ready, title, label }: { ready: boolean; title?: string; label?: string }) => (
  <span title={title} aria-hidden={label ? undefined : true} aria-label={label}
    className={`h-[7px] w-[7px] shrink-0 rounded-full ${ready ? "bg-ok" : "bg-warn"}`} />
);

export function CloudProviderPicker({
  state, route, chatStarted, switchesHere, tempoAvailable, credentialsStatus, phase3Status,
  onSelectRoute, onConfigureProvider, onOpenLocalModels,
}: {
  state: AppStateSnapshot; route: DoorRoute; chatStarted: boolean;
  switchesHere: (target: DoorRoute) => boolean; tempoAvailable: boolean;
  credentialsStatus: ProviderCredentialsStatusDto | null; phase3Status: Phase3RuntimeStatusDto | null;
  onSelectRoute: (target: DoorRoute) => void;
  onConfigureProvider: (tab: CloudProviderTab) => void; onOpenLocalModels: () => void;
}) {
  const [open, setOpen] = useState(false), [showCredits, setShowCredits] = useState(readShowCredits);
  const [balances, setBalances] = useState<ChainBalanceSummaryDto | null>(null);
  const [veniceCredit, setVeniceCredit] = useState<VeniceCreditBalanceDto | null>(null);
  const [orbio, setOrbio] = useState<OrbioSuiteStatusDto | null>(null);
  const [og, setOg] = useState<OgStatusLite | null>(null);
  const [ogOpg, setOgOpg] = useState<OgOpgLite | null>(null);
  const containerRef = useRef<HTMLDivElement | null>(null);
  const metaSeqRef = useRef(0);
  const allowsCloud = state.securityProfile !== "localOnly";
  const isPrivateCloud = state.securityProfile === "privateCloud";

  const refreshCloudMeta = useCallback(async (includeBalances: boolean) => {
    if (!allowsCloud) return;
    const seq = ++metaSeqRef.current;
    if (isPrivateCloud) {
      const [o, ogSt] = await Promise.all([
        cloakIpc.orbioAction<OrbioSuiteStatusDto>("status").catch(() => null),
        cloakIpc.opengradientAction<OgStatusLite>("status").catch(() => null),
      ]);
      if (metaSeqRef.current !== seq) return;
      if (o) setOrbio(o);
      if (ogSt) {
        setOg(ogSt);
        if (includeBalances && ogSt.walletAddress) {
          void cloakIpc.opengradientAction<OgOpgLite>("opg_status").then((v) => { if (metaSeqRef.current === seq) setOgOpg(v); }, () => {});
        }
      }
    }
    if (!includeBalances) return;
    const canVenice = state.securityProfile === "privateCloud"
      && (state.walletTermsAccepted || Boolean(credentialsStatus?.hasVeniceKey));
    const [bal, vc] = await Promise.all([
      state.walletTermsAccepted ? cloakIpc.getWalletBalances().catch(() => null) : Promise.resolve(null),
      canVenice ? cloakIpc.getVeniceCreditBalance().catch(() => null) : Promise.resolve(null),
    ]);
    if (metaSeqRef.current !== seq) return;
    if (bal) setBalances(bal);
    if (vc) setVeniceCredit(vc);
  }, [allowsCloud, isPrivateCloud, state.walletTermsAccepted, credentialsStatus?.hasVeniceKey]);

  useEffect(() => { if (open) void refreshCloudMeta(showCredits); }, [open, showCredits, refreshCloudMeta]);
  useDismissOnOutsideOrEscape(open, containerRef, () => setOpen(false));

  const toggleShowCredits = () => {
    const next = !showCredits;
    try { window.localStorage.setItem(SHOW_CREDITS_KEY, String(next)); } catch { /* ignore */ }
    setShowCredits(next);
  };
  const closeThen = (fn: () => void) => () => { setOpen(false); fn(); };

  const providers = useMemo(() => CLOUD_PROVIDERS
    .filter((p) => (p.route !== "tempo" || tempoAvailable) && routeAllowedInProfile(p.route, state.securityProfile))
    .map((provider) => ({
      provider,
      item: evaluateCloudProviderState(provider.route, {
        state, credentialsStatus, phase3Status, balances, veniceCredit, orbio, og, ogOpg, showCredits,
      }),
    })), [tempoAvailable, state, credentialsStatus, phase3Status, balances, veniceCredit, orbio, og, ogOpg, showCredits]);
  const privateGroup = useMemo(() => providers.filter(({ provider }) => provider.group === "private"), [providers]);
  const otherGroup = useMemo(() => providers.filter(({ provider }) => provider.group === "other"), [providers]);
  const activeMeta = useMemo(() => CLOUD_PROVIDERS.find((p) => p.route === route), [route]);
  const activeState = useMemo(() => providers.find(({ provider }) => provider.route === route)?.item, [providers, route]);

  const renderProviderRow = ({ provider: p, item }: (typeof providers)[number]) => {
    const selected = route === p.route;
    const disabled =
      p.route === "zkapi" && (state.platform === "linux" || phase3Status?.zkapiSupported === false);
    const opensChat = chatStarted && !selected && !switchesHere(p.route);
    const nameCls = `block truncate text-[12.5px] leading-tight text-ink ${
      selected ? "font-semibold" : "font-medium"
    }`;
    const creditCls = `shrink-0 text-[11px] font-medium tabular-nums ${
      item.isReady ? "text-sec" : "text-warn"
    }`;
    return (
      <div key={p.route} className={`group ${ROW_CLS} ${selected ? "bg-active" : "hover:bg-hover"}`}>
        <button type="button" disabled={disabled} onClick={closeThen(() => onSelectRoute(p.route))}
          title={disabled ? item.detail : opensChat ? "Opens a new chat" : item.detail}
          className={ROW_BTN_CLS}>
          <span className="inline-flex h-[18px] w-[18px] shrink-0 items-center justify-center text-ink">
            <CloudProviderLogo id={p.tab} className="h-[15px] w-[15px]" />
          </span>
          <span className="min-w-0 flex-1">
            <span className={nameCls}>{p.title}</span>
            <span className="block truncate text-[10.5px] leading-tight text-muted">{p.subtitle(state)}</span>
          </span>
        </button>
        {showCredits && <span title={item.detail} className={creditCls}>{item.creditsText}</span>}
        <button type="button" title={`Configure ${p.title} in Cloud AI`} className={CFG_BTN}
          onClick={(e) => { e.stopPropagation(); setOpen(false); onConfigureProvider(p.tab); }}>
          {item.actionLabel}
        </button>
        <ReadyDot ready={item.isReady} title={item.detail}
          label={item.isReady ? `${p.title}: ready` : `${p.title}: needs setup`} />
        {selected && <Check aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-cta" />}
      </div>
    );
  };

  return (
    <div ref={containerRef} className="relative flex items-center gap-1.5" role="group" aria-label="Chat execution route">
      <button type="button" aria-haspopup="menu" aria-expanded={open}
        onClick={() => setOpen((v) => !v)} className={TRIGGER_CLS}>
        {activeMeta ? <CloudProviderLogo id={activeMeta.tab} className="h-3.5 w-3.5 shrink-0" />
          : <Laptop aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-ok" />}
        <span className="truncate">{activeMeta ? activeMeta.title : "Local AI"}</span>
        {activeState && <ReadyDot ready={activeState.isReady} />}
        <ChevronDown aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-muted" />
      </button>

      {open && (
        <div role="dialog" aria-label="Choose chat provider" className={MENU_CLS}>
          {allowsCloud && (
            <div className="flex items-center justify-between gap-2 border-b border-hairline pb-2 px-1">
              <span className="text-[11px] font-semibold uppercase tracking-wide text-muted">
                Models &amp; Providers
              </span>
              <label className="inline-flex items-center gap-2 text-[11.5px] font-medium text-sec cursor-pointer select-none">
                <span>Show Credits</span>
                <button type="button" role="switch" aria-checked={showCredits} onClick={toggleShowCredits}
                  className={`${SWITCH_CLS} ${showCredits ? "bg-cta" : "bg-hover border border-strong"}`}>
                  <span className={`inline-block h-[14px] w-[14px] rounded-full bg-card shadow-xs transition-transform ${showCredits ? "translate-x-[15px]" : "translate-x-[1px]"}`} />
                </button>
              </label>
            </div>
          )}

          <button type="button" onClick={closeThen(() => onSelectRoute("local"))}
            className={`w-full text-left cursor-pointer ${ROW_CLS} ${
              route === "local" ? "bg-active" : "hover:bg-hover"
            }`}>
            <Laptop aria-hidden="true" className="h-4 w-4 shrink-0 text-ink" />
            <span className="min-w-0 flex-1">
              <span className="block truncate text-[12.5px] font-medium text-ink">Local AI</span>
              <span dir="auto" className="block text-[10.5px] text-muted">
                {state.localServerUrl
                  ? "This server may forward requests."
                  : "Built-in model on this PC · $0 offline"}
              </span>
            </span>
            {route === "local" && <Check aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-cta" />}
          </button>

          <div className="border-t border-hairline pt-2 space-y-1">
            <p className={GROUP_HDR}>Private Cloud &amp; zkAPI</p>
            {!allowsCloud ? (
              <div className="flex items-center gap-2 px-2 py-1.5 text-[11.5px] text-sec">
                <Lock aria-hidden="true" className="h-3.5 w-3.5 shrink-0" />
                <span>Cloud routes are off with the Local only profile.</span>
              </div>
            ) : (
              <>
                {privateGroup.map(renderProviderRow)}
                {otherGroup.length > 0 && (
                  <div className="pt-1.5 space-y-1">
                    <p className={GROUP_HDR}>Other Cloud Providers</p>
                    {otherGroup.map(renderProviderRow)}
                  </div>
                )}
              </>
            )}
          </div>

          <div className="flex items-center justify-between gap-2 border-t border-hairline pt-2 px-1 text-[11.5px]">
            <button type="button" onClick={closeThen(onOpenLocalModels)}
              className="text-info hover:underline cursor-pointer">Local Models…</button>
            {allowsCloud && (
              <button type="button" onClick={closeThen(() => onConfigureProvider("wallets"))}
                className="text-info hover:underline cursor-pointer">Cloud AI…</button>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
