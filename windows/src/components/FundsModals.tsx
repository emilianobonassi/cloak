import { useEffect, useRef, useState, type ReactNode } from "react";
import { Eye, EyeOff } from "lucide-react";
import { VAULT_WALLET_KIND_META, dollarsToCents, ethExact, ethText, ethTextGwei, exactUsd, parseArcUsd, parseDepositDollars, parseTopUpUsd, weiFromEth, zkapiBand, zkapiConfirmBlock, zkapiQuoteDollars, type AppStateSnapshot, type ArcBridges, type ChainBalanceSummaryDto, type Stop, type VaultWalletDto, type VeniceCreditBalanceDto, type VeniceTopUpGuard, type ZkApiQuote, type ZkApiRoute, type ZkApiWalletStatusDto, type ZkApiWithdrawalFee } from "../types/cloak";
import { errText, formatCountdown, formatDateTime, shortMiddle } from "../lib/format";
import { useAsyncAction, useGuardedAsync, useKeyedAsync, useNotifiedAction, usePolling, useQuoteCountdown } from "../lib/hooks";
import { cloakIpc } from "../lib/ipc";
import { isNonZeroEvmAddress, isValidEvmAddress } from "../lib/shieldedWallet";
import { ConfirmModal, Disclosure, HoldToConfirmButton, Modal, SegmentedControl, StatusPill } from "./Controls";
import { AlertBanner, ConfirmActionBar, CopyButton, FormRow, ItemRow, KvList, MetricStrip, QrCodeSvg, RefreshButton, StatusNote, SubtlePanel, ToggleRow, UncertainPaymentBanner } from "./primitives";
import { AmountPresetRow, OperatingWalletCard } from "./WalletPrimitives";

interface Confirmation { title: string; message: string; confirmLabel: string; onConfirm: () => void; }
const shortHash = (h: string) => shortMiddle(h, 10, 4), optHash = (h?: string | null) => (h ? shortHash(h) : "");
const usd = (micros: number) => dollarsToCents(micros / 1_000_000), USD_PRESETS = ["5", "10", "20"] as const;
const ReviewCard = ({ rows, children }: { rows: Parameters<typeof KvList>[0]["rows"]; children: ReactNode }) => <div className="space-y-1.5 rounded-[7px] bg-card border border-strong p-2.5"><KvList rows={rows} />{children}</div>;
const StackPane = ({ show, className = "", children }: { show: boolean; className?: string; children: ReactNode }) => <div className={`[grid-area:1/1] ${className} ${show ? "" : "invisible"}`} inert={!show}>{children}</div>;
const RowAction = ({ left, block, label, primary = false, disabled, title, onClick }: { left?: string | null; block?: string | null; label: string; primary?: boolean; disabled?: boolean; title?: string; onClick: () => void }) =>
  <div className="flex flex-wrap items-center justify-end gap-2">{left && <span className="mr-auto text-[12px] text-sec">{left}</span>}{block && <span className={`${left ? "" : "mr-auto "}text-[12px] text-sec`}>{block}</span>}<button type="button" disabled={disabled} onClick={onClick} title={title} className={primary ? "cloak-btn-primary" : "cloak-btn-secondary"}>{label}</button></div>;

function useConfirmedOp(onAnnounce: (msg: string) => void) {
  const op = useNotifiedAction(onAnnounce), [confirming, setConfirming] = useState<Confirmation | null>(null);
  const clearNote = () => { op.clearNotice(); op.clearError(); };
  const runWork = (working: string, fn: () => Promise<string | void>, onFinally?: () => Promise<void>) =>
    op.busy ? Promise.resolve(undefined) : op.run(async () => { op.setNotice(working); try { return await fn(); } catch (err) { op.clearNotice(); throw err; } finally { await onFinally?.(); } });
  const askConfirm = (next: Confirmation) => { clearNote(); setConfirming(next); };
  const prompt = <ConfirmModal open={confirming !== null} title={confirming?.title ?? ""} confirmLabel={confirming?.confirmLabel ?? "Confirm"} body={<p className="whitespace-pre-line [overflow-wrap:anywhere]">{confirming?.message}</p>} onConfirm={() => { const fn = confirming?.onConfirm; setConfirming(null); fn?.(); }} onClose={() => setConfirming(null)} />;
  return { op, clearNote, runWork, askConfirm, clearConfirm: () => setConfirming(null), prompt };
}

export const WalletQrModal = ({ open, title, address, assetHint, onAnnounce, onClose }: { open: boolean; title: string; address: string; assetHint: string; onAnnounce: (msg: string) => void; onClose: () => void }) => (
  <Modal open={open} title={title} subtitle={assetHint} onClose={onClose} maxWidth="max-w-sm" footer={<div className="flex justify-end gap-2"><CopyButton value={address} label="Copy" size="sm" onAnnounce={onAnnounce} announceMsg="Copied wallet address" /><button type="button" onClick={onClose} className="cloak-btn-primary">Done</button></div>}>
    <div className="space-y-4 text-center">
      {open && address && <QrCodeSvg value={address} size={200} />}
      <SubtlePanel className="px-3 py-2 text-left"><p className="font-mono-cloak select-all break-all text-[11.5px]">{address}</p></SubtlePanel>
      <p className="text-[11.5px] text-warn">Send only {assetHint} to this address. Other assets can&apos;t be recovered.</p>
    </div>
  </Modal>
);

export function PrivateKeyRevealModal({ wallet, onAnnounce, onClose }: { wallet: VaultWalletDto | null; onAnnounce: (msg: string) => void; onClose: () => void }) {
  const [key, setKey] = useState<string | null>(null);
  const revealAct = useAsyncAction(async () => { if (!wallet) return; const r = await cloakIpc.revealWalletPrivateKey(wallet.id); if (r) setKey(r.privateKeyHex); });
  const reset = () => { setKey(null); revealAct.clearError(); }, close = () => { reset(); onClose(); };
  useEffect(reset, [wallet?.id]);
  const copyKey = async () => {
    try { await cloakIpc.copyPrivateKey(key!); onAnnounce("Private key copied. The clipboard clears in 60 seconds."); }
    catch { revealAct.setError("Couldn't copy the key. Select it and copy it by hand."); throw new Error(); }
  };
  return (
    <Modal open={wallet !== null} title="Private Key" subtitle={wallet ? `${wallet.label} (${VAULT_WALLET_KIND_META[wallet.kind].label})` : undefined} onClose={close} maxWidth="max-w-md" footer={
      <div className="flex justify-end gap-2">
        {key === null ? <><button type="button" onClick={close} className="cloak-btn-secondary">Cancel</button><HoldToConfirmButton disabled={revealAct.busy} onConfirm={() => void revealAct.run()} holdingLabel={<><Eye aria-hidden="true" className="h-3.5 w-3.5" />Keep holding…</>} className="cloak-btn-danger inline-flex items-center gap-1.5"><Eye aria-hidden="true" className="h-3.5 w-3.5" />{revealAct.busy ? "Confirming…" : "Hold to Reveal Key"}</HoldToConfirmButton></>
          : <><CopyButton value={key} label="Copy Key" size="sm" onCopy={copyKey} /><button type="button" onClick={close} className="cloak-btn-primary inline-flex items-center gap-1.5"><EyeOff aria-hidden="true" className="h-3.5 w-3.5" />Hide</button></>}
      </div>
    }>
      <div className="space-y-3">
        <AlertBanner tone="warn"><p>Anyone with this key controls every asset in this wallet. Keep it off screenshots, cloud notes, and chat logs.</p></AlertBanner>
        {key !== null && <><SubtlePanel className="border border-strong p-3"><p className="font-mono-cloak select-all break-all text-[12px]">{key}</p></SubtlePanel><p className="text-[11.5px] text-sec">A copied key is cleared from the clipboard after 60 seconds.</p></>}
        <StatusNote error={revealAct.error} />
      </div>
    </Modal>
  );
}

