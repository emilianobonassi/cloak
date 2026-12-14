import { useEffect, useId, useMemo, useState, type ReactNode } from "react";
import { AlertTriangle, Check, CheckCircle2, Clock, Copy, Info, Loader2, Lock, Mic, Pause, Play, RefreshCw, ShieldAlert, ShieldCheck, Square } from "lucide-react";
import { encodeQrCode, qrMatrixToSvgPath } from "../lib/qrCode";
import { useAsyncAction, useCopyText, useQuoteCountdown } from "../lib/hooks";
import { downloadWord, formatBytesProgress, formatCountdown, formatInt } from "../lib/format";
import { summarizeTechnicalError, type PrivacyHint } from "../lib/shieldedWallet";
import { Disclosure, Modal, StatusPill, Switch } from "./Controls";

export type Tone = "info" | "ok" | "warn" | "err" | "neutral";
const TONE_CLASS: Record<Tone, string> = { info: "cloak-tone-info", ok: "cloak-tone-ok", warn: "cloak-tone-warn", err: "cloak-tone-err", neutral: "cloak-tone-neutral" };
const TONE_TEXT: Record<Tone, string> = { info: "text-info", ok: "text-ok", warn: "text-warn", err: "text-err", neutral: "text-sec" };
const TONE_ICON = { info: Info, ok: CheckCircle2, warn: AlertTriangle, err: ShieldAlert, neutral: Info };

export function SectionCard({ id, headingId, title, subtitle, icon, badge, actions, className = "", children }: {
  id?: string; headingId?: string; title?: ReactNode; subtitle?: ReactNode; icon?: ReactNode; badge?: ReactNode; actions?: ReactNode; className?: string; children: ReactNode;
}) {
  const autoId = useId(), hId = headingId ?? (title ? autoId : undefined);
  return (
    <section id={id} aria-labelledby={hId} className={`cloak-card p-4 space-y-3 ${className}`}>
      {(title || actions || badge) && (
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="min-w-0 max-w-full space-y-0.5">
            {title && <div className="flex min-w-0 max-w-full flex-wrap items-center gap-2">{icon}<h2 id={hId} dir="auto" className="text-[14px] font-semibold tracking-tight break-words">{title}</h2>{badge}</div>}
            {subtitle && <p dir="auto" className="text-[12px] text-sec break-words">{subtitle}</p>}
          </div>
          {actions && <div className="flex min-w-0 max-w-full flex-wrap items-center gap-2">{actions}</div>}
        </div>
      )}
      {children}
    </section>
  );
}

export const SubtlePanel = ({ className = "", children }: { className?: string; children: ReactNode }) => <div className={`cloak-subtle p-3 ${className}`}>{children}</div>;

export function AlertBanner({ tone = "info", title, icon, role, actions, className = "", children }: {
  tone?: Tone; title?: ReactNode; icon?: ReactNode; role?: "alert" | "status"; actions?: ReactNode; className?: string; children?: ReactNode;
}) {
  const Icon = TONE_ICON[tone];
  return (
    <div role={role ?? (tone === "err" ? "alert" : undefined)} className={`flex flex-wrap items-start gap-2.5 rounded-[8px] px-3 py-2.5 text-[12px] ${TONE_CLASS[tone]} ${className}`}>
      <span className={`mt-0.5 shrink-0 ${TONE_TEXT[tone]}`}>{icon ?? <Icon aria-hidden="true" className="h-4 w-4" />}</span>
      <div className="min-w-[min(100%,150px)] flex-1 space-y-1 [overflow-wrap:anywhere] select-text">{title && <p dir="auto" className="font-semibold break-words">{title}</p>}{children}</div>
      {actions && <div className="flex min-w-0 flex-wrap max-w-full items-center gap-1.5">{actions}</div>}
    </div>
  );
}

export function TechnicalErrorBanner({ error, className = "" }: { error: string | null; className?: string }) {
  if (!error) return null;
  const { summary, detail } = summarizeTechnicalError(error);
  return (
    <AlertBanner tone="err" role="alert" className={className}>
      <p className="break-words select-text">{summary}</p>
      {detail && (
        <details className="mt-1">
          <summary className="block w-full cursor-pointer text-[11px] font-medium text-sec">Technical details</summary>
          <div className="mt-1 space-y-1.5">
            <pre className="max-h-32 overflow-auto rounded bg-card p-2 font-mono-cloak text-[11px] whitespace-pre-wrap break-all select-text">{detail}</pre>
            <div className="flex justify-end"><CopyButton value={detail} label="Copy details" className="cloak-btn-secondary py-0.5 px-2 text-[11px]" /></div>
          </div>
        </details>
      )}
    </AlertBanner>
  );
}

