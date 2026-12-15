import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { ArrowDownLeft, ArrowUpRight, Droplet, Eye, EyeOff, KeyRound, Send, Trash2 } from "lucide-react";
import { Disclosure, ExternalBrowserConfirmModal, Modal, StatusPill } from "../components/Controls";
import { OutsideLink } from "../components/Feedback";
import { IntegrationLogo } from "../components/ProviderLogos";
import { AlertBanner, ConfirmActionBar, CopyButton, ExpandableText, FormRow, PaginatedList, ProgressBar, QrCodeSvg, RefreshButton, SectionCard, TechnicalErrorBanner } from "../components/primitives";
import { ForgetWalletModal, SeedBackupBlock, TransportStatusBanners, WalletEmptyOrLockedCard } from "../components/WalletPrimitives";
import { formatInt, shortMiddle } from "../lib/format";
import { cloakIpc, plural } from "../lib/ipc";
import { rpc } from "../lib/rpc";
import { useGuardedAsync, useKeyedAsync, useSeqGuard, useTauriEvent } from "../lib/hooks";
import { humanizeSlug } from "../lib/uiHelpers";
import type { TransportMode } from "../types/shieldedWallet";

type ReadState = "current" | "lastKnown" | "unavailable";
interface ZcashStatusDto {
  balanceRead?: ReadState | null;
  lastKnownBalances?: ZcashStatusDto["balances"];
  historyRead?: ReadState | null;
  networkDisagreement?: string | null;
  network: "testnet" | "mainnet"; hasWallet: boolean; isOpen: boolean;
  transportMode: TransportMode; zcashAllowDirectWithoutTor: boolean; endpoint: string;
  secretBacking: { backing: string; label: string; description: string; isOsManaged: boolean; requiresPassphrase: boolean };
  sidecarVerified: boolean; sidecarMessage: string | null; opened: { unifiedAddress?: string; birthdayHeight?: number; useQsk?: boolean } | null;
  balances: { totalZatoshis: number; availableZatoshis: number; pendingZatoshis: number; lockedZatoshis: number; syncedHeight: number; chainTipHeight: number } | null;
  receiveAddress: { unifiedAddress: string } | null;
  history: Array<{ id: string; txid: string; direction: string; status: string; amountZatoshis: number; feeZatoshis?: number; height?: number; pool?: string; memoUntrusted?: string }>;
  pendingTxids: string[];
}
interface ZcashPreparedPaymentDto { reviewId: string; recipient: string; poolEffect: string; amountZatoshis: number; feeZatoshis: number; totalZatoshis: number; expiryHeight: number; expectedConfirmations: number; memo?: string }