type ZkApiReq = { route: "funding"; microUsd: number } | { route: "withdrawal" } | { route: "return"; to: string; wei: string };
type ZkApiReview = ZkApiReq & { quote: ZkApiQuote };
const ZK_COPY: Record<ZkApiRoute, { confirm: string; noun: string; cancel: string; note: string }> = {
  funding: { confirm: "Confirm Deposit", noun: "Deposit", cancel: "Cancel", note: "Beta: Ethereum Mainnet deposits can't be undone. Untouched zkAPI deposits expire after 30 days, so withdraw unused ETH before day 30." },
  withdrawal: { confirm: "Confirm Withdrawal", noun: "Withdrawal", cancel: "Close", note: "This withdrawal is reserved and zkAPI chats are paused until it completes. Press Confirm Withdrawal to sign and send on Ethereum Mainnet, or Close to finish it later." },
  return: { confirm: "Confirm Send", noun: "ETH", cancel: "Cancel", note: "Beta: Ethereum Mainnet sends can't be undone. Check the address and fee before confirming." },
};
const ZK_STAGE: Record<string, string> = { fee_wait: "Waiting for ETH for the fee.", finalizing: "Waiting for final confirmation.", activating: "Activating the deposit.", failed_finalizing: "The deposit failed on Ethereum. Waiting for finality." };
const ZK_PHASE: Record<string, string> = { waiting_settlement: "Waiting for the last request to settle.", waiting_funds: "Waiting for ETH for the fee.", confirming: "Confirming with the service.", withdrawal_pending: "Sent. Waiting for confirmation.", reverted: "The last withdrawal failed on Ethereum. Get a new quote to try again." };
const ZK_TIERS = [["$5+", "$4.50", "Tier 25", "Claude Fable 5.2, GPT-5.6 Terra Pro, GPT-5.6 Sol Pro"], ["$3+", "$3.00", "Tier 5", "Claude Opus 5.5, GPT-5.6 Sol, Qwen 3.8 Max Prime"], ["$2+", "$2.00", "Tier 3", "Claude Sonnet 5.5 (default), GPT-5.6 Terra, Grok 4.7"], ["$1+", "$1.00", "Tier 1", "Claude Haiku 5.5, GPT-5.6 Luna, Gemini 3.8 Flash, DeepSeek V4.1 Flash"]] as const;
const ZK_PILL: Record<string, ["green" | "amber" | "red" | "neutral", string]> = { ready: ["green", "Ready"], settling: ["amber", "Settling"], depositing: ["amber", "Depositing"], withdrawing: ["amber", "Withdrawing"], taken: ["neutral", "Closed"], failed: ["red", "Stopped"], none: ["neutral", "None"] };
const digits = (t: string | null | undefined) => (t && /^\d+$/.test(t) ? BigInt(t) : null);