export const MetricStrip = ({ items, cols = "grid-cols-2 sm:grid-cols-4", className = "" }: { items: Array<{ label: string; value: ReactNode; sub?: ReactNode; tone?: Tone; mono?: boolean }>; cols?: string; className?: string }) => (
  <dl className={`grid divide-y sm:divide-y-0 sm:divide-x divide-hairline rounded-[8px] border border-hairline bg-subtle tabular-nums ${cols} ${className}`}>
    {items.map((i) => (
      <div key={i.label} className="px-3 py-2 min-w-0">
        <dt className="text-[11px] text-muted truncate" title={i.label}>{i.label}</dt>
        <dd title={typeof i.value === "string" || typeof i.value === "number" ? String(i.value) : undefined} className={`mt-0.5 text-[13px] font-semibold [overflow-wrap:anywhere] ${i.mono ? "font-mono-cloak" : ""} ${i.tone ? TONE_TEXT[i.tone] : ""}`}>{i.value}</dd>
        {i.sub && <p title={typeof i.sub === "string" || typeof i.sub === "number" ? String(i.sub) : undefined} className="mt-0.5 text-[11px] text-sec truncate">{i.sub}</p>}
      </div>
    ))}
  </dl>
);

const KeyValueRow = ({ label, value, mono = false, badge, actions, className = "" }: { label: ReactNode; value: ReactNode; mono?: boolean; badge?: ReactNode; actions?: ReactNode; className?: string }) => (
  <div className={`flex flex-wrap items-center justify-between gap-2 text-[12px] ${className}`}>
    <span className="shrink-0 text-sec">{label}</span>
    <span className="flex max-w-full items-center gap-1.5 min-w-0"><span title={typeof value === "string" || typeof value === "number" ? String(value) : undefined} className={`font-medium tabular-nums truncate ${mono ? "font-mono-cloak" : ""}`}>{value}</span>{badge}{actions}</span>
  </div>
);

export const FormRow = ({ label, htmlFor, hint, error, actions, className = "", children }: { label: ReactNode; htmlFor?: string; hint?: ReactNode; error?: ReactNode; actions?: ReactNode; className?: string; children: ReactNode }) => (
  <div className={`space-y-1 ${className}`}>
    <div className="flex items-center justify-between gap-2"><label htmlFor={htmlFor} className="block text-[12px] font-medium text-sec">{label}</label>{actions}</div>
    {children}
    {hint && <p className="text-[11px] text-muted">{hint}</p>}
    {error && <p role="alert" className="text-[11.5px] text-err">{error}</p>}
  </div>
);

export function ToggleRow({ title, description, checked, onChange, disabled = false, badge, bordered = false, testId, children }: {
  title: ReactNode; description?: ReactNode; checked: boolean; onChange: (next: boolean) => void; disabled?: boolean; badge?: ReactNode; bordered?: boolean; testId?: string; children?: ReactNode;
}) {
  const switchId = useId();
  return (
    <div className={`flex items-start justify-between gap-3 ${bordered ? "border-t border-hairline pt-3" : ""}`}>
      <div className="min-w-0 space-y-0.5">
        <div className="flex flex-wrap items-center gap-2"><label htmlFor={switchId} dir="auto" className="text-[13px] font-medium cursor-pointer">{title}</label>{badge}</div>
        {description && <p dir="auto" className="text-[12px] text-sec">{description}</p>}{children}
      </div>
      <Switch id={switchId} testId={testId} checked={checked} onChange={onChange} disabled={disabled} label={typeof title === "string" ? title : "Toggle"} />
    </div>
  );
}

const COPY_SIZE_CLS = { md: "", sm: "py-0.5 px-2 text-[11px]", xs: "py-0 px-1.5 text-[10.5px]" } as const;