const zcashRpc = <T,>(op: string, payload?: unknown): Promise<T> => rpc("zcash_wallet_call", payload === undefined ? { op } : { op, payload });
const lastKnown = (status: ZcashStatusDto | null): ZcashStatusDto | null => status && ({
  ...status,
  balanceRead: status.balanceRead === "current" ? "lastKnown" : status.balanceRead,
  historyRead: status.historyRead === "current" ? "lastKnown" : status.historyRead,
});
const utf8Bytes = (s: string) => new TextEncoder().encode(s.trim()).length;
const LOCALE_DEC = new Intl.NumberFormat().formatToParts(1.1).find((p) => p.type === "decimal")?.value ?? ".";
const formatZatoshis = (zats: number | undefined | null): string => {
  if (zats == null || !Number.isFinite(zats)) return `0${LOCALE_DEC}00 ZEC`;
  const trunc = Math.trunc(zats), sign = trunc < 0 ? "−" : "", abs = Math.abs(trunc);
  const whole = formatInt(Math.floor(abs / 100_000_000));
  const frac = String(abs % 100_000_000).padStart(8, "0").replace(/0+$/, "");
  return `${sign}${whole}${LOCALE_DEC}${frac.length < 2 ? frac.padEnd(2, "0") : frac} ZEC`;
};
const humanToken = (raw: string): string => humanizeSlug(raw, { p2sh: "P2SH", nu7: "NU7" }, "");
const formatEndpointLabel = (ep: string): string => {
  const c = ep.replace(/^https?:\/\//i, ""), m = c.match(/^(.*)(:\d+(?:\/.*)?)$/);
  return m && c.length > 34 ? (m[1].length > 22 ? `${shortMiddle(m[1], 12, 10)}${m[2]}` : c) : c.length > 34 ? shortMiddle(c, 14, 14) : c;
};
const parseBirthday = (raw: string): { ok: true; value: number | undefined } | { ok: false; error: string } => {
  const c = raw.trim().replace(/[,\s]+/g, "");
  if (!c) return { ok: true, value: undefined };
  if (!/^\d+$/.test(c)) return { ok: false, error: "Birthday height must be a whole non-negative block number (digits only)." };
  const n = Number(c); return Number.isSafeInteger(n) ? { ok: true, value: n } : { ok: false, error: "Birthday height is out of valid block range." };
};
const Ltr = ({ children, className = "" }: { children: string; className?: string }) => <span dir="ltr" className={`inline-block [unicode-bidi:isolate] ${className}`}>{children}</span>;
const T_BADGE: Record<TransportMode, { tone: "green" | "neutral" | "amber" | "red"; label: string }> = {
  tor: { tone: "green", label: "Tor" }, offline: { tone: "neutral", label: "Offline · Local Only" },
  directDegraded: { tone: "amber", label: "Direct · Opt-in" }, torRequiredUnavailable: { tone: "red", label: "Tor required" },
};
const GUIDE_ITEMS: ReadonlyArray<[string, string]> = [
  ["Testnet Beta & Mainnet lock", "Zcash in Cloak currently runs on Testnet (utest1… shielded Unified Addresses). Mainnet is compile-time locked until Phase 4 independent security audit completes."],
  ["Isolated 24-word ZIP-32 custody", "Uses a dedicated 24-word seed, birthday height, and separate 32-byte SQLCipher DB key sealed by your OS vault (or explicit ≥12-char Linux passphrase; never LocalKeyFile). Existing 12-word EVM phrases and .cloakvault v1 exports never cover Zcash."],
  ["Tor-first single-endpoint confinement", "The SHA-256-verified cloak-zcash-wallet worker runs confined to one active lightwalletd/Zaino TLS server over Tor by default and never silently downgrades to Direct clearnet."],
  ["Pre-broadcast journal & reconciliation", "Amounts and fees use exact integer zatoshis with 2-step review, OS owner confirmation, and durable pre-broadcast journaling. If a broadcast drops mid-flight, reconcile before retrying."],
  ["Sender notes", "Sender note (plain text only — never shared with AI). Encrypted memos are never forwarded to Chat, Local Context, or Connected Apps."],
];

export function ZcashWalletView({ onOpenPrivateCloud, onStartTor, onOpenGeneral, onAnnounce: announce }: { onOpenPrivateCloud: () => void; onStartTor?: () => void; onOpenGeneral: () => void; onAnnounce: (msg: string) => void; }) {
  const [status, setStatus] = useState<ZcashStatusDto | null>(null), [unlockPass, setUnlockPass] = useState(""), [modal, setModal] = useState<null | "create" | "restore" | "send" | "endpoint" | "forget" | "faucet">(null);
  const [howItWorksOpen, setHowItWorksOpen] = useState(false);
  const [createdSeed, setCreatedSeed] = useState<{ mnemonic24: string; birthdayHeight: number; useQsk: boolean } | null>(null);
  const [restoreForm, setRestoreForm] = useState({ phrase: "", birthday: "" }), [showRestorePhrase, setShowRestorePhrase] = useState(false), [sendForm, setSendForm] = useState({ recipient: "", amountZec: "", memo: "" });
  const [review, setReview] = useState<ZcashPreparedPaymentDto | null>(null), [endpointDraft, setEndpointDraft] = useState(""), [revealedSeed, setRevealedSeed] = useState<string | null>(null);
  const [showAllPending, setShowAllPending] = useState(false);
  const op = useKeyedAsync(), statusSeq = useSeqGuard(), copiedSensitiveRef = useRef(false);
  const active = useRef(false);
  const onAnnounce = useCallback((message: string) => {
    if (active.current) announce(message);
  }, [announce]);
  useLayoutEffect(() => {
    active.current = true;
    return () => {
      active.current = false;
      statusSeq.invalidate();
    };
  }, [statusSeq]);
  const clearSensitiveClipboard = useCallback(() => {
    if (copiedSensitiveRef.current) { copiedSensitiveRef.current = false; void cloakIpc.clearClipboard().catch(() => {}); }
  }, []);
  const reloadStatus = useCallback(async () => {
    if (!active.current) return;
    const seq = statusSeq.next();
    try {
      const next = await zcashRpc<ZcashStatusDto>("status");
      if (statusSeq.isCurrent(seq)) setStatus(next);
    } catch (error) {
      if (statusSeq.isCurrent(seq)) {
        setStatus(lastKnown);
        throw error;
      }
    }
  }, [statusSeq]);
  const { run: refresh, error: statusError, clearError: clearStatusError } = useGuardedAsync(reloadStatus);
  useEffect(() => {
    void refresh();
    return clearSensitiveClipboard;
  }, [refresh, clearSensitiveClipboard]);
  useTauriEvent(cloakIpc.onStateChanged, () => { void refresh(); });
  useTauriEvent(cloakIpc.onTorChanged, () => { void refresh(); });
  const runKey = (key: string, fn: () => Promise<void>) => void op.run(key, fn);
  const runStatus = (key: string, fn: () => Promise<ZcashStatusDto>, after?: () => void) => void op.run(key, async () => {
    const seq = statusSeq.next();
    if (key === "sync") setStatus(lastKnown);
    const next = await fn();
    if (statusSeq.isCurrent(seq)) {
      setStatus(next);
      clearStatusError();
    }
    if (active.current) after?.();
  });
  const closeCreated = () => { setModal(null); setCreatedSeed(null); clearSensitiveClipboard(); };
  const openModal = (m: typeof modal) => { op.clearError(); setModal(m); };
  const closeModal = () => { op.clearError(); setModal(null); };

  const copyZcash = (text: string, sensitive: boolean, label: string) => runKey("copy", async () => {
    const s = await zcashRpc<number>("copySecret", { text, sensitive });
    if (sensitive) copiedSensitiveRef.current = true;
    onAnnounce(`${label} copied (${sensitive ? "auto-" : ""}clears in ${s}s)`);
  });
  if (!status) return statusError ? (
    <div className="space-y-2">
      <TechnicalErrorBanner error={statusError} />
      <button type="button" className="cloak-btn-secondary" onClick={() => void refresh()}>Retry Zcash</button>
    </div>
  ) : <div role="status" className="py-8 text-[0.8125rem] text-sec">Loading Zcash Private Funds…</div>;
  const sending = op.isBusy("send"), preparing = op.isBusy("prepare"), locking = op.isBusy("lock") || op.isBusy("forget"), txLocked = sending || locking;
  const onlineAllowed = status.transportMode === "tor" || status.transportMode === "directDegraded", ua = status.receiveAddress?.unifiedAddress ?? status.opened?.unifiedAddress ?? null, tBadge = T_BADGE[status.transportMode];
  const hasUnknown = status.pendingTxids.length > 0, restoreWords = restoreForm.phrase.trim() ? restoreForm.phrase.trim().split(/\s+/).length : 0, memoByteCount = utf8Bytes(sendForm.memo);
  const passphraseMissing = status.secretBacking.requiresPassphrase && unlockPass.trim().length < 12;
  const birthdayCheck = parseBirthday(restoreForm.birthday);
  const disagreement = status.networkDisagreement?.trim();
  const balances = status.balanceRead === "unavailable" ? null : status.lastKnownBalances ?? status.balances;
  const balanceReadSucceeded = !disagreement && status.balanceRead === "current";
  const historyReadSucceeded = !disagreement && status.historyRead === "current";
  const historyUnavailable = status.historyRead === "unavailable" || (!status.historyRead && !status.history.length);
  const syncPct = balanceReadSucceeded && balances && balances.chainTipHeight > 0 && balances.syncedHeight <= balances.chainTipHeight
    ? Math.floor(balances.syncedHeight * 100 / balances.chainTipHeight) : null;
  const balanceSummary = !balances ? "Balance unavailable"
    : !balanceReadSucceeded ? "Last known balance · may be out of date"
    : syncPct != null ? `Last sync height ${formatInt(balances.syncedHeight)} / ${formatInt(balances.chainTipHeight)} (${syncPct}%)`
    : balances.syncedHeight > 0 ? `Last sync height ${formatInt(balances.syncedHeight)}`
    : "Sync to scan";
  const balanceAmount = (value: number) => Number.isFinite(value) ? formatZatoshis(value) : "—";
  const availableLabel = balanceReadSucceeded ? "Available when last checked" : "Last known available amount";
  const available = balances ? `${availableLabel}: ${balanceAmount(balances.availableZatoshis)}` : "Balance unavailable";
  const historyTitle = historyUnavailable ? "Shielded Activity"
    : historyReadSucceeded ? "Shielded activity when last checked" : "Last known shielded activity";
  const emptyHistory = historyUnavailable ? "Activity unavailable."
    : historyReadSucceeded ? "No shielded transactions at the last check. Copy your Unified Address above to receive Testnet ZEC, then click Sync."
    : "No transactions in the last available history.";
  const visiblePending = showAllPending ? status.pendingTxids : status.pendingTxids.slice(0, 3);

  return (
    <div className="space-y-4 min-w-0">
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-[8px] border border-hairline bg-subtle px-4 py-3 min-w-0">
        <div className="flex flex-wrap items-center gap-2 min-w-0 max-w-full"><IntegrationLogo id="zcash" className="h-4 w-4 shrink-0" /><StatusPill tone="amber">Zcash Testnet Beta</StatusPill><StatusPill tone={tBadge.tone}>{tBadge.label}</StatusPill><span className={`inline-flex items-center gap-1 text-xs ${status.secretBacking.isOsManaged ? "text-sec" : "text-warn font-medium"}`} title={status.secretBacking.description}><KeyRound aria-hidden="true" className="h-3 w-3 shrink-0" />{status.secretBacking.label}</span></div>
        <div className="flex flex-wrap items-center gap-2 min-w-0 max-w-full">
          <button type="button" disabled={txLocked} title={status.endpoint} className="cloak-btn-secondary inline-flex items-center gap-1 max-w-full sm:max-w-[280px] min-w-0 text-xs" onClick={() => { setEndpointDraft(status.endpoint); openModal("endpoint"); }}><span className="shrink-0">Server:</span><Ltr className="min-w-0 flex-1 truncate">{formatEndpointLabel(status.endpoint)}</Ltr></button>
          {status.isOpen && <button type="button" disabled={txLocked || op.isBusy("sync")} className="cloak-btn-secondary text-xs" onClick={() => runStatus("lock", () => zcashRpc<ZcashStatusDto>("lock"), () => { setRevealedSeed(null); clearSensitiveClipboard(); })}>Lock</button>}
        </div>
      </div>
      <Disclosure title="How it works" subtitle="Separate 24-word Zcash wallet · Testnet Beta" open={howItWorksOpen} onToggle={() => setHowItWorksOpen((v) => !v)}>
        <p className="text-xs text-sec">{status.secretBacking.description}</p>
        <ul className="space-y-2 text-xs text-sec">{GUIDE_ITEMS.map(([title, body]) => <li key={title} className="rounded-[7px] border border-hairline bg-card p-2.5 space-y-0.5"><p className="font-semibold text-ink">{title}</p><p className="leading-relaxed">{body}</p></li>)}</ul>
        <OutsideLink href="https://regents.sh/docs/cloak/wallets" label="Wallet Guide" />
      </Disclosure>
      <TransportStatusBanners transportMode={status.transportMode === "directDegraded" ? undefined : status.transportMode} sidecarVerified={status.sidecarVerified} sidecarMessage={status.sidecarMessage} sidecarTitle="Zcash wallet engine not installed or unverified" onStartTor={onStartTor ?? onOpenPrivateCloud} onOpenGeneral={onOpenGeneral} />
      {disagreement && (
        <AlertBanner tone="warn" role="alert" title="Zcash network disagreement">
          <p dir="auto">The server reported a different network state than expected. Check the Server setting before retrying.</p>
          <p dir="auto" className="text-sec">{disagreement}</p>
        </AlertBanner>
      )}
      {hasUnknown && (
        <AlertBanner tone="warn" role="alert" title="Post-Broadcast Reconciliation Required" actions={<button type="button" className="cloak-btn-primary" disabled={!onlineAllowed || txLocked || op.isBusy("reconcile")} onClick={() => runKey("reconcile", async () => { await zcashRpc("reconcile"); await reloadStatus(); onAnnounce("Zcash reconciliation completed"); })}>Reconcile ({formatInt(status.pendingTxids.length)})</button>}>
          <p dir="auto" className="text-sec">{plural(status.pendingTxids.length, "transaction", "transactions")} signed and persisted locally before broadcast confirmation completed. Reconcile before sending again.</p>
          <ul className="mt-1.5 space-y-1">
            {visiblePending.map((txid) => (
              <li key={txid} className="flex items-center justify-between gap-2 rounded bg-card/70 border border-hairline px-2 py-1 text-[0.6875rem]">
                <code dir="ltr" title={txid} className="font-mono-cloak min-w-0 truncate [unicode-bidi:isolate]">{shortMiddle(txid, 14, 10)}</code>
                <CopyButton value={txid} label="Copy" size="xs" ariaLabel="Copy pending transaction ID" onCopy={() => copyZcash(txid, false, "Pending transaction ID")} />
              </li>
            ))}
          </ul>
          {status.pendingTxids.length > 3 && <button type="button" onClick={() => setShowAllPending((v) => !v)} className="mt-1 text-[0.6875rem] font-medium text-ink underline cursor-pointer">{showAllPending ? "Show fewer pending IDs" : `Show all ${formatInt(status.pendingTxids.length)} pending IDs`}</button>}
        </AlertBanner>
      )}
      <TechnicalErrorBanner error={statusError} />
      <TechnicalErrorBanner error={op.error} />
      {status.secretBacking.requiresPassphrase && <SectionCard title="Explicit Zcash Unlock Passphrase (Linux)" subtitle="Freedesktop Secret Service is unavailable. Cloak refuses silent LocalKeyFile fallback and requires an explicit passphrase (≥12 non-whitespace chars)." className="p-4 space-y-1.5"><input type="password" value={unlockPass} onChange={(e) => setUnlockPass(e.target.value)} placeholder="Enter unlock passphrase (≥12 characters)" className="cloak-input w-full" />{passphraseMissing && <p className="text-[0.71875rem] text-warn">Enter at least 12 non-whitespace characters above before creating, restoring, or unlocking.</p>}</SectionCard>}
      {!status.hasWallet ? (
        <WalletEmptyOrLockedCard mode="empty" title="Private Zcash (ZEC) Wallet" subtitle="Private Zcash on Testnet Beta with its own 24-word recovery phrase, encrypted locally and routed over Tor." primaryLabel="Create 24-word Wallet" secondaryLabel="Restore 24-word Seed" busy={op.isBusy("create") || op.isBusy("restore")} disabled={!status.sidecarVerified || passphraseMissing}
          onPrimary={() => runKey("create", async () => { const seq = statusSeq.next(); const res = await zcashRpc<{ mnemonic24: string; birthdayHeight: number; useQsk: boolean; status: ZcashStatusDto }>("create", { unlockPassphrase: unlockPass || undefined }); setCreatedSeed({ mnemonic24: res.mnemonic24, birthdayHeight: res.birthdayHeight, useQsk: res.useQsk }); if (statusSeq.isCurrent(seq)) setStatus(res.status); openModal("create"); })}
          onSecondary={() => openModal("restore")} />
      ) : !status.isOpen ? (
        <WalletEmptyOrLockedCard mode="locked" title="Zcash Wallet Locked" subtitle="Unlock your local Zcash vault to view private balances, receive address, and activity." primaryLabel="Unlock Zcash Wallet" busy={op.isBusy("unlock")} disabled={!status.sidecarVerified || passphraseMissing} onPrimary={() => runStatus("unlock", () => zcashRpc<ZcashStatusDto>("unlock", { unlockPassphrase: unlockPass || undefined }))} />
      ) : <>
        <SectionCard title="Shielded Balance" subtitle={balanceSummary} className="p-5 space-y-3" actions={<div className="flex flex-wrap gap-2"><button type="button" className="cloak-btn-primary inline-flex items-center gap-1.5" disabled={!onlineAllowed || txLocked || hasUnknown || (status.balances?.availableZatoshis ?? 0) === 0} title={hasUnknown ? "Reconcile pending broadcast before sending again" : (status.balances?.availableZatoshis ?? 0) === 0 ? "Sync or receive shielded ZEC before sending" : undefined} onClick={() => openModal("send")}><Send aria-hidden="true" className="h-3.5 w-3.5 shrink-0" /><span>Send ZEC</span></button><RefreshButton busy={op.isBusy("sync")} disabled={!onlineAllowed || txLocked} label="Sync" busyLabel="Syncing…" onClick={() => runStatus("sync", () => zcashRpc<ZcashStatusDto>("sync"))} />{status.network === "testnet" && (status.balances?.totalZatoshis ?? 0) === 0 && (status.balances?.pendingZatoshis ?? 0) === 0 && ua && <button type="button" className="cloak-btn-secondary inline-flex items-center gap-1.5" title="Copies your shielded Unified Address and opens the public Zcash Testnet faucet in your browser." onClick={() => openModal("faucet")}><Droplet aria-hidden="true" className="h-3.5 w-3.5 shrink-0" /><span>Get Testnet ZEC</span></button>}</div>}>
          {balances && <>
            <div className="min-w-0"><p className="text-[0.6875rem] font-medium text-sec" title="Exact integer zatoshis">{availableLabel}</p><p className="text-[clamp(1.25rem,5.5vw,1.625rem)] leading-tight font-semibold tracking-tight tabular-nums [overflow-wrap:anywhere]"><Ltr>{balanceAmount(balances.availableZatoshis)}</Ltr></p></div>
            <div className="flex flex-wrap gap-x-4 gap-y-1 text-xs tabular-nums text-sec"><span dir="auto">Total: <Ltr>{balanceAmount(balances.totalZatoshis)}</Ltr></span><span dir="auto" className={balances.pendingZatoshis > 0 ? "text-warn font-medium" : undefined}>Pending: <Ltr>{balanceAmount(balances.pendingZatoshis)}</Ltr></span><span dir="auto">Locked: <Ltr>{balanceAmount(balances.lockedZatoshis)}</Ltr></span></div>
          </>}
          {syncPct != null && <ProgressBar percent={syncPct} tone="info" label="Last recorded Zcash sync progress" />}
        </SectionCard>
        {ua && <SectionCard title="Receive (Private Address)" subtitle="Shielded Unified Address — never exposes a transparent address." className="p-4"><div className="flex flex-col sm:flex-row sm:items-center gap-4 min-w-0"><div className="shrink-0"><QrCodeSvg value={ua} size={112} ariaLabel="Zcash shielded Unified Address QR code" /></div><div className="min-w-0 w-full sm:flex-1 space-y-2"><div className="rounded-[7px] bg-subtle border border-hairline px-3 py-2 min-w-0"><code dir="ltr" className="block font-mono-cloak text-xs break-all [unicode-bidi:isolate]">{ua}</code></div><CopyButton value={ua} label="Copy address" size="sm" onCopy={() => copyZcash(ua, false, "Unified address")} /></div></div></SectionCard>}
        <SectionCard title={historyTitle} subtitle="Sender notes are shown as plain text only and never shared with AI." className="p-5 space-y-3">
          <PaginatedList items={historyUnavailable ? [] : status.history} className="divide-y divide-hairline" empty={<p dir="auto" className="text-[0.8125rem] text-sec">{emptyHistory}</p>} renderItem={(item) => {
            const isIn = item.direction.toLowerCase() === "incoming" || item.direction.toLowerCase() === "received";
            const trimmedMemo = item.memoUntrusted?.trim() ?? "";
            return (
              <li key={item.id} className="py-2.5 space-y-1.5 min-w-0">
                <div className="flex flex-wrap items-center justify-between gap-x-2 gap-y-1 text-[0.8125rem] min-w-0">
                  <div className="flex flex-wrap items-center gap-1.5 min-w-0 max-w-full">
                    {isIn ? <ArrowDownLeft aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-ok" /> : <ArrowUpRight aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-sec" />}
                    <strong className="capitalize">{item.direction}</strong>
                    <span className={`text-[0.6875rem] ${item.status === "confirmed" ? "text-muted" : "text-warn font-medium"}`}>{humanToken(item.status)}</span>
                    {item.pool && <span className="text-[0.6875rem] text-muted">· {humanToken(item.pool)}</span>}
                  </div>
                  <Ltr className="shrink-0 font-semibold tabular-nums">{`${isIn ? "+" : "−"}${formatZatoshis(Math.abs(item.amountZatoshis))}`}</Ltr>
                </div>
                <div className="flex flex-wrap items-center justify-between gap-2 text-[0.6875rem] text-sec min-w-0">
                  <div className="flex min-w-0 max-w-full items-center gap-1.5"><code dir="ltr" title={item.txid} className="truncate font-mono-cloak [unicode-bidi:isolate]">{shortMiddle(item.txid, 14, 10)}</code><CopyButton value={item.txid} label="Copy" size="xs" ariaLabel="Copy transaction ID" onCopy={() => copyZcash(item.txid, false, "Transaction ID")} /></div>
                  <div className="flex flex-wrap gap-3 tabular-nums">{item.height != null && <span>Block {formatInt(item.height)}</span>}{item.feeZatoshis != null && item.feeZatoshis > 0 && <span>Fee <Ltr>{formatZatoshis(item.feeZatoshis)}</Ltr></span>}</div>
                </div>
                {trimmedMemo && (
                  <div className="rounded bg-subtle border border-hairline px-2.5 py-1.5 space-y-1 min-w-0">
                    <span className="block text-[0.625rem] text-sec">Sender note (plain text only — never shared with AI)</span>
                    <ExpandableText text={item.memoUntrusted ?? trimmedMemo} threshold={55} className="font-mono-cloak text-[0.71875rem] text-ink whitespace-pre-wrap [overflow-wrap:anywhere]" />
                  </div>
                )}
              </li>
            );
          }} />
        </SectionCard>
        <SectionCard title="Transport & Isolated Recovery" subtitle={status.opened?.birthdayHeight != null ? `Birthday height ${formatInt(status.opened.birthdayHeight)} · Quantum-safe key (QSK): ${status.opened.useQsk === false ? "Off" : "Enabled"}` : undefined} className="p-4 space-y-3" actions={<div className="flex flex-wrap gap-2"><button type="button" disabled={txLocked || op.isBusy("reveal")} className="cloak-btn-secondary inline-flex items-center gap-1.5 text-xs" onClick={() => runKey("reveal", async () => setRevealedSeed((await zcashRpc<{ mnemonic24: string }>("revealSeed", { unlockPassphrase: unlockPass || undefined })).mnemonic24))}><Eye aria-hidden="true" className="h-3.5 w-3.5 shrink-0" /><span>Reveal 24-word Seed</span></button><button type="button" disabled={txLocked} className="cloak-btn-danger inline-flex items-center gap-1.5 text-xs" onClick={() => openModal("forget")}><Trash2 aria-hidden="true" className="h-3.5 w-3.5 shrink-0" /><span>Forget</span></button></div>}>
          <label className="inline-flex items-start gap-2 text-[0.8125rem] cursor-pointer"><input type="checkbox" className="mt-0.5 shrink-0" disabled={txLocked || op.isBusy("policy")} checked={status.zcashAllowDirectWithoutTor} onChange={(e) => runStatus("policy", () => zcashRpc<ZcashStatusDto>("setTransportPolicy", { zcashAllowDirectWithoutTor: e.target.checked }))} /><span>Explicitly allow Direct clearnet in All modes (off by default; ignored in Local only / Anon only)</span></label>
          {revealedSeed && <SeedBackupBlock phrase={revealedSeed} ariaLabel="24-word Zcash recovery seed" onCopySecret={() => copyZcash(revealedSeed, true, "Zcash seed")} onHide={() => setRevealedSeed(null)} />}
        </SectionCard>
      </>}
      <Modal open={modal === "create" && createdSeed !== null} onClose={closeCreated} title="Back up your 24-word Zcash seed" subtitle="Write down all 24 words and your birthday height. Separate from EVM 12-word phrases and .cloakvault v1 exports.">
        {createdSeed && <div className="space-y-3 text-[0.8125rem]"><SeedBackupBlock phrase={createdSeed.mnemonic24} ariaLabel="24-word Zcash recovery seed" onCopySecret={() => copyZcash(createdSeed.mnemonic24, true, "Zcash seed")} onHide={closeCreated} extra={<button type="button" className="cloak-btn-primary" onClick={closeCreated}>I wrote down all 24 words</button>} /><p className="text-sec tabular-nums">Birthday height: {formatInt(createdSeed.birthdayHeight)} · Quantum-safe key (QSK): {createdSeed.useQsk ? "Enabled" : "Off"}</p></div>}
      </Modal>
      <Modal open={modal === "restore"} busy={op.isBusy("restore")} onClose={() => { if (!op.isBusy("restore")) closeModal(); }} title="Restore 24-word Zcash Wallet" subtitle="12-word EVM Private Funds phrases are never valid for Zcash.">
        <div className="space-y-3">
          <TechnicalErrorBanner error={op.error} />
          <FormRow label={`24-word Zcash recovery phrase (${restoreWords} / 24 words)`} actions={<button type="button" className="inline-flex items-center gap-1 text-[0.6875rem] font-medium text-sec hover:text-ink cursor-pointer" onClick={() => setShowRestorePhrase((v) => !v)}>{showRestorePhrase ? <EyeOff aria-hidden="true" className="h-3 w-3" /> : <Eye aria-hidden="true" className="h-3 w-3" />}{showRestorePhrase ? "Hide" : "Show"}</button>}>
            {showRestorePhrase ? <textarea rows={3} value={restoreForm.phrase} onChange={(e) => setRestoreForm((p) => ({ ...p, phrase: e.target.value }))} placeholder="word1 word2 … word24" className="cloak-input font-mono-cloak w-full resize-y" /> : <input type="password" value={restoreForm.phrase} onChange={(e) => setRestoreForm((p) => ({ ...p, phrase: e.target.value }))} placeholder="word1 word2 … word24" className="cloak-input font-mono-cloak w-full" />}
            {restoreWords === 12 && <p className="text-[0.71875rem] text-warn">That looks like a 12-word EVM phrase. Zcash requires its own 24-word seed.</p>}
          </FormRow>
          <FormRow label="Birthday height (optional — speeds up initial scan)" error={!birthdayCheck.ok ? birthdayCheck.error : undefined}><input type="text" value={restoreForm.birthday} onChange={(e) => setRestoreForm((p) => ({ ...p, birthday: e.target.value }))} placeholder="e.g. 2800000" className="cloak-input w-full tabular-nums" /></FormRow>
          <ConfirmActionBar confirmLabel="Restore Zcash Wallet" busy={op.isBusy("restore")} disabled={restoreWords !== 24 || !birthdayCheck.ok} onCancel={() => { if (!op.isBusy("restore")) closeModal(); }} onConfirm={() => { if (!birthdayCheck.ok) return; runStatus("restore", () => zcashRpc<ZcashStatusDto>("restore", { mnemonic24: restoreForm.phrase, birthdayHeight: birthdayCheck.value, unlockPassphrase: unlockPass || undefined }), () => { setRestoreForm({ phrase: "", birthday: "" }); setShowRestorePhrase(false); closeModal(); onAnnounce("Zcash wallet restored"); }); }} />
        </div>
      </Modal>
      <Modal open={modal === "send"} busy={sending || preparing} editing={Boolean(review)} onClose={() => { if (!sending && !preparing) { closeModal(); setReview(null); } }} title={review ? "Review Exact Zcash Send" : "Send Zcash (ZEC)"} subtitle={review ? "Verify every field before owner confirmation." : `${available} · Route: ${tBadge.label}`}>
        <div className="space-y-3 text-[0.8125rem]">
          <TechnicalErrorBanner error={op.error} />
          {review ? <>
            <p><strong className="text-ink">Recipient:</strong> <code dir="ltr" className="font-mono-cloak break-all [unicode-bidi:isolate]">{review.recipient}</code></p>
            <p><strong className="text-ink">Pool / Privacy:</strong> {review.poolEffect} · <strong className="text-ink">Route:</strong> {tBadge.label}</p>
            <p className="tabular-nums"><strong className="text-ink">Amount:</strong> <Ltr>{formatZatoshis(review.amountZatoshis)}</Ltr> · <strong className="text-ink">Fee:</strong> <Ltr>{formatZatoshis(review.feeZatoshis)}</Ltr> · <strong className="text-ink">Exact Total:</strong> <Ltr>{formatZatoshis(review.totalZatoshis)}</Ltr></p>
            <p className="text-sec tabular-nums">Expiry height: {formatInt(review.expiryHeight)} (~{plural(review.expectedConfirmations, "confirmation", "confirmations")})</p>
            {review.memo?.trim() && <p dir="auto" className="font-mono-cloak rounded bg-subtle border border-hairline p-2 whitespace-pre-wrap [overflow-wrap:anywhere]">Encrypted memo: {review.memo}</p>}
            <ConfirmActionBar left={<button type="button" disabled={sending} className="cloak-btn-secondary" onClick={() => setReview(null)}>Back</button>} confirmLabel="Approve & Broadcast" busyLabel="Proving & Broadcasting…" busy={sending} onCancel={() => { if (!sending) { setReview(null); closeModal(); } }} onConfirm={() => runKey("send", async () => { await zcashRpc("authorizeAndSend", { reviewId: review.reviewId }); setReview(null); closeModal(); await reloadStatus(); onAnnounce("Zcash shielded transaction submitted"); })} />
          </> : <>
            <FormRow label="Shielded Unified Address or ZIP-321 URI"><input type="text" value={sendForm.recipient} onChange={(e) => setSendForm((p) => ({ ...p, recipient: e.target.value }))} placeholder="utest1… or zcash:…" className="cloak-input font-mono-cloak w-full" /></FormRow>
            <FormRow label="Amount (ZEC, up to 8 decimal places)"><input type="text" value={sendForm.amountZec} onChange={(e) => setSendForm((p) => ({ ...p, amountZec: e.target.value }))} placeholder="0.01" className="cloak-input w-full tabular-nums" /></FormRow>
            <FormRow label={`Encrypted shielded memo (optional · ${memoByteCount} / 512 bytes)`}><textarea rows={3} value={sendForm.memo} onChange={(e) => setSendForm((p) => ({ ...p, memo: e.target.value }))} placeholder="Optional encrypted memo" className="cloak-input w-full resize-y" />{memoByteCount > 512 && <p className="text-[0.71875rem] text-err">Memo exceeds Zcash’s 512-byte encrypted limit.</p>}</FormRow>
            <ConfirmActionBar confirmLabel="Review Send" busy={preparing} disabled={!sendForm.recipient.trim() || !sendForm.amountZec.trim() || memoByteCount > 512} onCancel={() => { if (!preparing) closeModal(); }} onConfirm={() => runKey("prepare", async () => setReview(await zcashRpc<ZcashPreparedPaymentDto>("preparePayment", sendForm)))} />
          </>}
        </div>
      </Modal>
      <Modal open={modal === "endpoint"} busy={op.isBusy("endpoint")} onClose={() => { if (!op.isBusy("endpoint")) closeModal(); }} title="Zcash Server" subtitle="Single-endpoint isolation: :443, :9067, or validated custom TLS port ≥1024.">
        <div className="space-y-3">
          <TechnicalErrorBanner error={op.error} />
          <div className="flex flex-wrap gap-2 text-xs">
            <button type="button" className="cloak-btn-secondary" onClick={() => setEndpointDraft("")}>Default (testnet.zec.rocks:443)</button>
            <button type="button" className="cloak-btn-secondary" onClick={() => setEndpointDraft("lightwalletd.testnet.electriccoin.co:9067")}>Fallback (:9067)</button>
          </div>
          <FormRow label="host:port (blank = default)"><input type="text" value={endpointDraft} onChange={(e) => setEndpointDraft(e.target.value)} placeholder="testnet.zec.rocks:443" className="cloak-input font-mono-cloak w-full" /></FormRow>
          <ConfirmActionBar confirmLabel="Save Server" busy={op.isBusy("endpoint")} onCancel={() => { if (!op.isBusy("endpoint")) closeModal(); }} onConfirm={() => runStatus("endpoint", () => zcashRpc<ZcashStatusDto>("setEndpoint", { endpoint: endpointDraft }), () => closeModal())} />
        </div>
      </Modal>
      <ExternalBrowserConfirmModal url={modal === "faucet" && ua ? "https://faucet.testnet.z.cash" : null} title="Testnet Faucet" confirmLabel="Open Faucet" onClose={closeModal} onAnnounce={onAnnounce}
        body={ua ? <div className="space-y-2.5"><p className="text-[13px] text-sec leading-relaxed break-words">Copy your shielded Testnet Unified Address below and open https://faucet.testnet.z.cash in your browser. External faucets can observe your IP unless opened over Tor Browser.</p><CopyButton value={ua} label="Copy Address" size="sm" onCopy={() => copyZcash(ua, false, "Unified address")} /></div> : undefined} />
      <ForgetWalletModal open={modal === "forget"} title="Forget Zcash Wallet?" holdLabel="Hold to Forget Zcash" busy={txLocked} onClose={closeModal}
        body={<><TechnicalErrorBanner error={op.error} /><p>Removes local Zcash data and sealed keys for {status.network}. EVM wallets are unaffected.</p></>}
        onConfirm={() => runStatus("forget", () => zcashRpc<ZcashStatusDto>("forget"), () => { closeModal(); setRevealedSeed(null); clearSensitiveClipboard(); })} />
    </div>
  );
}
export default ZcashWalletView;
