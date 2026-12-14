import { useEffect, useRef, useState } from "react";
import { ArrowLeftRight, Clock, Eye, RefreshCw, ShieldCheck } from "lucide-react";
import { BRIDGE_ASSET_META, formatRelativeTime, type BridgeAsset, type BridgeQuoteDto, type BridgeTransferRecordDto, type ChainBalanceSummaryDto, type SecurityProfile } from "../types/cloak";
import { cloakIpc, plural } from "../lib/ipc";
import { formatCountdown, formatInt } from "../lib/format";
import { useAsyncAction, useKeyedAsync } from "../lib/hooks";
import { Modal, StatusPill } from "./Controls";
import { InlineTorBanner } from "./NetworkTrafficSigil";
import { AlertBanner, ConfirmActionBar, CopyableField, FormRow, KvList, MetricStrip, PresetChips, SubtlePanel, TechnicalErrorBanner, useQuoteCountdown } from "./primitives";

const ASSETS: BridgeAsset[] = ["arcUSDC", "baseUSDC", "tempoUSDCe", "ethereumETH"];
const ORIGIN_ASSETS: BridgeAsset[] = ["arcUSDC", "baseUSDC", "tempoUSDCe"];
const CHAIN_ID: Record<BridgeAsset, string> = { arcUSDC: "arc", baseUSDC: "base", tempoUSDCe: "tempo", ethereumETH: "ethereum" };