export function CopyButton({ value, label = "Copy", copiedLabel = "Copied", ariaLabel, onAnnounce, announceMsg, onCopy, size = "md", className = "cloak-btn-secondary" }: {
  value: string; label?: string; copiedLabel?: string; ariaLabel?: string; onAnnounce?: (msg: string) => void; announceMsg?: string; onCopy?: () => void | Promise<void>; size?: keyof typeof COPY_SIZE_CLS; className?: string;
}) {
  const { copiedKey, copy } = useCopyText((msg) => onAnnounce?.(announceMsg && msg.startsWith("Copied") ? announceMsg : msg));
  const [customCopied, setCustomCopied] = useState(false), copied = onCopy ? customCopied : copiedKey !== null;
  const handleClick = async () => {
    if (!onCopy) return void copy(value, label);
    try { await onCopy(); setCustomCopied(true); window.setTimeout(() => setCustomCopied(false), 1600); }
    catch (err) { onAnnounce?.(String(err)); }
  };
  return (
    <button type="button" onClick={() => void handleClick()} aria-label={ariaLabel ?? label} className={`${className} ${COPY_SIZE_CLS[size]} shrink-0 whitespace-nowrap inline-flex items-center gap-1.5`.trim()}>
      {copied ? <Check aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-ok" /> : <Copy aria-hidden="true" className="h-3.5 w-3.5 shrink-0" />}{copied ? copiedLabel : label}
    </button>
  );
}

export const CopyableField = ({ label, value, display, onAnnounce, badge, extra }: { label?: string; value: string; display?: string; onAnnounce?: (msg: string) => void; badge?: ReactNode; extra?: ReactNode }) => (
  <div className="cloak-subtle flex flex-wrap items-center justify-between gap-2 px-3 py-2">
    <div className="min-w-0 flex-1">
      {label && <div className="flex items-center gap-1.5"><span className="text-[11px] font-medium text-muted">{label}</span>{badge}</div>}
      <p className="font-mono-cloak text-[12px] select-all truncate" title={value}>{display ?? value}</p>
    </div>
    <div className="flex shrink-0 items-center gap-1.5">{extra}<CopyButton value={value} label="Copy" ariaLabel={label ? `Copy ${label}` : "Copy"} onAnnounce={onAnnounce} announceMsg={label ? `Copied ${label}` : "Copied to clipboard"} /></div>
  </div>
);

export const ConfirmActionBar = ({ cancelLabel = "Cancel", confirmLabel, busyLabel, busy = false, disabled = false, danger = false, submitType = "button", onCancel, onConfirm, left }: {
  cancelLabel?: string; confirmLabel: string; busyLabel?: string; busy?: boolean; disabled?: boolean; danger?: boolean; submitType?: "button" | "submit"; onCancel?: () => void; onConfirm?: () => void; left?: ReactNode;
}) => (
  <div className="flex flex-wrap items-center justify-between gap-2 pt-2">
    <div className="flex items-center gap-2">{left}</div>
    <div className="flex items-center gap-2">
      {onCancel && <button type="button" onClick={onCancel} disabled={busy} className="cloak-btn-secondary">{cancelLabel}</button>}
      <button type={submitType} onClick={submitType === "button" ? onConfirm : undefined} disabled={disabled || busy} className={danger ? "cloak-btn-danger" : "cloak-btn-primary"}>{busy ? (busyLabel ?? `${confirmLabel}…`) : confirmLabel}</button>
    </div>
  </div>
);

export const KvList = ({ rows, className = "space-y-1.5" }: { rows: Array<{ label: ReactNode; value: ReactNode; mono?: boolean; badge?: ReactNode; actions?: ReactNode; show?: boolean }>; className?: string }) => (
  <div className={className}>{rows.filter((r) => r.show !== false).map((r, i) => <KeyValueRow key={typeof r.label === "string" ? r.label : i} label={r.label} value={r.value} mono={r.mono} badge={r.badge} actions={r.actions} />)}</div>
);

export function QrCodeSvg({ value, size = 184, quietZone = 4, ariaLabel }: { value: string; size?: number; quietZone?: number; ariaLabel?: string }) {
  const svg = useMemo(() => { if (!value) return null; try { return qrMatrixToSvgPath(encodeQrCode(value), quietZone); } catch { return null; } }, [value, quietZone]);
  if (!value) return null;
  if (!svg) return <div role="status" className="mx-auto flex items-center justify-center rounded-[10px] border border-hairline bg-subtle p-3 text-center text-xs text-sec" style={{ width: size, height: size }}>QR unavailable — copy address</div>;
  return (
    <div className="mx-auto inline-block rounded-[10px] border border-hairline bg-white p-3 shadow-sm">
      <svg role="img" aria-label={ariaLabel ?? `QR code for ${value}`} width={size} height={size} viewBox={`0 0 ${svg.viewBoxSize} ${svg.viewBoxSize}`} shapeRendering="crispEdges"><rect width={svg.viewBoxSize} height={svg.viewBoxSize} fill="#ffffff" /><path d={svg.pathData} fill="#000000" /></svg>
    </div>
  );
}

export const PresetChips = <T extends string | number>({ options, selected, format = (v) => String(v), onSelect, disabled = false }: { options: readonly T[]; selected?: T; format?: (v: T) => string; onSelect: (v: T) => void; disabled?: boolean }) => (
  <div className="flex flex-wrap gap-1.5">
    {options.map((o) => <button key={String(o)} type="button" disabled={disabled} onClick={() => onSelect(o)} className={`rounded-[6px] border px-2.5 py-1 text-[11.5px] font-medium cursor-pointer disabled:opacity-45 ${selected === o ? "bg-cta text-cta-text border-transparent shadow-[0_1px_2px_rgba(0,0,0,0.12)]" : "bg-subtle text-sec border-hairline hover:bg-hover hover:text-ink hover:border-strong"}`}>{format(o)}</button>)}
  </div>
);

export const PrivacyHintsList = ({ hints, title = "Privacy Hints", symbol, compact = false, onSelectAmount }: { hints: PrivacyHint[]; title?: string; symbol?: string; compact?: boolean; onSelectAmount?: (amt: string) => void }) => hints.length === 0 ? null : (
  <div className="space-y-1.5" role="region" aria-label={title}>
    {!compact && <p className="text-[11.5px] font-semibold text-sec">{title}</p>}
    {hints.map((h) => (
      <AlertBanner key={h.id} tone={h.requiresAck ? "err" : h.severity === "caution" ? "warn" : "info"} title={h.title}
        actions={h.suggestedAmount && onSelectAmount ? <button type="button" className="cloak-btn-secondary whitespace-nowrap py-0.5 text-[11px]" onClick={() => onSelectAmount(h.suggestedAmount!)}>Snap to {h.suggestedAmount}{symbol ? ` ${symbol}` : ""}</button> : undefined}>
        <p className="text-[11.5px] text-sec [overflow-wrap:anywhere]">{h.detail}</p>
      </AlertBanner>
    ))}
  </div>
);

export const ShieldedQuoteReviewCard = ({ ariaLabel, approved, expired, secondsLeft, titles, approvedDetail, reasons, confirmLabel, confirmed, onConfirmedChange, canCheck, canConfirm, executing, busyLabel, actionLabel, onExecute, children }: {
  ariaLabel: string; approved: boolean; expired: boolean; secondsLeft: number; titles: { expired: string; approved: string; blocked: string };
  approvedDetail: ReactNode; reasons: Array<{ code: string; message: string }>; confirmLabel: ReactNode; confirmed: boolean; onConfirmedChange: (next: boolean) => void;
  canCheck: boolean; canConfirm: boolean; executing: boolean; busyLabel: string; actionLabel: string; onExecute: () => void; children: ReactNode;
}) => (
  <section className="cloak-card p-5 space-y-4" aria-label={ariaLabel}>
    <AlertBanner tone={approved && !expired ? "ok" : "err"} role={approved ? "status" : "alert"}
      icon={approved && !expired ? <ShieldCheck aria-hidden="true" className="h-4 w-4" /> : <ShieldAlert aria-hidden="true" className="h-4 w-4" />}
      title={expired ? titles.expired : approved ? titles.approved : titles.blocked}
      actions={<StatusPill tone={expired ? "red" : secondsLeft <= 25 ? "amber" : "neutral"} icon={<Clock aria-hidden="true" className="h-3 w-3" />}>{expired ? "Expired" : `${formatCountdown(secondsLeft)} left`}</StatusPill>}>
      {approved ? <p className="font-mono-cloak text-[11.5px] text-sec">{approvedDetail}</p> : <ul className="list-disc pl-4 space-y-0.5 text-[12px] text-err">{reasons.map((r, i) => <li key={`${r.code}-${i}`}>{r.message}</li>)}</ul>}
    </AlertBanner>
    {children}
    <div className="flex flex-wrap items-center justify-between gap-3 pt-3 border-t border-hairline">
      <label className="inline-flex items-center gap-2 text-[12.5px] cursor-pointer"><input type="checkbox" checked={confirmed} disabled={!canCheck} onChange={(e) => onConfirmedChange(e.target.checked)} /><span>{confirmLabel}</span></label>
      <button type="button" className="cloak-btn-primary inline-flex items-center gap-1.5" disabled={!canConfirm} onClick={onExecute}>{executing ? <Loader2 aria-hidden="true" className="h-3.5 w-3.5 animate-spin" /> : <Lock aria-hidden="true" className="h-3.5 w-3.5" />}<span>{executing ? busyLabel : actionLabel}</span></button>
    </div>
  </section>
);

export const ProgressBar = ({ percent, label, tone = "ok", height = "h-[5px]", className = "" }: { percent: number; label?: string; tone?: "ok" | "cta" | "warn" | "info" | "err"; height?: string; className?: string }) => {
  const clamped = Number.isFinite(percent) ? Math.max(0, Math.min(100, Math.round(percent))) : 0;
  const fill = tone === "cta" ? "bg-cta" : tone === "warn" ? "bg-warn" : tone === "err" ? "bg-err" : tone === "info" ? "bg-info" : "bg-ok";
  return <div role={label ? "progressbar" : undefined} aria-label={label} aria-valuemin={label ? 0 : undefined} aria-valuemax={label ? 100 : undefined} aria-valuenow={label ? clamped : undefined} className={`${height} w-full overflow-hidden rounded-full bg-hover ${className}`}><div className={`h-full w-full origin-left rtl:origin-right rounded-full transition-transform duration-150 ease-[var(--ease-out)] ${fill}`} style={{ transform: `scaleX(${clamped / 100})` }} /></div>;
};

export function CollapsiblePills({ items, limit = 4, className = "flex flex-wrap gap-1.5", pillClassName = "max-w-[220px] truncate rounded-full border border-hairline bg-subtle px-2 py-0.5 text-[11px] text-sec" }: { items: string[]; limit?: number; className?: string; pillClassName?: string }) {
  const [expanded, setExpanded] = useState(false);
  if (!items.length) return null;
  const shown = expanded ? items : items.slice(0, limit), hidden = items.length - shown.length;
  return (
    <div className={className}>
      {shown.map((item, i) => <span key={`${item}-${i}`} title={item} className={pillClassName}>{item}</span>)}
      {hidden > 0 && <button type="button" onClick={() => setExpanded(true)} className="rounded-full border border-strong bg-hover px-2 py-0.5 text-[11px] font-medium text-ink cursor-pointer">+{formatInt(hidden)} more</button>}
      {expanded && items.length > limit && <button type="button" onClick={() => setExpanded(false)} className="rounded-full border border-hairline bg-subtle px-2 py-0.5 text-[11px] text-sec cursor-pointer">Show less</button>}
    </div>
  );
}

export const ShowMoreFooter = ({ shown, total, step = 50, onMore, className = "pt-2" }: { shown: number; total: number; step?: number; onMore: () => void; className?: string }) =>
  total > shown ? <div className={className}><button type="button" onClick={onMore} className="cloak-btn-secondary w-full py-1 text-[11.5px] tabular-nums">Show {formatInt(Math.min(step, total - shown))} more ({formatInt(total - shown)} left)</button></div> : null;

export const SettingRow = ({ id, label, desc, extra, bordered = false, children }: { id?: string; label: ReactNode; desc?: ReactNode; extra?: ReactNode; bordered?: boolean; children: ReactNode }) => (
  <div className={`flex flex-wrap items-center justify-between gap-3 ${bordered ? "border-t border-hairline pt-3" : ""}`}>
    <div className="min-w-0 flex-1">{id ? <label htmlFor={id} className="text-[13px] font-medium block">{label}</label> : <p className="text-[13px] font-medium">{label}</p>}{desc && <p className="text-[12px] text-sec">{desc}</p>}{extra}</div>
    {children}
  </div>
);

export const DaemonToggleBtn = ({ running, busy, disabled, stopLabel, startLabel, primaryWhenStopped = true, onClick }: {
  running: boolean; busy: boolean; disabled: boolean; stopLabel: string; startLabel: string; primaryWhenStopped?: boolean; onClick: () => void;
}) => (
  <button type="button" disabled={disabled} onClick={onClick} className={`${!running && primaryWhenStopped ? "cloak-btn-primary" : "cloak-btn-secondary"} inline-flex shrink-0 items-center gap-1.5`}>
    {running ? <><Square aria-hidden="true" className="h-3 w-3" />{busy ? "Stopping…" : stopLabel}</> : <><Play aria-hidden="true" className="h-3 w-3" />{busy ? "Starting…" : startLabel}</>}
  </button>
);

export const SeedPhraseGrid = ({ phrase, ariaLabel, compact = false }: { phrase: string; ariaLabel: string; compact?: boolean }) => (
  <ol aria-label={ariaLabel} className={`grid grid-cols-2 sm:grid-cols-3 rounded-[8px] bg-subtle border border-hairline p-3 ${compact ? "gap-1.5" : "gap-2"}`}>
    {phrase.trim().split(/\s+/).filter(Boolean).map((w, i) => (
      <li key={`${i}-${w}`} className={`flex items-center gap-2 rounded-[6px] bg-card border border-hairline ${compact ? "px-2 py-1" : "px-2.5 py-1.5"}`}>
        <span className={`w-5 text-right tabular-nums text-muted ${compact ? "text-[0.6875rem]" : "text-[11px]"}`}>{i + 1}</span>
        <span className={`font-mono-cloak font-medium ${compact ? "text-xs" : "text-[12.5px]"}`}>{w}</span>
      </li>
    ))}
  </ol>
);

export const PrivacyExitRiskAck = ({ needed, checked, onChange }: { needed: boolean; checked: boolean; onChange: (next: boolean) => void }) =>
  needed ? <label className="flex items-start gap-2 text-[12px] text-err cursor-pointer"><input type="checkbox" className="mt-0.5" checked={checked} onChange={(e) => onChange(e.target.checked)} /><span>I understand this exit has high on-chain linkability risk and still want to proceed.</span></label> : null;

export const RefreshButton = ({ busy = false, disabled = false, label = "Refresh", busyLabel, onClick, className = "cloak-btn-secondary" }: {
  busy?: boolean; disabled?: boolean; label?: string; busyLabel?: string; onClick: () => void; className?: string;
}) => (
  <button type="button" disabled={busy || disabled} onClick={onClick} className={`${className} inline-flex items-center gap-1.5 shrink-0`}>
    <RefreshCw aria-hidden="true" className={`h-3.5 w-3.5 shrink-0 ${busy ? "animate-spin" : ""}`} />{busy && busyLabel ? busyLabel : label}
  </button>
);

export const StatusNote = ({ notice, error, className = "text-[12px]" }: { notice?: string | null; error?: string | null; className?: string }) => (
  <>
    {notice && <p role="status" className={`${className} text-ok select-text [overflow-wrap:anywhere]`}>{notice}</p>}
    {error && <p role="alert" className={`${className} text-err select-text [overflow-wrap:anywhere]`}>{error}</p>}
  </>
);

export function PaginatedList<T>({ items, step = 50, resetKey, empty = null, as = "ul", className = "space-y-2", footerClassName = "pt-2", renderItem }: {
  items: readonly T[]; step?: number; resetKey?: unknown; empty?: ReactNode; as?: "ul" | "div";
  className?: string; footerClassName?: string; renderItem: (item: T, index: number) => ReactNode;
}) {
  const [limit, setLimit] = useState(step);
  useEffect(() => { setLimit(step); }, [step, resetKey]);
  if (items.length === 0) return <>{empty}</>;
  const Tag = as;
  return (
    <>
      <Tag className={className}>{items.slice(0, limit).map(renderItem)}</Tag>
      <ShowMoreFooter shown={limit} total={items.length} step={step} onMore={() => setLimit((n) => n + step)} className={footerClassName} />
    </>
  );
}

export function FilterableList<T>({ items, match, step = 20, placeholder = "Filter…", emptyText, emptyMatchText = "No matching items.", showCount = false, minToFilter = 1, listClassName = "space-y-1.5 max-h-64 overflow-y-auto", renderItem }: {
  items: readonly T[]; match: (item: T, query: string) => boolean; step?: number; placeholder?: string;
  emptyText?: ReactNode; emptyMatchText?: ReactNode; showCount?: boolean; minToFilter?: number;
  listClassName?: string; renderItem: (item: T, index: number) => ReactNode;
}) {
  const [query, setQuery] = useState(""), [shown, setShown] = useState(step);
  const q = query.trim().toLowerCase(), filtered = q ? items.filter((item) => match(item, q)) : items;
  if (items.length === 0) return emptyText ? <>{emptyText}</> : null;
  return (
    <div className="space-y-2">
      {items.length >= minToFilter && (
        <div className="flex flex-wrap items-center justify-between gap-2">
          <input type="search" value={query} onChange={(e) => { setQuery(e.target.value); setShown(step); }} placeholder={placeholder} className="cloak-input flex-1 min-w-[180px] text-[12px]" />
          {showCount && <span className="text-[11px] text-muted tabular-nums">Showing {formatInt(Math.min(shown, filtered.length))} of {formatInt(filtered.length)}</span>}
        </div>
      )}
      {filtered.length === 0 ? <p className="text-[12px] text-muted">{emptyMatchText}</p> : <>
        <div className={listClassName}>{filtered.slice(0, shown).map(renderItem)}</div>
        <ShowMoreFooter shown={shown} total={filtered.length} step={step} onMore={() => setShown((n) => n + step)} />
      </>}
    </div>
  );
}

export const ItemRow = ({ primary, secondary, mono = false, badge, actions, className = "cloak-subtle px-3 py-2" }: {
  primary: ReactNode; secondary?: ReactNode; mono?: boolean; badge?: ReactNode; actions?: ReactNode; className?: string;
}) => (
  <div className={`flex flex-wrap items-center justify-between gap-2 ${className}`}>
    <div className="min-w-0 flex-1 space-y-0.5">
      <div className="flex flex-wrap items-center gap-1.5">
        <span className={`text-[12.5px] font-medium [overflow-wrap:anywhere] ${mono ? "font-mono-cloak" : ""}`}>{primary}</span>{badge}
      </div>
      {secondary && <div className="text-[11.5px] text-sec [overflow-wrap:anywhere]">{secondary}</div>}
    </div>
    {actions && <div className="flex shrink-0 flex-wrap items-center gap-1.5">{actions}</div>}
  </div>
);

export function ProviderApiKeyForm({ id, label, hasKey, placeholder, clearLabel = "Clear key", onSave, onClear, extra }: {
  id: string; label: ReactNode; hasKey: boolean; placeholder?: string; clearLabel?: string;
  onSave: (key: string) => Promise<void>; onClear: () => Promise<void>; extra?: ReactNode;
}) {
  const [draft, setDraft] = useState("");
  const act = useAsyncAction(async (next: string | null) => {
    if (next === null) await onClear(); else { await onSave(next); setDraft(""); }
  });
  return (
    <form onSubmit={(e) => { e.preventDefault(); if (draft.trim() && !act.busy) void act.run(draft.trim()); }} className="space-y-2">
      <label htmlFor={id} className="text-[12.5px] font-medium block cursor-pointer">{label}</label>
      <div className="flex flex-wrap gap-2">
        <input id={id} type="password" autoComplete="off" value={draft} onChange={(e) => setDraft(e.target.value)} placeholder={hasKey ? "Saved encrypted. Paste a new key to replace it" : (placeholder ?? "Paste key. Saved encrypted and never shown again")} className="cloak-input min-w-0 w-full sm:w-auto sm:flex-1 sm:min-w-[220px]" />
        <button type="submit" disabled={act.busy || !draft.trim()} className="cloak-btn-primary">{act.busy ? "Saving…" : "Save key"}</button>
        {hasKey && <button type="button" disabled={act.busy} onClick={() => void act.run(null)} className="cloak-btn-secondary">{clearLabel}</button>}
        {extra}
      </div>
      <StatusNote error={act.error} />
    </form>
  );
}

export const InlineSaveField = ({ label, htmlFor, hint, error, buttonLabel, busy = false, disabled = false, primary = false, onSubmit, extra, children }: {
  label?: ReactNode; htmlFor?: string; hint?: ReactNode; error?: ReactNode; buttonLabel: string;
  busy?: boolean; disabled?: boolean; primary?: boolean; onSubmit: () => void; extra?: ReactNode; children: ReactNode;
}) => {
  const row = (
    <form onSubmit={(e) => { e.preventDefault(); if (!busy && !disabled) onSubmit(); }} className="flex flex-wrap items-center gap-1.5">
      {children}
      <button type="submit" disabled={busy || disabled} className={`${primary ? "cloak-btn-primary" : "cloak-btn-secondary"} shrink-0`}>{buttonLabel}</button>
      {extra}
    </form>
  );
  return label ? <FormRow label={label} htmlFor={htmlFor} hint={hint} error={error}>{row}</FormRow> : row;
};

export const UncertainPaymentBanner = ({ title, detail, busy = false, onVerify, verifyLabel = "Verify Balances", onClear, clearLabel = "I checked my balance — Clear alert" }: {
  title: string; detail: ReactNode; busy?: boolean; onVerify?: () => void; verifyLabel?: string; onClear: () => void; clearLabel?: string;
}) => (
  <AlertBanner tone="warn" role="alert" title={title} actions={<>
    {onVerify && <button type="button" disabled={busy} onClick={onVerify} className="cloak-btn-secondary">{verifyLabel}</button>}
    <button type="button" disabled={busy} onClick={onClear} className="cloak-btn-primary">{clearLabel}</button>
  </>}>
    <div className="text-sec">{detail}</div>
  </AlertBanner>
);

export function TechDetailsDisclosure({ title = "Technical details", rows, codeBlock, children }: {
  title?: string; rows?: ReadonlyArray<[string, ReactNode]>; codeBlock?: string; children?: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  return (
    <Disclosure title={title} open={open} onToggle={() => setOpen((v) => !v)}>
      {rows && rows.length > 0 && <KvList className="space-y-1 text-[11.5px]" rows={rows.map(([label, value]) => ({ label, value, mono: true }))} />}
      {codeBlock && <pre className="max-h-48 overflow-auto rounded bg-input border border-hairline p-2 font-mono-cloak text-[11px] whitespace-pre-wrap break-all select-text">{codeBlock}</pre>}
      {children}
    </Disclosure>
  );
}

export const CopyablePathRow = ({ label, path, onAnnounce, extra }: { label: string; path: string; onAnnounce?: (msg: string) => void; extra?: ReactNode }) => (
  <div className="flex flex-wrap items-center gap-2 text-[11.5px] text-muted">
    <span className="shrink-0">{label}:</span>
    <code className="font-mono-cloak min-w-0 flex-1 truncate select-all text-sec" title={path}>{path}</code>
    {extra}
    <CopyButton value={path} label="Copy path" size="xs" onAnnounce={onAnnounce} announceMsg={`Copied ${label.toLowerCase()}`} />
  </div>
);

export const TitledCodeBlock = ({ title, code, copyLabel = "Copy", onAnnounce, hint }: { title: ReactNode; code: string; copyLabel?: string; onAnnounce?: (msg: string) => void; hint?: ReactNode }) => (
  <div className="space-y-1">
    <div className="flex items-center justify-between gap-2"><span className="text-[11.5px] font-medium text-sec">{title}</span><CopyButton value={code} label={copyLabel} size="xs" onAnnounce={onAnnounce} /></div>
    <pre className="font-mono-cloak max-h-40 overflow-auto whitespace-pre-wrap break-all rounded-[7px] border border-hairline bg-input p-2.5 text-[11.5px] leading-relaxed select-text">{code}</pre>
    {hint && <p className="text-[11px] text-muted">{hint}</p>}
  </div>
);

export function ExpandableText({ text, threshold = 180, className = "text-[12px] text-sec whitespace-pre-wrap [overflow-wrap:anywhere]" }: { text: string; threshold?: number; className?: string }) {
  const [expanded, setExpanded] = useState(false);
  const long = text.length > threshold || text.split("\n").length > 3;
  return (
    <div className="space-y-0.5">
      <p dir="auto" className={`${className} ${long && !expanded ? "line-clamp-3" : ""}`}>{text}</p>
      {long && <button type="button" onClick={() => setExpanded((v) => !v)} className="text-[11px] font-medium text-info hover:underline cursor-pointer">{expanded ? "Show less" : "Show more"}</button>}
    </div>
  );
}

export function QrPairingModal({ open, title, subtitle, qrValue, qrAriaLabel, expiresAtUnix, copyValue, copyLabel = "Copy link", onRegenerate, regenerating = false, onClose, onAnnounce, children }: {
  open: boolean; title: string; subtitle?: string; qrValue: string; qrAriaLabel?: string; expiresAtUnix: number | null | undefined;
  copyValue?: string; copyLabel?: string; onRegenerate?: () => void; regenerating?: boolean; onClose: () => void; onAnnounce?: (msg: string) => void; children?: ReactNode;
}) {
  const { secondsLeft, expired } = useQuoteCountdown(expiresAtUnix);
  return (
    <Modal open={open} title={title} subtitle={subtitle} onClose={onClose} maxWidth="max-w-md" footer={<div className="flex justify-end"><button type="button" onClick={onClose} className="cloak-btn-secondary">Close</button></div>}>
      <div className="space-y-3 text-center">
        {expired ? (
          <AlertBanner tone="warn" title="Pairing code expired" actions={onRegenerate ? <button type="button" disabled={regenerating} onClick={onRegenerate} className="cloak-btn-primary">{regenerating ? "Creating…" : "New Code"}</button> : undefined}>
            <p className="text-sec">Create a fresh code to continue pairing.</p>
          </AlertBanner>
        ) : (<>
          <QrCodeSvg value={qrValue} ariaLabel={qrAriaLabel} />
          {expiresAtUnix ? <p className="text-[11.5px] text-muted tabular-nums">Expires in {formatCountdown(secondsLeft)}</p> : null}
          {copyValue && <div className="flex justify-center"><CopyButton value={copyValue} label={copyLabel} onAnnounce={onAnnounce} /></div>}
        </>)}
        {children}
      </div>
    </Modal>
  );
}

export function InlineConfirmButton({ label, confirmLabel = "Confirm", busy = false, disabled = false, danger = true, className = "cloak-btn-secondary", onConfirm }: {
  label: ReactNode; confirmLabel?: string; busy?: boolean; disabled?: boolean; danger?: boolean; className?: string; onConfirm: () => void | Promise<void>;
}) {
  const [armed, setArmed] = useState(false);
  if (!armed) return <button type="button" disabled={busy || disabled} onClick={() => setArmed(true)} className={className}>{label}</button>;
  return (
    <span className="inline-flex items-center gap-1.5">
      <button type="button" disabled={busy} onClick={() => setArmed(false)} className="cloak-btn-secondary">Cancel</button>
      <button type="button" disabled={busy} onClick={() => { setArmed(false); void onConfirm(); }} className={danger ? "cloak-btn-danger" : "cloak-btn-primary"}>{busy ? "Working…" : confirmLabel}</button>
    </span>
  );
}

export const ModelProgressStrip = ({ phase, downloadedBytes, totalBytes, label, onPause, onCancel }: {
  phase: string; downloadedBytes: number; totalBytes: number; label?: string; onPause?: () => void; onCancel?: () => void;
}) => (
  <div className="space-y-1.5">
    <div className="flex flex-wrap items-center justify-between gap-2 text-[11.5px] text-sec tabular-nums">
      <span className="truncate">{label ?? downloadWord(phase)} · {formatBytesProgress(downloadedBytes, totalBytes)}</span>
      <span className="inline-flex items-center gap-1.5 shrink-0">
        {phase === "downloading" && onPause && <button type="button" onClick={onPause} className="cloak-btn-secondary py-0.5 px-2 text-[11px] inline-flex items-center gap-1"><Pause aria-hidden="true" className="h-3 w-3" />Pause</button>}
        {phase === "downloading" && onCancel && <button type="button" onClick={onCancel} className="cloak-btn-secondary py-0.5 px-2 text-[11px]">Cancel</button>}
      </span>
    </div>
    <ProgressBar percent={totalBytes > 0 ? Math.min(100, (downloadedBytes / totalBytes) * 100) : 0} label={label ?? downloadWord(phase)} />
  </div>
);

export const DictationButton = ({ dictating, transcribing, disabled = false, compact = false, onToggle }: { dictating: boolean; transcribing: boolean; disabled?: boolean; compact?: boolean; onToggle: () => void }) => (
  <button type="button" disabled={disabled || transcribing} aria-pressed={dictating} aria-label={dictating ? "Stop dictating" : "Dictate offline"} title={dictating ? "Stop dictating" : "Dictate offline on this PC"} onClick={onToggle} className={`cloak-btn-secondary inline-flex items-center gap-1 ${dictating ? "cloak-tone-err text-err" : ""}`}>
    {dictating ? <Square aria-hidden="true" className="h-3.5 w-3.5" /> : <Mic aria-hidden="true" className="h-3.5 w-3.5" />}
    {dictating ? "Stop" : transcribing ? "…" : compact ? "Voice" : "Dictate"}
  </button>
);

export const LabeledBox = ({ label, accessory, boxed = true, className = "", children }: { label: ReactNode; accessory?: ReactNode; boxed?: boolean; className?: string; children: ReactNode }) => (
  <div className={`${boxed ? "rounded-[8px] border border-hairline bg-subtle p-2.5" : ""} space-y-1 ${className}`.trim()}>
    <div className="flex items-center justify-between gap-2"><p className="text-[11px] font-semibold text-muted">{label}</p>{accessory}</div>
    {children}
  </div>
);

export { StatusPill, useQuoteCountdown };