export function ZkApiFundsSection({ vmRunning, stop, starting, onStartAgain, autoWithdraw, onStateUpdated, onBalancesChanged, onShowQr, onAnnounce }: {
  vmRunning: boolean; stop: Stop | null; starting: boolean; onStartAgain: () => void; autoWithdraw: boolean;
  onStateUpdated: (next: AppStateSnapshot) => void; onBalancesChanged: () => Promise<unknown>;
  onShowQr: (title: string, address: string, assetHint: string) => void; onAnnounce: (msg: string) => void;
}) {
  const [status, setStatus] = useState<ZkApiWalletStatusDto | null>(null), [review, setReview] = useState<ZkApiReview | null>(null), [preview, setPreview] = useState<ZkApiWithdrawalFee | null>(null);
  const [notice, setNotice] = useState<{ area: "wallet" | "deposit"; text: string } | null>(null), [errArea, setErrArea] = useState<"wallet" | "deposit">("deposit");
  const [dep, setDep] = useState({ text: "", wrong: false }), [send, setSend] = useState<{ open: boolean; to: string; amt: string; err: string | null }>({ open: false, to: "", amt: "", err: null }), [tiersOpen, setTiersOpen] = useState(false);

  const askOp = useKeyedAsync();
  const refreshAct = useGuardedAsync(async (isCurrent, retry: boolean = false) => {
    const next = await cloakIpc.getZkapiWalletStatus(retry);
    if (!isCurrent()) return;
    if (!next?.state || !next?.wallet) return setStatus(null);
    const k = next.state.kind; setStatus(next);
    if (k !== "ready" && k !== "settling") setPreview(null);
    setReview((c) => !c ? c : c.route === "funding" ? (["depositing", "ready", "settling"].includes(k) ? null : c) : c.route === "withdrawal" ? ((next.state.kind === "withdrawing" && !["quoted", "reverted"].includes(next.state.phase)) || k === "none" || k === "taken" ? null : c) : (next.wallet.returning?.phase === "return_pending" ? null : c));
  });
  useEffect(() => {
    if (vmRunning) return void refreshAct.run();
    refreshAct.invalidate(); refreshAct.clearError(); setStatus(null); setReview(null); setPreview(null);
  }, [vmRunning]);

  const { nowUnix, secondsLeft } = useQuoteCountdown(review && review.route !== "return" && review.quote.expiresAt > 0 ? Math.ceil(review.quote.expiresAt / 1000) : null);
  const nowMs = nowUnix * 1000, moving = Boolean(status?.state && ["depositing", "withdrawing", "settling"].includes(status.state.kind)) || status?.wallet?.returning?.phase === "return_pending";
  usePolling(vmRunning && (moving || (review !== null && review.quote.expiresAt > nowMs && !refreshAct.error)), refreshAct.error ? 15_000 : 10_000, () => refreshAct.run());

  const areaFor = (r: ZkApiRoute): "wallet" | "deposit" => (r === "return" ? "wallet" : "deposit");
  const runAsk = (mode: "quote" | "preview" | "approve", area: "wallet" | "deposit", fn: () => Promise<void>) => {
    if (askOp.busy) return Promise.resolve(undefined);
    setErrArea(area); setNotice((c) => (c?.area === area ? null : c)); return askOp.run(mode, fn);
  };
  const quoteRoute = (req: ZkApiReq) => runAsk("quote", areaFor(req.route), async () => {
    setPreview(null);
    const quote = req.route === "funding" ? await cloakIpc.quoteZkapiDeposit(req.microUsd) : req.route === "withdrawal" ? await cloakIpc.quoteZkapiWithdrawal() : await cloakIpc.quoteZkapiSendEth(req.to, req.wei);
    setReview({ ...req, quote });
  });
  const confirm = async (shown: ZkApiReview) => {
    if (shown.quote.expiresAt <= Date.now()) return void (await quoteRoute(shown));
    const area = areaFor(shown.route);
    await runAsk("approve", area, async () => {
      const res = await cloakIpc.approveZkapiQuote(shown.route, shown.quote.id);
      if (res.outcome !== "sent") {
        if (res.stale) setReview((c) => (c?.quote.id === shown.quote.id ? { ...c, quote: { ...c.quote, expiresAt: 0 } } : c));
        return askOp.setError(res.message);
      }
      setReview((c) => (c?.quote.id === shown.quote.id ? null : c));
      const text = `${ZK_COPY[shown.route].noun} sent.${res.transaction ? ` Transaction ${shortHash(res.transaction)}` : ""}`;
      setNotice({ area, text }); onAnnounce(text); await refreshAct.run(); void onBalancesChanged().catch(() => undefined);
    });
  };
  const cancelReview = () => { setReview(null); setPreview(null); };
  const pressDeposit = () => { const { micros } = parseDepositDollars(dep.text); if (micros === null) return setDep((p) => ({ ...p, wrong: true })); setDep((p) => ({ ...p, wrong: false })); void quoteRoute({ route: "funding", microUsd: micros }); };
  const reviewSend = () => {
    const to = send.to.trim(), wei = weiFromEth(send.amt), bal = status?.wallet?.funding?.ethBalance ?? "", held = digits(bal);
    const err = !isValidEvmAddress(to) ? "Enter an Ethereum address: 0x and 40 characters." : wei === null ? "Enter an amount in ETH, such as 0.005." : held !== null && BigInt(wei) > held ? "That's more than the balance." : null;
    if (err) return setSend((p) => ({ ...p, err }));
    setSend((p) => ({ ...p, open: false, err: null })); void quoteRoute({ route: "return", to, wei: wei === bal ? "" : wei! });
  };

  const wallet = status?.wallet ?? null, chain = wallet?.view?.chain ?? null, chainBal = digits(chain?.balanceWei), chainNote = chain?.note?.status ?? null;
  const depositBlock = chain ? (chain.paused ? "Paused by operator" : chainNote === "active" ? "One deposit at a time" : null) : null;
  const withdrawBlock = chain ? (chain.paused ? "Paused by operator" : chainNote !== "active" ? "Nothing to withdraw" : null) : null;
  const sendBlock = chain ? (chainNote === "active" ? "Withdraw active deposit first" : chainBal === 0n ? "Nothing to send" : null) : null;
  const expiryTs = wallet?.view?.wallet?.note?.expiryTs ?? null, band = expiryTs !== null ? zkapiBand(expiryTs, nowMs) : null;
  const pill = status?.state ? (status.state.kind === "ready" && band === "due" ? (["red", "Expired"] as const) : (ZK_PILL[status.state.kind] ?? null)) : null;
  const areaNote = (a: "wallet" | "deposit") => <StatusNote notice={notice?.area === a ? notice.text : null} error={errArea === a ? askOp.error : null} />;
  const retryBtn = <button type="button" disabled={refreshAct.busy} onClick={() => void refreshAct.run(true)} className="cloak-btn-secondary">Try Again</button>;

  const reviewBlock = (shown: ZkApiReview) => {
    const { quote } = shown, timed = shown.route !== "return", expired = quote.expiresAt <= nowMs, block = status?.state && status?.wallet ? zkapiConfirmBlock(status, shown.route, quote) : null, copy = ZK_COPY[shown.route];
    const cost = (wei: string) => { const eth = ethText(wei); if (!eth) return "Not read"; const d = zkapiQuoteDollars(quote, wei); return d === null ? eth : `${eth}, about ${dollarsToCents(d)}`; };
    const bal = digits(chain?.balanceWei), tot = digits(quote.requiredTotalWei), fee = digits(quote.requiredFeeWei);
    const leftText = askOp.isBusy("quote") ? "Getting a new quote over Tor…" : askOp.isBusy("approve") ? "Sending on Ethereum over Tor…" : timed ? (expired ? "Quote expired" : `Quote valid for ${formatCountdown(secondsLeft)}`) : null;
    return (
      <ReviewCard rows={[
        { label: "Amount", value: shown.route === "funding" ? usd(quote.inputMicroUsd ?? shown.microUsd) : shown.route === "withdrawal" ? ethTextGwei(quote.amount) : (ethText(quote.principalWei) ?? "Not read") },
        { label: "Deposit", value: ethText(quote.principalWei) ?? "Not read", show: shown.route === "funding" }, { label: "To", value: quote.destination ?? "", mono: true, show: Boolean(quote.destination) },
        { label: "Fee", value: ethText(quote.requiredFeeWei) ? `Up to ${cost(quote.requiredFeeWei)}` : "Not read" }, { label: "Total", value: cost(quote.requiredTotalWei) },
      ]}>
        <p className={`min-h-8 text-[11.5px] leading-4 ${timed && expired ? "text-warn" : "text-sec"}`}>{timed ? (expired ? "This 30-second quote expired before you confirmed. Press New Quote for a fresh ETH rate and fee." : `Press ${copy.confirm} before the timer runs out to sign and send on Ethereum Mainnet.`) : null}</p>
        {shown.route === "funding" && bal !== null && tot !== null && fee !== null && bal >= tot && bal - tot < fee && <p className="text-[11.5px] leading-4 text-warn">Leaves less than one transaction&apos;s gas in your wallet. Keep a small ETH buffer so you can withdraw unused funds before day 30.</p>}
        <p className="text-[11.5px] leading-4 text-sec">{copy.note}</p>
        <ConfirmActionBar cancelLabel={copy.cancel} confirmLabel={expired ? (timed ? "New Quote" : "Update Fee") : copy.confirm} disabled={askOp.busy || (!expired && block !== null)} onCancel={cancelReview} onConfirm={() => void confirm(shown)} left={<><span className="text-[12px] tabular-nums text-sec">{leftText}</span>{!expired && block && <span className="text-[12px] text-sec">{block}</span>}</>} />
      </ReviewCard>
    );
  };
  const withdrawRow = (primary: boolean, previewFirst: boolean) => {
    if (review?.route === "withdrawal") return reviewBlock(review);
    if (previewFirst && preview) {
      const shortfall = digits(preview.shortfallWei), block = chain?.paused ? "Paused by operator" : shortfall !== null && shortfall > 0n ? `Your wallet needs at least ${ethText(preview.shortfallWei, true)} more for gas before a withdrawal can start.` : null;
      return (
        <ReviewCard rows={[{ label: "Amount", value: wallet ? ethTextGwei(wallet.withdrawal.privateBalance) : "", show: Boolean(wallet) }, { label: "To", value: wallet?.funding.address ?? "", mono: true, show: Boolean(wallet) }, { label: "Estimated Fee", value: ethText(preview.feeReserveWei) ? `Up to ${ethText(preview.feeReserveWei)}` : "Not read" }]}>
          <p className={`min-h-8 text-[11.5px] leading-4 ${block ? "text-warn" : "text-sec"}`}>{block ? `${block} Your deposit still pays for chats.` : "Starting a withdrawal reserves this deposit and pauses zkAPI chats until it completes. Cancel now to keep your deposit active."}</p>
          <ConfirmActionBar cancelLabel="Cancel" confirmLabel="Start Withdrawal" disabled={askOp.busy || block !== null} onCancel={cancelReview} onConfirm={() => void quoteRoute({ route: "withdrawal" })} left={<span className="text-[12px] text-sec">{askOp.isBusy("quote") ? "Preparing the withdrawal over Tor…" : null}</span>} />
        </ReviewCard>
      );
    }
    return <RowAction left={askOp.isBusy("preview") ? "Checking the Ethereum gas fee over Tor…" : askOp.isBusy("quote") ? "Preparing the withdrawal over Tor…" : null} block={withdrawBlock} label="Withdraw" primary={primary} disabled={askOp.busy || withdrawBlock !== null} title="Checks the Ethereum gas fee before a withdrawal starts." onClick={() => void (previewFirst ? runAsk("preview", "deposit", async () => { setPreview(null); setPreview(await cloakIpc.estimateZkapiWithdrawalFee()); }) : quoteRoute({ route: "withdrawal" }))} />;
  };

  const s = status?.state ?? null;
  return (
    <SubtlePanel className="space-y-3 p-3.5">
      <div className="flex flex-wrap items-center justify-between gap-2"><div className="flex items-center gap-2"><p className="text-[13px] font-semibold">zkAPI Deposit</p>{pill && <StatusPill tone={pill[0]}>{pill[1]}</StatusPill>}</div><RefreshButton busy={vmRunning && refreshAct.busy} disabled={!vmRunning} onClick={() => void refreshAct.run()} /></div>
      {!vmRunning && <div className="flex min-h-9 items-center justify-between gap-3"><p className="min-w-0 text-[12px] leading-4 line-clamp-2 text-sec">{stop ? (stop.startAgain ? stop.title : `${stop.title} ${stop.remedy}`) : "Start Tor and the Sealed VM to see this wallet."}</p>{stop?.startAgain && <button type="button" disabled={starting} onClick={onStartAgain} className="cloak-btn-secondary shrink-0">{starting ? "Starting…" : "Start Again"}</button>}</div>}
      <StatusNote error={refreshAct.error ?? status?.stop} />
      {wallet && (
        <div className="space-y-2">
          <OperatingWalletCard title="ETH Wallet · Ethereum Mainnet" address={wallet.funding.address} balance={ethText(wallet.funding.ethBalance) ?? "Not read"} onShowQr={() => onShowQr("ETH Wallet", wallet.funding.address, "ETH on Ethereum Mainnet")} onAnnounce={onAnnounce} />
          {wallet.returning.phase === "return_pending" && wallet.returning.transactionHash && <KvList rows={[{ label: "Send Pending", value: shortHash(wallet.returning.transactionHash), mono: true }]} />}
          <p className="text-[11.5px] leading-4 text-sec">Send only ETH on Ethereum Mainnet here, then move it into your zkAPI deposit below.</p>
          {wallet.returning.phase === "reverted" && <p className="text-[11.5px] leading-4 text-warn">The last ETH send failed on Ethereum. Your balance, less gas, stays in this wallet.</p>}
          {review?.route === "return" ? reviewBlock(review) : <RowAction block={sendBlock} label="Send ETH" disabled={sendBlock !== null} title="Sends ETH from this wallet to an address you type." onClick={() => setSend((p) => ({ ...p, open: true, err: null }))} />}
          {areaNote("wallet")}
        </div>
      )}
      {wallet && s && (
        <div className="space-y-2 pt-2.5 border-t border-hairline">
          {s.kind === "none" && (
            <div className="space-y-2">
              <KvList rows={[{ label: "Active Deposit", value: "$0.00 · None yet" }]} />
              <p className="text-[11.5px] leading-4 text-sec">{chainBal === 0n ? "Send ETH to your wallet above first, then deposit ETH here to unlock unlinkable one-time keys." : "Moves ETH from your wallet above into the zkAPI vault. Chats spend from this deposit using fresh one-time keys, and unused ETH can be withdrawn back to your wallet anytime within 30 days."}</p>
              {review?.route === "funding" ? reviewBlock(review) : (
                <form className="space-y-2" onSubmit={(e) => { e.preventDefault(); pressDeposit(); }}>
                  <AmountPresetRow id="zkapi-deposit-amount" label="Deposit amount (USD)" value={dep.text} onChange={(text) => setDep({ text, wrong: false })} presets={USD_PRESETS} formatPreset={(a) => `$${a}`} placeholder="10" error={dep.wrong ? "Enter an amount in dollars, like 10." : undefined} hint={parseDepositDollars(dep.text).over50 ? <span className="text-warn">Over $50. Deposit only what you&apos;ll spend.</span> : "Start with $5 to $10 ($5 unlocks up to Tier 25). Keep a little ETH for withdrawal gas. Untouched deposits expire after 30 days."} />
                  <RowAction left={askOp.isBusy("quote") ? "Getting an ETH quote over Tor…" : null} block={depositBlock} label="Get Deposit Quote" primary disabled={askOp.busy || depositBlock !== null} title="Shows what the deposit and Ethereum fee cost in ETH before anything is sent." onClick={pressDeposit} />
                </form>
              )}
            </div>
          )}
          {s.kind === "depositing" && <div className="space-y-1.5"><KvList rows={[{ label: s.stage === "reverted" ? "Deposit Reverted" : "Depositing", value: optHash(wallet.funding.transactionHash) }]} /><p className={`text-[11.5px] ${s.stage === "reverted" ? "text-warn" : "text-sec"}`}>{s.stage === "reverted" ? "The last deposit reverted on-chain. Reset and request a new quote to try again." : (ZK_STAGE[s.stage] ?? "Sent. Waiting for confirmation.")}</p>{s.stage === "reverted" && retryBtn}</div>}
          {(s.kind === "ready" || s.kind === "settling") && (
            <div className="space-y-1.5">
              <KvList rows={[{ label: "Balance", value: `${ethTextGwei(wallet.withdrawal.privateBalance)} · ${s.kind === "settling" ? "Settling the last request" : "Ready"}` }, { label: "Expires", value: expiryTs !== null ? formatDateTime(expiryTs, { dateStyle: "medium", timeStyle: "short" }) : "", show: expiryTs !== null }]} />
              {expiryTs !== null && <ToggleRow title="Auto-withdraw" description="Automatically withdraws unspent ETH back to your wallet 3 days before expiry while Cloak is open and running." checked={autoWithdraw} onChange={(on) => void runAsk("approve", "deposit", async () => { onStateUpdated(await cloakIpc.updateSettings({ autoWithdrawBeforeExpiry: on })); })} />}
              <p className={`min-h-4 text-[12px] leading-4 ${band === "due" ? "text-err" : "text-warn"}`}>{expiryTs !== null && band === "near" ? `Expires ${formatDateTime(expiryTs, { day: "numeric", month: "short" })}. Withdraw before then.` : band === "due" ? "Expired. Withdraw now." : null}</p>
              <p className="text-[11.5px] leading-4 text-sec">After the expiry the service&apos;s operator can claim the deposit, spent or not. Chats spend from this deposit using fresh one-time keys. To add more ETH, withdraw first and make a new deposit.</p>
              {withdrawRow(band === "near" || band === "due", true)}
            </div>
          )}
          {s.kind === "withdrawing" && <div className="space-y-1.5"><KvList rows={[{ label: "Withdrawing", value: optHash(wallet.withdrawal.transactionHash) }, { label: "To", value: wallet.withdrawal.destination ?? "", mono: true, show: Boolean(wallet.withdrawal.destination) }]} /><p className="text-[11.5px] text-sec">{ZK_PHASE[s.phase] ?? "Quoted. Review it to withdraw."}</p>{["quoted", "waiting_settlement", "waiting_funds", "reverted"].includes(s.phase) && withdrawRow(true, false)}</div>}
          {s.kind === "taken" && <p className="text-[12px] text-sec">This deposit was closed on Ethereum. Any ETH still in the wallet above can still be sent out.</p>}
          {s.kind === "failed" && <div className="flex items-center justify-between gap-2"><p className="text-[12px] text-err" title={s.phase}>The deposit stopped at a step Cloak can&apos;t continue from.</p>{retryBtn}</div>}
          {areaNote("deposit")}
        </div>
      )}
      <Disclosure title="Tiers" subtitle="What each deposit holds per turn" open={tiersOpen} onToggle={() => setTiersOpen((v) => !v)}><div className="overflow-x-auto"><table className="w-full text-left text-[11.5px] tabular-nums"><thead><tr className="text-muted"><th className="py-1 pr-3 font-medium">Deposit</th><th className="py-1 pr-3 font-medium">Hold</th><th className="py-1 pr-3 font-medium">Tier</th><th className="py-1 font-medium">Models</th></tr></thead><tbody>{ZK_TIERS.map(([d, h, t, m]) => <tr key={t} className="border-t border-hairline"><td className="py-1.5 pr-3 font-medium">{d}</td><td className="py-1.5 pr-3">{h}</td><td className="py-1.5 pr-3">{t}</td><td className="py-1.5 text-sec">{m}</td></tr>)}</tbody></table></div></Disclosure>
      <Modal open={send.open} title="Send ETH" onClose={() => setSend((p) => ({ ...p, open: false }))} maxWidth="max-w-md">
        <form className="space-y-3" onSubmit={(e) => { e.preventDefault(); reviewSend(); }}>
          <FormRow label="To"><input type="text" value={send.to} onChange={(e) => setSend((p) => ({ ...p, to: e.target.value }))} placeholder="0x…" aria-label="Recipient Ethereum address" className="cloak-input font-mono-cloak w-full" /></FormRow>
          <FormRow label="Amount" error={send.err}><div className="flex items-center gap-2"><input type="text" inputMode="decimal" value={send.amt} onChange={(e) => setSend((p) => ({ ...p, amt: e.target.value }))} placeholder="0.0" aria-label="Amount in ETH" className="cloak-input font-mono-cloak w-[160px]" /><span className="text-[12px] text-sec">ETH</span><button type="button" onClick={() => setSend((p) => ({ ...p, amt: ethExact(wallet?.funding.ethBalance ?? "") ?? "" }))} title="All of the balance, less the fee." className="cloak-btn-secondary">Max</button></div></FormRow>
          <p className="text-[11.5px] leading-4 text-sec">Beta: Ethereum Mainnet sends can&apos;t be undone. Check the address before confirming.</p>
          <ConfirmActionBar confirmLabel="Review" submitType="submit" onCancel={() => setSend((p) => ({ ...p, open: false }))} />
        </form>
      </Modal>
    </SubtlePanel>
  );
}