export function BridgeModal({ open, securityProfile, balances, torRequired = false, torRunning = true, torStarting = false, onStartTor, onOpenConnections, onClose, onBalancesChanged, onAnnounce }: {
  open: boolean; securityProfile: SecurityProfile; balances: ChainBalanceSummaryDto | null; torRequired?: boolean; torRunning?: boolean; torStarting?: boolean; onStartTor?: () => void; onOpenConnections?: () => void; onClose: () => void; onBalancesChanged: () => Promise<void>; onAnnounce: (msg: string) => void;
}) {
  const [f, setF] = useState({ origin: "arcUSDC" as BridgeAsset, dest: "baseUSDC" as BridgeAsset, amt: "5", custom: false, rcpt: "" });
  const [quoted, setQuoted] = useState<{ quote: BridgeQuoteDto; origin: BridgeAsset; destination: BridgeAsset; amountText: string; customRecipient: string | null } | null>(null);
  const [quoteExpUnix, setQuoteExpUnix] = useState<number | null>(null), [records, setRecords] = useState<BridgeTransferRecordDto[]>([]), [showAll, setShowAll] = useState(false), [success, setSuccess] = useState<string | null>(null);
  const quoteSeqRef = useRef(0), quote = quoted?.quote ?? null;
  const refreshAct = useKeyedAsync();
  const { secondsLeft } = useQuoteCountdown(quoteExpUnix ?? undefined), quoteExpired = Boolean(quote && quoteExpUnix !== null && secondsLeft <= 0);

  const quoteAct = useAsyncAction(async () => {
    const seq = ++quoteSeqRef.current, params = { origin: f.origin, destination: f.dest, amountText: f.amt.trim(), customRecipient: f.custom ? f.rcpt.trim() : null };
    setSuccess(null); setQuoted(null); setQuoteExpUnix(null);
    const q = await cloakIpc.quoteChainBridge(params);
    if (quoteSeqRef.current !== seq) return;
    setQuoted({ quote: q, ...params }); setQuoteExpUnix(Math.floor(Date.now() / 1000) + 60);
  });
  const execAct = useAsyncAction(async () => {
    if (!quoted || quoteExpired || (quoteExpUnix !== null && Math.floor(Date.now() / 1000) >= quoteExpUnix)) return;
    setSuccess(null);
    const rec = await cloakIpc.executeChainBridge({ requestId: quoted.quote.requestId, origin: quoted.origin, destination: quoted.destination, amountText: quoted.amountText, customRecipient: quoted.customRecipient });
    quoteSeqRef.current += 1; setQuoted(null); setQuoteExpUnix(null); setSuccess(rec.summary); setRecords((p) => [rec, ...p.filter((r) => r.requestId !== rec.requestId)]);
    await onBalancesChanged(); onAnnounce(rec.summary);
  });

  const invalidateQuote = () => { quoteSeqRef.current += 1; setQuoted(null); setQuoteExpUnix(null); };
  const clear = () => { invalidateQuote(); setSuccess(null); quoteAct.clearError(); execAct.clearError(); refreshAct.clearError(); };
  useEffect(() => { if (open) { clear(); void cloakIpc.listBridgeTransfers().then(setRecords).catch(() => setRecords([])); } }, [open]);

  const originMeta = BRIDGE_ASSET_META[f.origin], destMeta = BRIDGE_ASSET_META[f.dest];
  const originRow = balances?.chains.find((c) => c.id === CHAIN_ID[f.origin]), destRow = balances?.chains.find((c) => c.id === CHAIN_ID[f.dest]);
  const amtNum = Number.parseFloat(f.amt.trim().replace(/[$,]/g, "")), validAmt = Number.isFinite(amtNum) && amtNum > 0;
  const availMatch = originRow?.amountText?.match(/[\d,]+(?:\.\d+)?/), availNum = availMatch ? Number.parseFloat(availMatch[0].replaceAll(",", "")) : NaN;
  const overAvail = Boolean(originRow && !originRow.unavailable && Number.isFinite(availNum) && validAmt && amtNum > availNum);
  const badCustom = f.custom && !/^0x[0-9a-fA-F]{40}$/.test(f.rcpt.trim());
  const missingOrigin = Boolean(originRow && !originRow.address);
  const needsTorBanner = (torRequired || f.origin === "ethereumETH" || f.dest === "ethereumETH") && !torRunning;
  const quoteBlockedReason = needsTorBanner ? "Start Tor before quoting or bridging over Tor." : f.origin === f.dest ? "Origin and destination must differ." : missingOrigin ? `Create your ${originMeta.shortLabel} wallet first.` : !validAmt ? "Enter an amount greater than 0." : overAvail ? `Amount exceeds available ${originMeta.shortLabel} balance (${originRow?.amountText}).` : badCustom ? "Enter a valid 42-character 0x recipient address." : null;
  const setPair = (origin: BridgeAsset, dest: BridgeAsset) => { setF((p) => ({ ...p, origin, dest, amt: BRIDGE_ASSET_META[origin].presets[0] })); clear(); };

  return (
    <Modal open={open} title="Bridge" subtitle="Move funds between Arc USDC, Venice Base USDC, Boundless Tempo USDC.e, and zkAPI ETH." onClose={onClose} maxWidth="max-w-[620px]">
      {securityProfile !== "privateCloud" ? <AlertBanner tone="warn" role="status" actions={onOpenConnections ? <button type="button" className="cloak-btn-secondary" onClick={() => { onClose(); onOpenConnections(); }}>Open Connections</button> : undefined}><p>Bridging needs <strong>Allowed connections</strong> set to <strong>Cloud allowed</strong> in Settings.</p></AlertBanner> : (
        <div className="space-y-4">
          <form onSubmit={(e) => { e.preventDefault(); if (!quoteAct.busy && !execAct.busy && quoteBlockedReason === null) void quoteAct.run(); }} className="space-y-3.5">
            <div className="grid grid-cols-1 sm:grid-cols-[1fr_auto_1fr] items-end gap-2">
              <FormRow label="From" htmlFor="bridge-origin" className="min-w-0">
                <select id="bridge-origin" value={f.origin} className="cloak-input w-full" onChange={(e) => { const n = e.target.value as BridgeAsset; setPair(n, n === f.dest ? (ASSETS.find((a) => a !== n) ?? "baseUSDC") : f.dest); }}>{ORIGIN_ASSETS.map((a) => <option key={a} value={a}>{BRIDGE_ASSET_META[a].displayName}</option>)}</select>
              </FormRow>
              <button type="button" disabled={f.dest === "ethereumETH"} onClick={() => { if (f.dest !== "ethereumETH") setPair(f.dest, f.origin); }} aria-label="Swap source and destination chains" title={f.dest === "ethereumETH" ? "Ethereum ETH is destination-only here" : "Swap chains"} className="cloak-btn-secondary inline-flex h-[34px] w-[34px] items-center justify-center p-0 disabled:opacity-45"><ArrowLeftRight aria-hidden="true" className="h-3.5 w-3.5" /></button>
              <FormRow label="To" htmlFor="bridge-destination" className="min-w-0">
                <select id="bridge-destination" value={f.dest} className="cloak-input w-full" onChange={(e) => { setF((p) => ({ ...p, dest: e.target.value as BridgeAsset })); clear(); }}>{ASSETS.filter((a) => a !== f.origin).map((a) => <option key={a} value={a}>{BRIDGE_ASSET_META[a].displayName}</option>)}</select>
              </FormRow>
            </div>
            {needsTorBanner && onStartTor && <InlineTorBanner message="Tor routing is required for this bridge route, but Tor is currently stopped." running={torRunning} starting={torStarting} onStart={onStartTor} />}
            {(f.origin === "arcUSDC" || f.dest === "arcUSDC") && <AlertBanner tone="warn" icon={<Eye aria-hidden="true" className="h-3.5 w-3.5" />}><p><strong>Public ledger.</strong> Arc&apos;s private transfers are not live yet. Anyone can see this transfer and this wallet&apos;s balance.</p></AlertBanner>}
            <SubtlePanel className="px-3 py-2.5"><KvList rows={[{ label: `Available on ${originMeta.shortLabel}`, value: originRow?.amountText ?? "Refresh to read" }, { label: "Origin gas", value: <span className={f.origin === "baseUSDC" ? "text-ok" : "text-sec"}>{originMeta.gasSummary}</span> }]} /></SubtlePanel>
            <FormRow label={`Amount (${originMeta.symbol})`} htmlFor="bridge-amount" actions={<PresetChips options={originMeta.presets} selected={f.amt} format={(p) => (originMeta.isUsdStablecoin ? `$${p}` : `${p} ETH`)} onSelect={(amt) => { setF((p) => ({ ...p, amt })); invalidateQuote(); }} />}>
              <input id="bridge-amount" type="text" inputMode="decimal" value={f.amt} onChange={(e) => { setF((p) => ({ ...p, amt: e.target.value })); invalidateQuote(); }} placeholder={originMeta.presets[0]} className="cloak-input font-mono-cloak tabular-nums w-full" />
            </FormRow>
            <div className="space-y-2">
              <label className="inline-flex items-center gap-2 text-[12px] cursor-pointer"><input type="checkbox" checked={f.custom} onChange={(e) => { setF((p) => ({ ...p, custom: e.target.checked })); invalidateQuote(); }} /><span>Send to another address</span></label>
              {f.custom ? <input type="text" aria-label="Recipient address" value={f.rcpt} onChange={(e) => { setF((p) => ({ ...p, rcpt: e.target.value })); invalidateQuote(); }} placeholder="0x…" className="cloak-input font-mono-cloak w-full" />
                : destRow?.address ? <CopyableField label={`Destination (${destMeta.shortLabel})`} value={destRow.address} onAnnounce={onAnnounce} /> : <p className="text-[11.5px] text-muted">Destination ({destMeta.shortLabel}): Your Cloak wallet</p>}
            </div>
            {quoteBlockedReason && <p className="text-[11.5px] text-warn">{quoteBlockedReason}</p>}
            <div className="flex justify-end"><button type="submit" disabled={quoteAct.busy || execAct.busy || quoteBlockedReason !== null} title={quoteBlockedReason ?? undefined} className="cloak-btn-primary inline-flex items-center gap-1.5"><RefreshCw aria-hidden="true" className={`h-3.5 w-3.5 ${quoteAct.busy ? "animate-spin" : ""}`} />{quoteAct.busy ? "Fetching Quote…" : "Get Quote"}</button></div>
          </form>

          {quote && (
            <div className="rounded-[9px] bg-subtle border border-strong p-4 space-y-3">
              <div className="flex flex-wrap items-center justify-between gap-2"><h3 className="text-[13.5px] font-semibold">Quote</h3><div className="flex items-center gap-2">{quote.gaslessPermit && <span className="text-[11.5px] font-medium text-ok">No gas fee</span>}<StatusPill tone={quoteExpired ? "red" : "neutral"} icon={<Clock aria-hidden="true" className="h-3 w-3" />}>{quoteExpired ? "Expired — re-quote" : `Expires in ${secondsLeft}s`}</StatusPill></div></div>
              <MetricStrip cols="grid-cols-1 sm:grid-cols-2" items={[{ label: "You send", value: `${quote.amountInFormatted} ${quote.amountInSymbol}` }, { label: "Estimated receive", value: `${quote.amountOutFormatted} ${quote.amountOutSymbol}` }, { label: "Relay fee + est. gas", value: `${quote.feeUsd}${quote.gaslessPermit ? " (gasless)" : " + origin gas"}` }, { label: "Estimated arrival", value: `~${formatCountdown(quote.etaSeconds)}` }]} />
              <CopyableField label="Deposit address" value={quote.depositAddress} onAnnounce={onAnnounce} />
              <AlertBanner tone="neutral"><p>{quote.privacyNotice}</p>{quote.circleNote && <p className="text-muted">{quote.circleNote}</p>}</AlertBanner>
              <ConfirmActionBar cancelLabel="Discard" confirmLabel={quoteExpired ? "Quote Expired" : "Confirm & Bridge"} busyLabel="Bridging…" busy={execAct.busy} disabled={quoteExpired} onCancel={invalidateQuote} onConfirm={() => void execAct.run()} left={<span className="inline-flex items-center gap-1 text-[11.5px] text-sec"><ShieldCheck aria-hidden="true" className="h-3.5 w-3.5 text-ok" />Verified route</span>} />
            </div>
          )}
          <TechnicalErrorBanner error={execAct.error ?? quoteAct.error ?? refreshAct.error} />
          {success && <AlertBanner tone="ok" role="status"><span>{success}</span></AlertBanner>}

          {records.length > 0 && (
            <div className="space-y-2 pt-1">
              <div className="flex items-center justify-between gap-2"><h3 className="text-[12.5px] font-semibold">Transfers ({plural(records.length, "transfer", "transfers")})</h3>{records.length > 6 && <button type="button" className="text-[11.5px] underline cursor-pointer text-sec" onClick={() => setShowAll((v) => !v)}>{showAll ? "Show recent (6)" : `Show all (${formatInt(records.length)})`}</button>}</div>
              <div className="divide-y divide-hairline rounded-[8px] border border-hairline bg-subtle">
                {(showAll ? records : records.slice(0, 6)).map((rec) => {
                  const sub = `${BRIDGE_ASSET_META[rec.origin].shortLabel} → ${BRIDGE_ASSET_META[rec.destination].shortLabel} · Fee ${rec.feeUsd} · ${formatRelativeTime(rec.updatedAt)}`;
                  return (
                    <div key={rec.requestId} className="flex flex-wrap items-center justify-between gap-2 px-3 py-2 text-[12px]">
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-1.5 tabular-nums"><span className="font-medium">{rec.amountInFormatted} {rec.amountInSymbol} → {rec.amountOutFormatted} {rec.amountOutSymbol}</span><StatusPill tone={rec.status === "completed" ? "green" : rec.status === "failed" ? "red" : "amber"}>{rec.status ? rec.status[0].toUpperCase() + rec.status.slice(1) : ""}</StatusPill></div>
                        <p className="text-[11px] truncate text-muted" title={sub}>{sub}</p>
                      </div>
                      <button type="button" disabled={refreshAct.isBusy(rec.requestId)} className="cloak-btn-secondary py-1 px-2 text-[11.5px]" onClick={() => void refreshAct.run(rec.requestId, async () => { const u = await cloakIpc.refreshBridgeTransferStatus(rec.requestId); setRecords((p) => p.map((r) => (r.requestId === rec.requestId ? u : r))); if (u.status === "completed") await onBalancesChanged(); onAnnounce(`Transfer ${u.status}: ${u.summary}`); })}>{refreshAct.isBusy(rec.requestId) ? "Checking…" : "Check"}</button>
                    </div>
                  );
                })}
              </div>
            </div>
          )}
          <div className="flex items-center justify-between pt-2 text-[11.5px] border-t border-hairline text-muted"><span>Powered by Relay · 1–5s settlement</span><button type="button" onClick={onClose} className="cloak-btn-secondary">Done</button></div>
        </div>
      )}
    </Modal>
  );
}
