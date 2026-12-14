import { useState, type ReactNode } from "react";
import { KeyRound, Loader2, Lock, QrCode, ShieldAlert, Sparkles, Wallet } from "lucide-react";
import type { TransportMode } from "../types/shieldedWallet";
import { ConfirmModal, HoldToConfirmButton, Modal } from "./Controls";
import { AlertBanner, CopyButton, FormRow, PresetChips, SectionCard, SeedPhraseGrid } from "./primitives";
import { InlineTorBanner } from "./NetworkTrafficSigil";
import { OutsideLink } from "./Feedback";

export const TransportStatusBanners = ({ transportMode, sidecarVerified = true, sidecarMessage, sidecarTitle = "Wallet engine not ready", onStartTor, onOpenGeneral }: {
  transportMode?: TransportMode | null; sidecarVerified?: boolean; sidecarMessage?: string | null; sidecarTitle?: string; onStartTor?: () => void; onOpenGeneral?: () => void;
}) => (
  <>
    {!sidecarVerified && sidecarMessage && <AlertBanner tone="warn" role="alert" icon={<ShieldAlert aria-hidden="true" className="h-4 w-4" />} title={sidecarTitle} actions={<OutsideLink href="https://github.com/regents-ai/cloak/releases" label="Download Cloak" />}><p className="text-sec">{sidecarMessage}</p></AlertBanner>}
    {transportMode === "offline" && <AlertBanner tone="info" title="Offline mode — network actions paused" actions={onOpenGeneral ? <button type="button" className="cloak-btn-secondary" onClick={onOpenGeneral}>Open Connections</button> : undefined}><p className="text-sec">Switch Allowed connections in Settings to sync or send transactions.</p></AlertBanner>}
    {transportMode === "torRequiredUnavailable" && onStartTor && <InlineTorBanner message="Tor is required for private network traffic, but Tor is currently stopped." running={false} onStart={onStartTor} />}
    {transportMode === "directDegraded" && <AlertBanner tone="warn" title="Direct connection active (Tor is off)" actions={onStartTor ? <button type="button" className="cloak-btn-secondary" onClick={onStartTor}>Start Tor</button> : undefined}><p className="text-sec">Network endpoints can see your IP address until Tor is started.</p></AlertBanner>}
  </>
);

export const WalletEmptyOrLockedCard = ({ mode, title, subtitle, primaryLabel, onPrimary, secondaryLabel, onSecondary, busy = false, disabled = false, children }: {
  mode: "empty" | "locked"; title: string; subtitle: ReactNode; primaryLabel: string; onPrimary: () => void;
  secondaryLabel?: string; onSecondary?: () => void; busy?: boolean; disabled?: boolean; children?: ReactNode;
}) => (
  <SectionCard className="p-6 text-center space-y-3">
    <div className="mx-auto inline-flex h-10 w-10 items-center justify-center rounded-full bg-subtle border border-hairline text-sec">{mode === "locked" ? <Lock aria-hidden="true" className="h-5 w-5" /> : <Wallet aria-hidden="true" className="h-5 w-5" />}</div>
    <div className="space-y-1 max-w-md mx-auto"><h2 className="text-[15px] font-semibold">{title}</h2><p className="text-[12.5px] text-sec">{subtitle}</p></div>
    {children}
    <div className="flex flex-wrap items-center justify-center gap-2 pt-1">
      <button type="button" disabled={busy || disabled} onClick={onPrimary} className="cloak-btn-primary">{busy ? "Working…" : primaryLabel}</button>
      {secondaryLabel && onSecondary && <button type="button" disabled={busy || disabled} onClick={onSecondary} className="cloak-btn-secondary">{secondaryLabel}</button>}
    </div>
  </SectionCard>
);

export const SeedBackupBlock = ({ phrase, ariaLabel, onCopySecret, onHide, onAnnounce, extra }: {
  phrase: string; ariaLabel: string; onCopySecret: () => Promise<void> | void; onHide: () => void; onAnnounce?: (msg: string) => void; extra?: ReactNode;
}) => (
  <div className="space-y-3">
    <SeedPhraseGrid phrase={phrase} ariaLabel={ariaLabel} />
    <div className="flex flex-wrap items-center justify-between gap-2">
      <div className="flex flex-wrap items-center gap-2"><CopyButton value={phrase} label="Copy recovery phrase" onCopy={onCopySecret} onAnnounce={onAnnounce} />{extra}</div>
      <button type="button" className="cloak-btn-secondary" onClick={onHide}>Hide phrase</button>
    </div>
  </div>
);