interface SentTopUp { amountMicroUsd: number; beforeUsdcMicro: number | null; beforeCreditUsd: number | null; }
const topUpSettled = (s: SentTopUp, u: number, c: number) => (s.beforeUsdcMicro !== null && s.beforeUsdcMicro - u >= s.amountMicroUsd) || (s.beforeCreditUsd !== null && Math.round((c - s.beforeCreditUsd) * 1_000_000) >= s.amountMicroUsd);

export function VeniceTopUpModal({ open, credit, uncertainTopUp = null, onStateUpdated, onRefresh, onAnnounce, onClose }: {
  open: boolean; credit: VeniceCreditBalanceDto | null; uncertainTopUp?: VeniceTopUpGuard | null;
  onStateUpdated?: (next: AppStateSnapshot) => void; onRefresh: () => Promise<VeniceCreditBalanceDto | null>; onAnnounce: (msg: string) => void; onClose: () => void;
}) {
  const [amountUsd, setAmountUsd] = useState("5"), [sent, setSent] = useState<SentTopUp | null>(null), prevUncertainRef = useRef(uncertainTopUp);
  const { op, clearNote, runWork, askConfirm, prompt } = useConfirmedOp(onAnnounce);
  useEffect(() => { if (prevUncertainRef.current && !uncertainTopUp) setSent(null); prevUncertainRef.current = uncertainTopUp; }, [uncertainTopUp]);
  useEffect(() => { if (!open && !op.busy && !uncertainTopUp) setSent(null); }, [open, op.busy, uncertainTopUp]);
  const least = credit?.topUpLeastMicroUsd ?? null, funds = credit?.walletBaseUsdcMicro ?? null, handleClose = () => { if (!op.busy) onClose(); };
  const activeUncertain = uncertainTopUp ? { amountMicroUsd: uncertainTopUp.amountMicroUsd, beforeUsdcMicro: uncertainTopUp.beforeUsdcMicroUsd, beforeCreditUsd: uncertainTopUp.beforeCreditMicroUsd !== null ? uncertainTopUp.beforeCreditMicroUsd / 1_000_000 : null } : sent;

  const clearUncertain = async (text: string, announce = false, swallow = false) => {
    const next = await cloakIpc.updateSettings({ clearVeniceUncertainTopUp: true }).catch((e) => { if (swallow) return null; throw e; });
    if (next) onStateUpdated?.(next); setSent(null);
    if (announce) return text; op.setNotice(text);
  };
  const prepareTopUp = () => {
    if (op.busy || activeUncertain) return;
    const micros = parseTopUpUsd(amountUsd);
    const bad = micros === null ? "Enter a valid dollar amount (e.g. 5)." : least !== null && micros < least ? `Minimum top-up is ${usd(least)} USDC on Base.` : funds !== null && micros > funds ? `Not enough Base USDC in this wallet (${usd(funds)} available).` : null;
    if (bad || micros === null) { op.clearNotice(); op.setError(bad!); return; }
    const amt = usd(micros);
    askConfirm({
      title: "Top Up", confirmLabel: `Top Up ${amt}`, message: `Move ${amt} from your Base USDC wallet to Venice credit?\n\nThis signs a Base USDC transfer to Venice with no network fee. Top-ups can't be undone or refunded.`,
      onConfirm: () => void runWork("Topping up…", async () => {
        const before: SentTopUp = { amountMicroUsd: micros, beforeUsdcMicro: funds, beforeCreditUsd: credit?.walletCreditUsd ?? null }; setSent(null);
        const o = await cloakIpc.topUpVeniceCredit(micros, funds, credit?.walletCreditUsd != null ? Math.round(credit.walletCreditUsd * 1_000_000) : null);
        await onRefresh();
        if (o.outcome === "added") return `Added ${dollarsToCents(o.credited)} credit.`;
        if (o.uncertain) setSent(before); op.clearNotice(); op.setError(o.message);
      }),
    });
  };
  const verifyUncertain = () => void op.run(async () => {
    const n = await onRefresh();
    if (!activeUncertain || n?.walletBaseUsdcMicro == null || n.walletCreditUsd === null) return;
    if (topUpSettled(activeUncertain, n.walletBaseUsdcMicro, n.walletCreditUsd)) await clearUncertain(`Earlier ${usd(activeUncertain.amountMicroUsd)} top-up settled. Balances updated.`, false, true);
    else op.setError("Balances haven't changed yet. Your signed transfer may still settle on Base. Check again before clearing the alert.");
  });

  return (
    <>
      <Modal open={open} title="Venice Credit" subtitle="Pays from your Base USDC wallet. No Base ETH needed." busy={op.busy} onClose={handleClose} maxWidth="max-w-md"
        footer={<ConfirmActionBar cancelLabel="Close" confirmLabel="Top Up" busyLabel="Working…" busy={op.busy} disabled={Boolean(activeUncertain)} onCancel={handleClose} onConfirm={prepareTopUp} />}>
        <div className="space-y-4">
          <MetricStrip cols="grid-cols-1 sm:grid-cols-2" items={[{ label: "Credit", value: credit?.walletCreditUsd != null ? dollarsToCents(credit.walletCreditUsd) : (credit?.walletCreditStop ?? "Not read") }, { label: "Base USDC", value: funds !== null ? usd(funds) : "Not read" }]} />
          <AmountPresetRow id="venice-topup-amount" label="Top-up amount (USD)" value={amountUsd} onChange={(v) => { setAmountUsd(v); clearNote(); }} presets={USD_PRESETS} formatPreset={(p) => `$${p}`} placeholder="5"
            hint={least !== null ? `Minimum top-up: ${usd(least)} USDC on Base. Top-ups can't be undone.` : "Beta: top-ups are Base USDC transfers that can't be undone. Move only what you expect to spend."} />
          {activeUncertain && <UncertainPaymentBanner title="Unconfirmed Venice top-up" busy={op.busy} clearLabel="Clear Alert" detail={`A ${usd(activeUncertain.amountMicroUsd)} Venice top-up is unconfirmed on Base. New top-ups are paused to prevent double-signing until you verify balances or clear this alert.`} onVerify={verifyUncertain} onClear={() => void op.run(() => clearUncertain("Cleared uncertain top-up alert. You can try again if balances stayed unchanged.", true))} />}
          <StatusNote notice={op.notice} error={op.error} />
        </div>
      </Modal>
      {prompt}
    </>
  );
}

const gatewayTone = (s: string): "green" | "amber" | "red" => { const w = s.toLowerCase(); return w === "complete" || w === "completed" ? "green" : w === "failed" || w === "expired" ? "red" : "amber"; };
const parseAvail = (text: string | null | undefined, re: RegExp) => { const m = text?.match(re); return m ? parseArcUsd((m[1] ?? m[0]).replaceAll(",", "")) : null; };

export function ArcTransfersModal({ open, veniceAddress, balances = null, onBalancesChanged, onAnnounce, onClose }: {
  open: boolean; veniceAddress: string | null; balances?: ChainBalanceSummaryDto | null; onBalancesChanged: () => Promise<unknown>; onAnnounce: (msg: string) => void; onClose: () => void;
}) {
  const [tab, setTab] = useState<"send" | "bridge">("send"), [manualBridgeOpen, setManualBridgeOpen] = useState(false);
  const [f, setF] = useState({ sendTo: "", sendAmt: "1", depAmt: "5", bridgeTo: "", bridgeAmt: "5", resume: "", gasWallet: (veniceAddress ? "venice" : "arc") as "venice" | "surplus" | "arc" });
  const [kept, setKept] = useState<ArcBridges>({ cctpBurns: [], gatewayTransfers: [] }), seededBridgeToRef = useRef(false);
  const { op, clearNote, runWork, askConfirm, clearConfirm, prompt } = useConfirmedOp(onAnnounce);

  const loadKept = async () => { try { setKept(await cloakIpc.listArcBridges()); } catch (err) { op.setError(errText(err)); } };
  useEffect(() => {
    if (!open) { seededBridgeToRef.current = false; clearNote(); clearConfirm(); return; }
    if (veniceAddress && !seededBridgeToRef.current) { seededBridgeToRef.current = true; setF((p) => (p.bridgeTo ? p : { ...p, bridgeTo: veniceAddress })); }
    void loadKept();
  }, [open, veniceAddress]);

  const setField = (p: Partial<typeof f>) => { setF((c) => ({ ...c, ...p })); clearNote(); };
  const run = (working: string, action: () => Promise<string>) => void runWork(working, async () => { const msg = await action(); await onBalancesChanged(); return msg; }, loadKept);
  const confirmSign = (title: string, message: string, working: string, action: () => Promise<string>) => askConfirm({ title, message, confirmLabel: "Confirm & Sign", onConfirm: () => run(working, action) });
  const parseArc = (amtRaw: string, addrRaw?: string) => {
    const micros = parseArcUsd(amtRaw), addr = addrRaw?.trim() ?? "";
    if (!micros) return op.setError("Enter an amount above $0.00."), null;
    if (addrRaw !== undefined && !isNonZeroEvmAddress(addr)) return op.setError("Enter a valid 0x address and try again."), null;
    return { micros, amt: exactUsd(micros), addr };
  };
  const arcAction = (title: string, amtRaw: string, addrRaw: string | undefined, msg: (p: { micros: number; amt: string; addr: string }) => string, working: string, exec: (p: { micros: number; amt: string; addr: string }) => Promise<string>) => {
    if (op.busy) return;
    const p = parseArc(amtRaw, addrRaw);
    if (p) confirmSign(title, msg(p), working, () => exec(p));
  };
  const prepareGateway = async () => {
    if (op.busy) return;
    const p = parseArc(f.bridgeAmt, f.bridgeTo); if (!p) return;
    await runWork("Getting Circle's fee…", async () => {
      const q = await cloakIpc.circleGatewayEstimate(p.addr, p.micros), fwd = q.forwardingFeeUSDC ? ` + forwarding ${q.forwardingFeeUSDC}` : "";
      confirmSign("Bridge", `Bridge ${p.amt} USDC from Arc to Base?\n\nThis signs a transfer from your Circle Gateway balance on Arc to ${p.addr} on Base.\n\nCircle's fee now: ${q.totalFeeUSDC} USDC (base ${q.baseFeeUSDC}${fwd} USDC). The most it can take is ${exactUsd(q.maxFeeMicros)}.`, "Signing…", async () => {
        const { transferId, mintTxHash, totalFeeUSDC } = await cloakIpc.circleGatewayTransfer(p.addr, p.micros, q.maxFeeMicros);
        return `Circle Gateway is sending ${p.amt} USDC from Arc to Base (${mintTxHash ? `Base transaction ${shortHash(mintTxHash)}` : transferId ? `transfer ${shortHash(transferId)}` : "signed"}${totalFeeUSDC ? `, fee ${totalFeeUSDC} USDC` : ""}).`;
      });
    });
  };
  const checkBurn = (h: string) => run("Checking…", async () => { const c = await cloakIpc.checkCctpBurn(h); return c.alreadyMinted ? `Burn ${shortHash(h.trim())} was already minted on Base — cleared from pending queue.` : c.ready ? "Circle is ready. Choose a Base ETH gas wallet and press Mint to receive it on Base." : `Circle hasn't finished burn ${shortHash(h.trim())} yet. Check again in a few seconds.`; });
  const mintBurn = (b: ArcBridges["cctpBurns"][number]) => run("Signing…", async () => { const r = await cloakIpc.circleCctpMint(b.burnTxHash, f.gasWallet); return r.alreadyMinted ? `Burn ${shortHash(b.burnTxHash.trim())} was already minted on Base — cleared from pending queue.` : `Minted ${b.amountMicroUnits > 0 ? `${exactUsd(b.amountMicroUnits)} ` : ""}USDC on Base. Transaction ${shortHash(r.mintTxHash)}.`; });
  const arcRow = balances?.chains.find((c) => c.id.toLowerCase() === "arc");
  const arcAvailMicros = arcRow && !arcRow.unavailable ? parseAvail(arcRow.amountText, /[\d,]+(?:\.\d+)?/) : null, gwAvailMicros = parseAvail(arcRow?.detailText, /Gateway\s*\$?([0-9.,]+)/i);
  const amtInvalid = (raw: string, avail: number | null) => { const m = parseArcUsd(raw); return !m || (avail !== null && m > avail); };
  const textRow = (id: string, label: string, val: string, onChange: (v: string) => void, ph: string, extra?: ReactNode) => <div className="flex flex-wrap items-center gap-2"><label htmlFor={id} className="text-[12.5px] font-medium min-w-[72px] shrink-0">{label}</label><input id={id} type="text" value={val} onChange={(e) => onChange(e.target.value)} placeholder={ph} className="cloak-input font-mono-cloak min-w-0 flex-1" />{extra}</div>;
  const amtRow = (id: string, label: string, val: string, onChange: (v: string) => void, btn: string, onClick: () => void, primary = true, disabled = false) => <div className="flex flex-wrap items-center justify-between gap-2"><div className="flex items-center gap-2"><label htmlFor={id} className="text-[12.5px] font-medium min-w-[72px] shrink-0">{label}</label><span className="text-muted">$</span><input id={id} type="text" inputMode="decimal" value={val} onChange={(e) => onChange(e.target.value)} className="cloak-input font-mono-cloak w-[110px]" /></div><button type="button" disabled={op.busy || disabled} onClick={onClick} className={primary ? "cloak-btn-primary" : "cloak-btn-secondary"}>{btn}</button></div>;
  const hashSub = (val: string, what: string) => <div className="flex items-center gap-1.5"><span className="font-mono-cloak min-w-0 truncate text-[11px] text-muted">{val}</span><CopyButton value={val} label="Copy" size="sm" ariaLabel={`Copy ${what}`} onAnnounce={onAnnounce} announceMsg={`Copied ${what}`} /></div>;

  return (
    <>
      <Modal open={open} title="Arc USDC" subtitle="Arc is a public ledger. Anyone can see these transfers." busy={op.busy} onClose={onClose} maxWidth="max-w-lg" footer={<div className="flex justify-end"><button type="button" onClick={onClose} className="cloak-btn-secondary">Close</button></div>}>
        <div className="space-y-4">
          {arcRow && <MetricStrip cols="grid-cols-2" items={[{ label: "Arc USDC available", value: arcRow.unavailable ? "Unavailable" : arcRow.amountText }, { label: "Circle Gateway", value: arcRow.detailText || "Check balance in Overview" }]} />}
          <SegmentedControl<"send" | "bridge"> ariaLabel="Arc action" value={tab} onChange={(n) => { setTab(n); clearNote(); }} options={[{ value: "send", label: "Send" }, { value: "bridge", label: "Bridge" }]} />
          <div className="grid grid-cols-1">
            <StackPane show={tab === "send"} className="space-y-3">
              {textRow("arc-recipient", "Recipient", f.sendTo, (sendTo) => setField({ sendTo }), "0x… Arc address")}
              {amtRow("arc-amount", "Amount", f.sendAmt, (sendAmt) => setField({ sendAmt }), "Send", () => arcAction("Send", f.sendAmt, f.sendTo, (p) => `Send ${p.amt} USDC on Arc to ${p.addr}?\n\nAnyone can see this on Arc's public ledger, and it can't be undone once sent.`, "Sending…", async (p) => `Sent ${p.amt} USDC on Arc. Transaction ${shortHash((await cloakIpc.sendArcUsdc(p.addr, p.micros)).txHash)}.`), true, !isNonZeroEvmAddress(f.sendTo) || amtInvalid(f.sendAmt, arcAvailMicros))}
            </StackPane>
            <StackPane show={tab === "bridge"} className="space-y-3">
              <p className="text-[12px] font-medium text-sec">Fast Bridge (Gateway)</p>
              {amtRow("gw-deposit", "Deposit", f.depAmt, (depAmt) => setField({ depAmt }), "Deposit", () => arcAction("Deposit", f.depAmt, undefined, (p) => `Deposit ${p.amt} USDC into Circle Gateway?\n\nThis approves and deposits it into your Circle Gateway balance on Arc, which only this wallet can spend. The network fee is paid in Arc USDC.`, "Depositing…", async (p) => `Deposited ${p.amt} USDC into Circle Gateway. Transaction ${shortHash((await cloakIpc.circleGatewayDeposit(p.micros)).depositTxHash)}.`), false, amtInvalid(f.depAmt, arcAvailMicros))}
              {textRow("gw-recipient", "Recipient", f.bridgeTo, (bridgeTo) => setField({ bridgeTo }), "0x… Base address", veniceAddress && f.bridgeTo.trim().toLowerCase() !== veniceAddress.toLowerCase() ? <button type="button" onClick={() => setField({ bridgeTo: veniceAddress })} className="cloak-btn-secondary">Use Venice Wallet</button> : undefined)}
              {amtRow("gw-amount", "Bridge", f.bridgeAmt, (bridgeAmt) => setField({ bridgeAmt }), "Bridge", () => void prepareGateway(), true, !isNonZeroEvmAddress(f.bridgeTo) || amtInvalid(f.bridgeAmt, gwAvailMicros))}
              <Disclosure title="Advanced: Manual Bridge (CCTP)" subtitle="Two-step burn & mint" open={manualBridgeOpen} onToggle={() => setManualBridgeOpen((v) => !v)}>
                <div className="space-y-2.5">
                  {amtRow("cctp-burn-amount", "Burn", f.bridgeAmt, (bridgeAmt) => setField({ bridgeAmt }), "Burn", () => arcAction("Burn", f.bridgeAmt, f.bridgeTo, (p) => `Burn ${p.amt} USDC on Arc for ${p.addr} on Base?\n\nCircle takes a small dynamic fast-transfer fee from the burn. When Circle is ready, choose a Base ETH wallet and press Mint to receive it on Base.\n\nCloak keeps the burn after it closes, so you can mint later.`, "Signing…", async (p) => { const r = await cloakIpc.circleCctpBurn(p.addr, p.micros); return r.confirmed === false ? `Broadcast ${p.amt} USDC burn on Arc (${shortHash(r.burnTxHash)}; confirmation timed out and was saved to journal). Check Status once Circle confirms it.` : `Burned ${p.amt} USDC on Arc. Transaction ${shortHash(r.burnTxHash)}. Press Mint once Circle has finished it.`; }), false, !isNonZeroEvmAddress(f.bridgeTo) || amtInvalid(f.bridgeAmt, arcAvailMicros))}
                  {textRow("cctp-resume", "Resume", f.resume, (resume) => setField({ resume }), "0x… burn transaction", <button type="button" disabled={op.busy} onClick={() => checkBurn(f.resume)} className="cloak-btn-secondary shrink-0">Check</button>)}
                </div>
              </Disclosure>
              {kept.cctpBurns.length > 0 && (
                <div className="space-y-2.5 pt-1 text-[12px]">
                  <div className="flex flex-wrap items-center justify-between gap-2"><label htmlFor="cctp-mint-gas-wallet" className="text-[11.5px] font-medium text-sec">Base ETH gas wallet for Mint</label><select id="cctp-mint-gas-wallet" value={f.gasWallet} disabled={op.busy} onChange={(e) => setField({ gasWallet: e.target.value as "venice" | "surplus" | "arc" })} className="cloak-input py-1 text-[11.5px]"><option value="venice">Venice Base Wallet</option><option value="surplus">Surplus Base Wallet</option><option value="arc">Arc Wallet</option></select></div>
                  {kept.cctpBurns.map((b) => (
                    <ItemRow key={b.burnTxHash} className="px-0 py-0" primary={<span className="tabular-nums">{b.amountMicroUnits > 0 ? `Burn ${exactUsd(b.amountMicroUnits)} USDC to Base` : "Burn to Base"}</span>} badge={<StatusPill tone={b.ready ? "green" : "amber"}>{b.ready ? "Ready" : "Waiting"}</StatusPill>} secondary={hashSub(b.burnTxHash, "burn transaction hash")}
                      actions={<><button type="button" disabled={op.busy} onClick={() => checkBurn(b.burnTxHash)} className="cloak-btn-secondary">Check Status</button><button type="button" disabled={op.busy || !b.ready} title={!b.ready ? "Check Status first — waiting for Circle to confirm the transfer." : "Mint USDC on Base"} onClick={() => mintBurn(b)} className="cloak-btn-primary">Mint</button><button type="button" disabled={op.busy} onClick={() => run("Clearing…", async () => { await cloakIpc.clearCctpBurn(b.burnTxHash); return `Cleared. To finish it later, use Resume with ${b.burnTxHash}.`; })} className="cloak-btn-secondary">Clear</button></>} />
                  ))}
                </div>
              )}
              {kept.gatewayTransfers.slice(0, 3).map((rec) => <ItemRow key={rec.transferId} className="px-0 py-0" primary={<span className="tabular-nums">Gateway {exactUsd(rec.amountMicroUnits)} USDC to Base</span>} badge={<StatusPill tone={gatewayTone(rec.status)}>{rec.status[0].toUpperCase() + rec.status.slice(1)}</StatusPill>} secondary={hashSub(rec.mintTxHash ?? rec.transferId, "transfer reference")} actions={<button type="button" disabled={op.busy} onClick={() => run("Checking…", async () => { const l = await cloakIpc.circleGatewayStatus(rec.transferId); return `Circle Gateway transfer ${shortHash(rec.transferId)}: ${l.status}${l.mintTxHash ? `. Base transaction ${shortHash(l.mintTxHash)}` : ""}.`; })} className="cloak-btn-secondary shrink-0">Check Status</button>} />)}
            </StackPane>
          </div>
          <StatusNote notice={op.notice} error={op.error} />
        </div>
      </Modal>
      {prompt}
    </>
  );
}