export const ForgetWalletModal = ({ open, title, body, holdLabel = "Hold to Forget Wallet", busy = false, onConfirm, onClose, useHold = true }: {
  open: boolean; title: string; body: ReactNode; holdLabel?: string; busy?: boolean; onConfirm: () => void | Promise<void>; onClose: () => void; useHold?: boolean;
}) => useHold ? (
  <Modal open={open} title={title} busy={busy} onClose={() => !busy && onClose()} maxWidth="max-w-md">
    <div className="space-y-4">
      <div className="text-[13px] text-sec leading-relaxed">{body}</div>
      <div className="flex justify-end gap-2"><button type="button" className="cloak-btn-secondary" disabled={busy} onClick={onClose}>Cancel</button><HoldToConfirmButton disabled={busy} onConfirm={onConfirm}>{holdLabel}</HoldToConfirmButton></div>
    </div>
  </Modal>
) : <ConfirmModal open={open} title={title} body={body} confirmLabel={holdLabel} busy={busy} danger onConfirm={() => void onConfirm()} onClose={onClose} />;

export const OperatingWalletCard = ({ title, address, balance, onCopyAddress, onShowQr, onRevealKey, onRefresh, refreshing = false, extra, onAnnounce }: {
  title: ReactNode; address: string; balance?: ReactNode; onCopyAddress?: () => void; onShowQr?: () => void; onRevealKey?: () => void;
  onRefresh?: () => void; refreshing?: boolean; extra?: ReactNode; onAnnounce?: (msg: string) => void;
}) => (
  <div className="cloak-subtle p-3 space-y-2">
    <div className="flex flex-wrap items-center justify-between gap-2">
      <div className="min-w-0"><p className="text-[12.5px] font-semibold">{title}</p><p className="font-mono-cloak text-[11.5px] text-sec truncate select-all" title={address}>{address}</p></div>
      {balance && <span className="text-[12.5px] font-semibold tabular-nums">{balance}</span>}
    </div>
    <div className="flex flex-wrap items-center gap-1.5">
      <CopyButton value={address} label="Copy address" size="sm" onCopy={onCopyAddress} onAnnounce={onAnnounce} />
      {onShowQr && <button type="button" className="cloak-btn-secondary py-0.5 px-2 text-[11px] inline-flex items-center gap-1" onClick={onShowQr}><QrCode aria-hidden="true" className="h-3 w-3" />QR</button>}
      {onRevealKey && <button type="button" className="cloak-btn-secondary py-0.5 px-2 text-[11px] inline-flex items-center gap-1" onClick={onRevealKey}><KeyRound aria-hidden="true" className="h-3 w-3" />Export Key</button>}
      {onRefresh && <button type="button" disabled={refreshing} className="cloak-btn-secondary py-0.5 px-2 text-[11px]" onClick={onRefresh}>{refreshing ? "Checking…" : "Check Balance"}</button>}
      {extra}
    </div>
  </div>
);

export const AmountPresetRow = <T extends string | number>({ id, label, value, onChange, presets, formatPreset, placeholder, disabled = false, hint, error }: {
  id: string; label: ReactNode; value: string; onChange: (next: string) => void; presets: readonly T[];
  formatPreset?: (v: T) => string; placeholder?: string; disabled?: boolean; hint?: ReactNode; error?: ReactNode;
}) => (
  <FormRow label={label} htmlFor={id} hint={hint} error={error} actions={<PresetChips options={presets} selected={presets.find((p) => String(p) === value.trim())} format={formatPreset} onSelect={(v) => onChange(String(v))} disabled={disabled} />}>
    <input id={id} type="text" inputMode="decimal" value={value} disabled={disabled} onChange={(e) => onChange(e.target.value)} placeholder={placeholder} className="cloak-input font-mono-cloak tabular-nums w-full" />
  </FormRow>
);

export function FreshRecipientButton({ busy, disabled = false, label = "Fresh address", onAllocate }: { busy: boolean; disabled?: boolean; label?: string; onAllocate: () => void | Promise<void> }) {
  const [localBusy, setLocalBusy] = useState(false), working = busy || localBusy;
  return (
    <button type="button" disabled={working || disabled} onClick={() => { setLocalBusy(true); void Promise.resolve(onAllocate()).finally(() => setLocalBusy(false)); }} className="cloak-btn-secondary py-0.5 px-2 text-[11px] inline-flex items-center gap-1 shrink-0">
      {working ? <Loader2 aria-hidden="true" className="h-3 w-3 animate-spin" /> : <Sparkles aria-hidden="true" className="h-3 w-3" />}{working ? "Creating…" : label}
    </button>
  );
}
