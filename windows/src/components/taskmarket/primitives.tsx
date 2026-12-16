import {
  createContext, useContext, useEffect, useId, useLayoutEffect, useMemo, useRef, useState,
  type CSSProperties, type ReactNode, type UIEvent,
} from "react";
import { AlertTriangle, CheckCircle2, Copy, Search, ShieldAlert, ShieldCheck, Terminal, Wallet, XCircle } from "lucide-react";
import { formatBytes, shortMiddle } from "../../lib/format";
import {
  checkTaskmarketBalanceSufficiency, classifyArtifactPreviewHash, classifyDiffLines,
  formatCount, formatMicroUsd, isSafePreviewImageDataUrl,
} from "../../types/cloak";
import type * as Cloak from "../../types/cloak";
import type { TmContextValue } from "../TaskmarketWorkbench";
import { Disclosure } from "../Controls";
import { AlertBanner, KvList, ProgressBar, SectionCard, SubtlePanel, ToggleRow } from "../primitives";
import {
  CERTAINTY_LABEL, describeWslSandboxPosture, ERROR_CLASS_LABEL, fmtSignedUsd, lbl, opToneClass,
  OUTCOME_LABEL, PHASE_LABEL, SAFETY_LABEL, summarizePayoutReconciliation,
  type FormKey, type FormState, type LabeledFieldSpec, type TaskWorkflowNextActionId, type TaskWorkflowStageResult,
} from "./helpers";

export const TmCtx = createContext<TmContextValue | null>(null);
export function useTm(): TmContextValue {
  const ctx = useContext(TmCtx);
  if (!ctx) throw new Error("useTm must be used inside TaskmarketWorkbench");
  return ctx;
}

export const Row = ({ cls = "", children }: { cls?: string; children: ReactNode }) => (
  <div className={`flex flex-wrap items-center justify-between gap-2 ${cls}`}>{children}</div>
);

export interface BtnProps {
  id?: string;
  primary?: boolean;
  danger?: boolean;
  sm?: boolean;
  disabled?: boolean;
  title?: string;
  ariaLabel?: string;
  cls?: string;
  onClick: () => void;
  children: ReactNode;
}

export const Btn = ({ id, primary, danger, sm, disabled, title, ariaLabel, cls = "", onClick, children }: BtnProps) => (
  <button
    type="button" dir="auto" data-testid={id} disabled={disabled} title={title} aria-label={ariaLabel} onClick={onClick}
    className={`${danger ? "cloak-btn-danger" : primary ? "cloak-btn-primary" : "cloak-btn-secondary"} ${sm ? "py-1 text-[11.5px]" : ""} ${cls}`}
  >
    {children}
  </button>
);

export const ActBtn = ({ action, params, notice, disabled, ...rest }: Omit<BtnProps, "onClick"> & {
  action: string;
  params?: Record<string, unknown>;
  notice?: string;
}) => {
  const tm = useTm();
  return <Btn {...rest} disabled={tm.busy || disabled} onClick={() => void tm.act(action, params, notice)} />;
};

export const PrepBtn = ({ params, notice, disabled, ...rest }: Omit<BtnProps, "onClick"> & {
  params: Record<string, unknown>;
  notice?: string;
}) => {
  const tm = useTm();
  return <Btn {...rest} disabled={tm.busy || disabled} onClick={() => void tm.prepareAndReview(params, notice)} />;
};

export const CfgToggle = ({ testId, cfgKey, title, description, checked, onMsg, offMsg, bordered = true }: {
  testId: string;
  cfgKey: string;
  title: string;
  description: string;
  checked: boolean;
  onMsg: string;
  offMsg: string;
  bordered?: boolean;
}) => {
  const tm = useTm();
  return (
    <ToggleRow
      bordered={bordered} testId={testId} title={title} description={description} checked={checked}
      disabled={tm.busy} onChange={(v) => void tm.act("update_config", { [cfgKey]: v }, v ? onMsg : offMsg)}
    />
  );
};

export const EmptyOr = ({ empty, text, children }: { empty: boolean; text: string; children: ReactNode }) =>
  empty ? <p dir="auto" className="text-[12px] text-sec">{text}</p> : <>{children}</>;

const FieldWrap = ({ id, label, cls = "", children }: { id: string; label: string; cls?: string; children: ReactNode }) => (
  <label htmlFor={id} className={`flex min-w-0 flex-col gap-1 text-[11.5px] ${cls}`}>
    <span dir="auto" className="font-medium text-sec whitespace-normal break-words leading-snug">{label}</span>
    {children}
  </label>
);

interface TextInputBase {
  value: string;
  placeholder: string;
  testId?: string;
  cls?: string;
  inputCls?: string;
  onChange: (v: string) => void;
}

export const Field = ({ label, value, placeholder, testId, cls = "", inputCls = "", type = "text", onChange }:
  TextInputBase & { label: string; type?: string }) => {
  const id = useId();
  return (
    <FieldWrap id={id} label={label} cls={cls}>
      <input
        id={id} type={type} data-testid={testId} className={`cloak-input w-full text-[12px] ${inputCls}`}
        placeholder={placeholder} value={value} onChange={(e) => onChange(e.target.value)}
      />
    </FieldWrap>
  );
};

export const FormField = ({ k, label, placeholder, testId, cls = "", inputCls = "", type = "text" }: {
  k: FormKey;
  label: string;
  placeholder: string;
  testId?: string;
  cls?: string;
  inputCls?: string;
  type?: string;
}) => {
  const { form, setF } = useTm();
  return (
    <Field
      label={label} placeholder={placeholder} testId={testId} cls={cls} inputCls={inputCls} type={type}
      value={form[k]} onChange={(v) => setF({ [k]: v })}
    />
  );
};

export const TextAreaField = ({ label, value, placeholder, rows = 2, testId, cls = "", inputCls = "", onChange }:
  TextInputBase & { label?: string; rows?: number }) => {
  const id = useId();
  const area = (
    <textarea
      id={id} rows={rows} dir="auto" data-testid={testId} className={`cloak-input w-full text-[12px] resize-y ${inputCls}`}
      placeholder={placeholder} value={value} onChange={(e) => onChange(e.target.value)}
    />
  );
  return label ? <FieldWrap id={id} label={label} cls={cls}>{area}</FieldWrap> : area;
};

export const SelectField = ({
  label, value, testId, disabled, cls = "", selectCls = "text-[12px]", onChange, children,
}: {
  label: string;
  value: string | number;
  testId?: string;
  disabled?: boolean;
  cls?: string;
  selectCls?: string;
  onChange: (v: string) => void;
  children: ReactNode;
}) => {
  const id = useId();
  return (
    <FieldWrap id={id} label={label} cls={cls}>
      <select
        id={id} data-testid={testId} disabled={disabled} className={`cloak-input w-full ${selectCls}`}
        value={value} onChange={(e) => onChange(e.target.value)}
      >
        {children}
      </select>
    </FieldWrap>
  );
};

export const PathPickerInput = ({
  label, value, placeholder, testId, buttonLabel = "Browse…", disabled, onChange, onPick,
}: TextInputBase & { label: string; buttonLabel?: string; disabled?: boolean; onPick: () => void | Promise<void> }) => (
  <div className="flex items-end gap-1.5">
    <Field label={label} placeholder={placeholder} testId={testId} cls="min-w-0 flex-1" value={value} onChange={onChange} />
    <Btn sm disabled={disabled} onClick={() => void onPick()}>{buttonLabel}</Btn>
  </div>
);

export const SettingSelectRow = ({
  label, value, disabled, bordered = false, labelCls = "font-medium", onChange, children,
}: {
  label: string;
  value: string | number;
  disabled?: boolean;
  bordered?: boolean;
  labelCls?: string;
  onChange: (v: string) => void;
  children: ReactNode;
}) => (
  <div className={`flex flex-wrap items-center justify-between gap-2 text-[12px] ${bordered ? "border-t border-hairline pt-3" : ""}`}>
    <span className={labelCls}>{label}</span>
    <select className="cloak-input text-[12px]" value={value} disabled={disabled} onChange={(e) => onChange(e.target.value)}>
      {children}
    </select>
  </div>
);

export const FieldGrid = ({ specs, cols, form, onPatch, testId }: {
  specs: readonly LabeledFieldSpec[];
  cols: string;
  form: FormState;
  onPatch: (patch: Partial<FormState>) => void;
  testId?: string;
}) => (
  <div data-testid={testId} className={`grid grid-cols-1 gap-2 ${cols}`}>
    {specs.map(([k, l, ph, id]) => (
      <Field key={k} label={l} placeholder={ph} testId={id} value={form[k]} onChange={(v) => onPatch({ [k]: v })} />
    ))}
  </div>
);

export const StatGrid = ({ items, cls = "" }: {
  items: ReadonlyArray<{ label: string; value: ReactNode; valueCls?: string }>;
  cls?: string;
}) => (
  <div className={`grid grid-cols-2 gap-2 sm:grid-cols-4 text-[11.5px] tabular-nums ${cls}`}>
    {items.map((item) => (
      <div key={item.label} className="min-w-0">
        <span className="text-[11px] text-muted block">{item.label}</span>
        <span className={`font-semibold ${item.valueCls ?? ""}`}>{item.value}</span>
      </div>
    ))}
  </div>
);

export const ModalFooterRow = ({ left, cls = "", children }: { left?: ReactNode; cls?: string; children: ReactNode }) => (
  <div className={`flex flex-wrap items-center ${left ? "justify-between" : "justify-end"} gap-2 ${cls}`}>
    {left}
    <div className="flex flex-wrap justify-end gap-2">{children}</div>
  </div>
);

export function LegalReviewBody({
  compact = false, checkTestId, acceptBtnId, draftTestId, walletMissingHint, onAccept, onClose,
}: {
  compact?: boolean;
  checkTestId: string;
  acceptBtnId: string;
  draftTestId?: string;
  walletMissingHint: string;
  onAccept: () => void;
  onClose?: () => void;
}) {
  const tm = useTm();
  const { legalDoc, legalStatus, legalDraftOnly } = tm;
  const [legalSec, setLegalSec] = useState("__all__");
  const [checked, setChecked] = useState(false);
  useEffect(() => {
    setLegalSec("__all__");
    setChecked(false);
  }, [legalDoc?.bundleVersion]);

  const accepted = compact ? tm.legalAccepted : Boolean(legalStatus?.accepted);
  const allVerified = Boolean(legalDoc && legalDoc.sections.every((s) => s.sha256Verified));
  const activeMd = legalDoc
    ? (legalSec === "__all__" ? legalDoc.combinedMarkdown
      : (legalDoc.sections.find((s) => s.key === legalSec)?.markdown ?? legalDoc.combinedMarkdown))
    : "";
  const statement = legalDoc?.acceptanceStatement ?? legalStatus?.acceptanceStatement
    ?? "I have reviewed and agree to the Taskmarket Terms, Privacy Policy, Risk Disclosure, and Acceptable Use Policy.";
  const signDisabledReason = !tm.canBrowse ? "Go online (Cloud allowed) to sign legal terms."
    : !tm.hasVaultKey ? walletMissingHint : !checked ? "Check the confirmation box above to sign" : undefined;
  const fallback = tm.canBrowse ? "Loading verified Taskmarket legal terms…"
    : "No cached legal bundle is saved on this PC yet. Go online once to download and verify the legal text.";
  const preCls = `${compact ? "max-h-56 text-[11.5px]" : "max-h-80 text-[12px]"} `
    + "overflow-y-auto whitespace-pre-wrap break-words rounded-[8px] border border-hairline bg-subtle p-3 font-sans leading-relaxed";
  const signBtn = !accepted && !legalDraftOnly && (
    <Btn
      id={acceptBtnId} primary sm={compact} disabled={tm.busy || !checked || !tm.hasVaultKey || !tm.canBrowse}
      title={signDisabledReason} onClick={onAccept}
    >
      Sign &amp; Accept Terms
    </Btn>
  );
  const secTabs = legalDoc
    ? ([["__all__", `All (${legalDoc.sections.length})`], ...legalDoc.sections.map((s) => [s.key, s.title] as const)] as const) : [];
  const modalLeftHint = !accepted && !legalDraftOnly
    ? (!tm.canBrowse ? "Viewing cached copy offline. Go online to sign." : `Prompts ${tm.osAuthLabel} to sign and accept.`) : "";

  return (
    <>
      <Row>
        <p className="text-[11.5px] text-sec">
          {compact ? "Taskmarket Legal Terms" : `Version ${legalDoc?.bundleVersion ?? legalStatus?.currentBundleVersion ?? "draft"}`}
          {compact && legalDoc?.bundleVersion ? ` · v${legalDoc.bundleVersion}` : ""}
          {!compact && legalDraftOnly ? " · Preview draft" : ""}
          {!compact && legalStatus?.accepted ? " · Accepted" : ""}
          {legalDoc?.fromCache ? (compact ? " · Cached copy" : " · Cached offline copy") : ""}
          {allVerified ? " · SHA-256 verified" : ""}
        </p>
        {compact && accepted && <span className="text-[11.5px] font-medium text-ok">Accepted ✓</span>}
        {!compact && !legalDraftOnly && !accepted && <span className="text-[11.5px] font-medium text-warn">Acceptance required</span>}
      </Row>
      {!compact && legalDraftOnly && (
        <AlertBanner tone="info" title="Preview Draft"><p>Preview draft — signing not required yet.</p></AlertBanner>
      )}
      {legalDoc && legalDoc.sections.length > 0 && (
        <div className="flex flex-wrap gap-1">
          {secTabs.map(([k, l]) => (
            <button
              key={k} type="button" onClick={() => setLegalSec(k)}
              className={`rounded-[5px] font-medium cursor-pointer ${compact ? "px-2 py-0.5 text-[11px]" : "px-2.5 py-1 text-[11.5px]"} `
                + (legalSec === k ? "bg-cta text-cta-text" : "bg-subtle text-sec hover:bg-hover")}
            >
              {l}
            </button>
          ))}
        </div>
      )}
      {activeMd || compact
        ? <pre dir="auto" className={preCls}>{activeMd || fallback}</pre>
        : <p className="text-sec">Fetching legal documents…</p>}
      {compact && legalDraftOnly && (
        <p data-testid={draftTestId} className="text-[12px] text-sec">Preview draft — signing not required yet.</p>
      )}
      {!accepted && !legalDraftOnly && (
        <label className="flex items-start gap-2 rounded border border-hairline bg-subtle p-2.5 text-[12px] cursor-pointer">
          <input type="checkbox" data-testid={checkTestId} checked={checked} onChange={(e) => setChecked(e.target.checked)} />
          <span>{statement}</span>
        </label>
      )}
      {compact ? (
        signBtn && (
          <Row>
            <span className="text-[11px] text-sec">
              {tm.canBrowse ? `Prompts ${tm.osAuthLabel} to sign and accept.` : "Go online to sign legal terms."}
            </span>
            {signBtn}
          </Row>
        )
      ) : (
        <ModalFooterRow left={<span className="text-[11.5px] text-sec">{modalLeftHint}</span>}>
          {onClose && <Btn disabled={tm.busy} onClick={onClose}>Close</Btn>}
          {signBtn}
        </ModalFooterRow>
      )}
    </>
  );
}

export function WalletSetupControls({ mode, onImported }: { mode: "tour" | "setup" | "switch"; onImported?: () => void }) {
  const tm = useTm();
  const [showImport, setShowImport] = useState(false);
  const isSwitch = mode === "switch";
  const isTour = mode === "tour";
  const ph = mode === "setup" ? "0x… private key (sealed immediately, never logged)" : "0x… Base private key";
  return (
    <div className={isSwitch ? "space-y-1.5 border-t border-hairline pt-2" : "space-y-2.5"}>
      {!isSwitch && (
        <div className="flex flex-wrap items-center gap-2">
          <ActBtn
            primary action="create_wallet" disabled={isTour && tm.hasVaultKey}
            notice={isTour ? "Base wallet created & sealed" : "Dedicated wallet created & sealed in vault"}
          >
            {isTour && tm.hasVaultKey ? "Wallet Ready ✓" : "Create Dedicated Wallet"}
          </ActBtn>
          <Btn id={isTour ? undefined : "cloak-tm-toggle-import"} disabled={tm.busy} onClick={() => setShowImport((v) => !v)}>
            Import Existing Key…
          </Btn>
        </div>
      )}
      {tm.cloudWallets.length > 0 && (
        <div className="space-y-1.5">
          {!isSwitch && <p className="text-[11.5px] font-medium text-sec">Or reuse an existing Cloak Cloud wallet:</p>}
          {tm.cloudWallets.map((w) => (
            <Row key={w.kind} cls="rounded border border-hairline bg-subtle px-2.5 py-1.5 text-[11.5px] tabular-nums">
              <div className="min-w-0 flex-1">
                <span className="font-medium text-ink">{w.label}</span>
                <span className="ms-1.5 font-mono-cloak text-sec">({shortMiddle(w.address, 6, 4)})</span>
                {w.balanceChecked && (
                  <span className="ms-2 text-sec">
                    {formatMicroUsd(w.stableMicroUsd)} USDC
                    {w.stableMicroUsd > 0 && <span className="ms-1 font-medium text-ok">· Funded</span>}
                  </span>
                )}
              </div>
              <Btn sm disabled={tm.busy} onClick={() => tm.reuseCloakWallet(w)}>Use Wallet</Btn>
            </Row>
          ))}
        </div>
      )}
      {(showImport || isSwitch) && (
        <div className={`flex flex-wrap gap-2 ${mode === "setup" ? "pt-1" : ""}`}>
          <input
            type="password" data-testid={isTour ? "cloak-tm-tour-import" : "cloak-tm-import-key"} aria-label="Private key hex"
            className="cloak-input min-w-0 flex-1 font-mono-cloak text-[12px]" placeholder={ph}
            value={tm.form.importKey} onChange={(e) => tm.setF({ importKey: e.target.value })}
          />
          <Btn
            id={isTour ? undefined : "cloak-tm-import-submit"} primary sm={isTour || isSwitch}
            disabled={tm.busy || !tm.form.importKey.trim()}
            title={!tm.form.importKey.trim() ? "Enter a private key hex string first" : undefined}
            onClick={async () => {
              if (await tm.handleImportWallet()) {
                setShowImport(false);
                onImported?.();
              }
            }}
          >
            {isTour ? "Save" : isSwitch ? "Import & Seal" : "Save in Vault"}
          </Btn>
        </div>
      )}
    </div>
  );
}

export interface VirtualListProps<T> {
  items: readonly T[];
  getKey: (item: T, index: number) => string | number;
  estimatedItemHeight: number;
  renderItem: (item: T, index: number) => ReactNode;
  overscan?: number;
  gap?: number;
  maxHeight?: string;
  defaultViewportHeight?: number;
  ariaLabel?: string;
  className?: string;
  testId?: string;
  resetKey?: unknown;
  filterText?: (item: T) => string;
  filterPlaceholder?: string;
  filterTestId?: string;
  filterThreshold?: number;
  emptyFilterText?: string;
  table?: { testId?: string; colSpan: number; header: ReactNode };
}

export function VirtualList<T>({
  items, getKey, estimatedItemHeight, renderItem, overscan = 6, gap = 6, maxHeight = "20rem",
  defaultViewportHeight = 360, ariaLabel, className = "", testId, resetKey,
  filterText, filterPlaceholder = "Filter…", filterTestId, filterThreshold = 5,
  emptyFilterText = "No matching items.", table,
}: VirtualListProps<T>) {
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const divBodyRef = useRef<HTMLDivElement | null>(null);
  const tbodyRef = useRef<HTMLTableSectionElement | null>(null);
  const heightsRef = useRef<Map<string, number>>(new Map());
  const getKeyRef = useRef(getKey);
  const prevResetRef = useRef(resetKey);
  getKeyRef.current = getKey;

  const [query, setQuery] = useState("");
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportHeight, setViewportHeight] = useState(defaultViewportHeight);
  const [measureTick, setMeasureTick] = useState(0);

  useEffect(() => {
    if (prevResetRef.current === resetKey) return;
    prevResetRef.current = resetKey;
    setQuery("");
    setScrollTop(0);
    if (scrollRef.current) scrollRef.current.scrollTop = 0;
    if (heightsRef.current.size > 4000) heightsRef.current.clear();
  }, [resetKey]);

  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const measure = () => {
      if (el.clientHeight > 0) setViewportHeight((p) => (Math.abs(p - el.clientHeight) > 1 ? el.clientHeight : p));
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [items.length]);

  const showFilter = Boolean(filterText && items.length > filterThreshold);
  const trimmedQuery = showFilter ? query.trim().toLowerCase() : "";
  const filteredItems = useMemo(
    () => (filterText && trimmedQuery ? items.filter((item) => filterText(item).toLowerCase().includes(trimmedQuery)) : items),
    [items, filterText, trimmedQuery],
  );

  const itemGap = table ? 0 : gap;
  const { offsets, totalHeight } = useMemo(() => {
    const n = filteredItems.length;
    const arr = new Float64Array(n + 1);
    const cache = heightsRef.current;
    for (let i = 0; i < n; i++) {
      const h = cache.get(String(getKeyRef.current(filteredItems[i], i))) ?? estimatedItemHeight;
      arr[i + 1] = arr[i] + h + (i < n - 1 ? itemGap : 0);
    }
    return { offsets: arr, totalHeight: arr[n] };
  }, [filteredItems, estimatedItemHeight, itemGap, measureTick]);

  const count = filteredItems.length;
  const clampedScroll = Math.max(0, Math.min(scrollTop, Math.max(0, totalHeight - viewportHeight)));
  const viewBottom = clampedScroll + Math.max(viewportHeight, estimatedItemHeight * 4);
  let startIdx = 0;
  let endIdx = count - 1;
  if (count > 0) {
    let lo = 0;
    let hi = count - 1;
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      if (offsets[mid + 1] <= clampedScroll) lo = mid + 1;
      else hi = mid;
    }
    let lastVisible = lo;
    while (lastVisible < count - 1 && offsets[lastVisible + 1] < viewBottom) lastVisible += 1;
    startIdx = Math.max(0, lo - overscan);
    endIdx = Math.min(count - 1, lastVisible + overscan);
  }
  const visibleItems = count > 0 ? filteredItems.slice(startIdx, endIdx + 1) : [];
  const topSpacer = count > 0 ? offsets[startIdx] : 0;
  const bottomSpacer = count > 0 ? Math.max(0, totalHeight - offsets[endIdx + 1] + (endIdx < count - 1 ? itemGap : 0)) : 0;
  const isTable = Boolean(table);

  useLayoutEffect(() => {
    const body = isTable ? tbodyRef.current : divBodyRef.current;
    if (!body || visibleItems.length === 0) return;
    let changed = false;
    let deltaAbove = 0;
    const cache = heightsRef.current;
    for (const child of Array.from(body.children)) {
      if (!(child instanceof HTMLElement)) continue;
      const key = child.dataset.vlistKey;
      const idx = Number(child.dataset.vlistIdx);
      const h = Math.round(child.getBoundingClientRect().height);
      if (!key || !Number.isInteger(idx) || h <= 0) continue;
      const prev = cache.get(key) ?? estimatedItemHeight;
      if (Math.abs(h - prev) > 2) {
        cache.set(key, h);
        changed = true;
        if (scrollTop > 0 && idx < offsets.length - 1 && offsets[idx + 1] <= scrollTop) deltaAbove += h - prev;
      }
    }
    if (changed) {
      if (deltaAbove !== 0 && scrollRef.current) scrollRef.current.scrollTop += deltaAbove;
      setMeasureTick((t) => t + 1);
    }
  }, [startIdx, endIdx, visibleItems.length, estimatedItemHeight, offsets, scrollTop, isTable]);

  const itemStyle: CSSProperties = { contentVisibility: "auto", containIntrinsicSize: `auto ${estimatedItemHeight}px` };
  const handleScroll = (e: UIEvent<HTMLDivElement>) => setScrollTop(Math.max(0, e.currentTarget.scrollTop));
  const renderedRows = visibleItems.map((item, offset) => {
    const absIdx = startIdx + offset;
    const key = String(getKeyRef.current(item, absIdx));
    const Tag = isTable ? "tr" : "div";
    return <Tag key={key} data-vlist-idx={absIdx} data-vlist-key={key} style={itemStyle}>{renderItem(item, absIdx)}</Tag>;
  });
  const spacerRow = (h: number) =>
    h > 0 && table ? <tr aria-hidden="true"><td colSpan={table.colSpan} style={{ height: h, padding: 0, border: 0 }} /></tr> : null;

  return (
    <div className="space-y-1.5 min-w-0">
      {showFilter && (
        <div className="flex flex-wrap items-center gap-2">
          <div className="relative min-w-0 flex-1 basis-[150px]">
            <Search aria-hidden="true" className="pointer-events-none absolute start-2.5 top-1/2 -translate-y-1/2 h-3.5 w-3.5 text-muted" />
            <input
              type="search" dir="auto" data-testid={filterTestId} aria-label={filterPlaceholder} placeholder={filterPlaceholder}
              value={query} className="cloak-input w-full ps-8 py-1 text-[11.5px]"
              onChange={(e) => {
                setQuery(e.target.value);
                setScrollTop(0);
                if (scrollRef.current) scrollRef.current.scrollTop = 0;
              }}
            />
          </div>
          <span className="shrink-0 text-[11px] text-muted tabular-nums">
            {trimmedQuery ? `${formatCount(count)} of ${formatCount(items.length)}` : formatCount(items.length)}
          </span>
        </div>
      )}
      {count === 0 ? (
        trimmedQuery ? <p dir="auto" role="status" className="py-2 text-[11.5px] text-sec">{emptyFilterText}</p> : null
      ) : (
        <div
          ref={scrollRef} role={ariaLabel ? "region" : undefined} aria-label={ariaLabel} data-testid={testId}
          onScroll={handleScroll} className={`${isTable ? "overflow-auto" : "overflow-y-auto"} ${className}`} style={{ maxHeight }}
        >
          {table ? (
            <table data-testid={table.testId} className="w-full text-left text-[12px] tabular-nums">
              <thead className="sticky top-0 z-10 bg-card border-b border-hairline text-[11px] text-sec">{table.header}</thead>
              <tbody ref={tbodyRef} className="divide-y divide-hairline">
                {spacerRow(topSpacer)}
                {renderedRows}
                {spacerRow(bottomSpacer)}
              </tbody>
            </table>
          ) : (
            <div style={{ paddingTop: topSpacer, paddingBottom: bottomSpacer }}>
              <div ref={divBodyRef} style={{ display: "flex", flexDirection: "column", gap: `${itemGap}px` }}>{renderedRows}</div>
            </div>
          )}
        </div>
      )}
    </div>
  );
}

export function TmList<T>({ resetPrefix, resetKey, ...rest }: VirtualListProps<T> & { resetPrefix?: string }) {
  const { listResetGen } = useTm();
  return <VirtualList {...rest} resetKey={resetKey ?? (resetPrefix ? `${resetPrefix}:${listResetGen}` : listResetGen)} />;
}

export function SummaryListCard<T>({
  title, subtitle, items, emptyText, getKey, formatRow, filterPlaceholder, resetKey,
  mono = false, labelCls = "font-medium", valueCls = "font-semibold text-ok",
}: {
  title: string;
  subtitle?: string;
  items: readonly T[];
  emptyText: string;
  getKey: (item: T, index: number) => string | number;
  formatRow: (item: T, index: number) => readonly [string, string];
  filterPlaceholder: string;
  resetKey?: unknown;
  mono?: boolean;
  labelCls?: string;
  valueCls?: string;
}) {
  return (
    <SectionCard title={`${title} (${formatCount(items.length)})`} subtitle={subtitle}>
      <EmptyOr empty={items.length === 0} text={emptyText}>
        <TmList
          items={items} getKey={getKey} estimatedItemHeight={34} maxHeight="16rem" ariaLabel={title} resetKey={resetKey}
          filterPlaceholder={filterPlaceholder} filterText={(item) => formatRow(item, 0).join(" ")}
          renderItem={(item, i) => {
            const [left, right] = formatRow(item, i);
            return (
              <Row cls="rounded border border-hairline bg-subtle px-2.5 py-1.5 text-[12px] tabular-nums">
                <span dir={mono ? undefined : "auto"} className={`min-w-0 truncate ${mono ? "font-mono-cloak" : labelCls}`}>{left}</span>
                <span className={`shrink-0 ${valueCls}`}>{right}</span>
              </Row>
            );
          }}
        />
      </EmptyOr>
    </SectionCard>
  );
}

export const OutcomePills = ({ op, actionLabel = "Action", showVerified = false }: {
  op: Cloak.TaskmarketOperationDto;
  actionLabel?: string;
  showVerified?: boolean;
}) => {
  const [open, setOpen] = useState(false);
  const summary = op.errorClass ? lbl(ERROR_CLASS_LABEL, op.errorClass)
    : op.financialCertainty && op.financialCertainty !== "noneSent" ? lbl(CERTAINTY_LABEL, op.financialCertainty)
    : lbl(PHASE_LABEL, op.phase);
  return (
    <div className="space-y-1.5">
      <p className={`text-[11.5px] font-medium ${opToneClass(op)}`}>
        Status: {summary}{showVerified && op.biometricVerified ? " · Owner verified" : ""}
      </p>
      <Disclosure title="Status details" open={open} onToggle={() => setOpen((v) => !v)}>
        <KvList rows={[
          { label: "Payment", value: lbl(OUTCOME_LABEL, op.paymentOutcome) },
          { label: actionLabel, value: lbl(OUTCOME_LABEL, op.taskActionOutcome) },
          { label: "Indexing", value: lbl(OUTCOME_LABEL, op.indexingOutcome) },
          { label: "Refund", value: lbl(OUTCOME_LABEL, op.refundOutcome) },
          {
            label: "Payment status", value: op.financialCertainty ? lbl(CERTAINTY_LABEL, op.financialCertainty) : "",
            show: Boolean(op.financialCertainty && op.financialCertainty !== "noneSent"),
          },
          { label: "Issue", value: op.errorClass ? lbl(ERROR_CLASS_LABEL, op.errorClass) : "", show: Boolean(op.errorClass) },
          { label: "Verification", value: "Owner verified", show: Boolean(showVerified && op.biometricVerified) },
        ]} />
      </Disclosure>
    </div>
  );
};

export const MarginBar = ({
  spentPct, overBudget, nearCap, spentMicroUsd, capMicroUsd, netProfitMicroUsd,
  rewardMicroUsd, label = "Cloud AI margin spend", actions,
}: {
  spentPct: number;
  overBudget: boolean;
  nearCap: boolean;
  spentMicroUsd: number;
  capMicroUsd: number;
  netProfitMicroUsd: number;
  rewardMicroUsd?: number;
  label?: string;
  actions?: ReactNode;
}) => (
  <div className="space-y-1 tabular-nums">
    <ProgressBar percent={spentPct} label={label} tone={overBudget ? "err" : nearCap ? "warn" : "ok"} />
    <div className="flex flex-wrap items-center justify-between gap-2 text-[11px] text-sec">
      <span>
        {rewardMicroUsd !== undefined ? `Reward ${formatMicroUsd(rewardMicroUsd)} · ` : ""}
        Cloud {formatMicroUsd(spentMicroUsd)} / {formatMicroUsd(capMicroUsd)} cap ·{" "}
        {rewardMicroUsd !== undefined ? "Net " : "Projected net: "}
        <strong className={netProfitMicroUsd >= 0 ? "text-ok" : "text-err"}>{fmtSignedUsd(netProfitMicroUsd)}</strong>
      </span>
      {actions}
    </div>
  </div>
);

export function BalanceNotice({ requiredMicro, showUseMax, onUseMax }: {
  requiredMicro: number;
  showUseMax?: boolean;
  onUseMax?: () => void;
}) {
  const tm = useTm();
  const check = checkTaskmarketBalanceSufficiency(requiredMicro, tm.balance, tm.activeNetName);
  if (check.status === "ok" || check.status === "unknown") return null;
  if (check.status === "unavailable") {
    return (
      <Row cls="rounded-[6px] border border-hairline bg-subtle px-2.5 py-1.5 text-[11.5px] text-warn">
        <span data-testid="cloak-tm-balance-warning">Balance unavailable on {tm.activeNetName} — verify before confirming.</span>
        <Btn sm disabled={tm.balLoading || !tm.walletAddr || !tm.canBrowse} onClick={tm.refreshBalance}>Retry Balance</Btn>
      </Row>
    );
  }
  const boxCls = "flex flex-wrap items-center justify-between gap-2 rounded-[6px] border border-warn-border "
    + "bg-warn-bg px-2.5 py-1.5 text-[11.5px] text-warn";
  return (
    <div data-testid="cloak-tm-balance-insufficient" className={boxCls}>
      <span dir="auto">{check.message}</span>
      <div className="flex flex-wrap items-center gap-1.5">
        {showUseMax && onUseMax && tm.balance && tm.balance.stableMicroUsd > 0 && <Btn sm onClick={onUseMax}>Use Max</Btn>}
        {tm.walletAddr && <Btn sm onClick={() => void tm.copy(tm.walletAddr!, "deposit address")}>Copy Deposit Address</Btn>}
        <Btn sm onClick={tm.onOpenFunds}>Fund Wallet…</Btn>
      </div>
    </div>
  );
}

// 10x Component 1: Calm 5-step Guided Task Workflow Rail
export function TaskWorkflowRail({ workflow, busy, onNextAction }: {
  workflow: TaskWorkflowStageResult;
  busy: boolean;
  onNextAction: (actionId: TaskWorkflowNextActionId) => void;
}) {
  const { steps, nextAction } = workflow;
  const activeStep = steps[workflow.currentStepIndex] ?? steps[0];
  return (
    <div data-testid="cloak-tm-workflow-rail" className="rounded-[8px] border border-hairline bg-subtle p-2.5 space-y-2 text-[11.5px]">
      <Row>
        <span className="font-semibold text-ink">
          Workflow · Step {activeStep.stepNumber} of {steps.length}: {activeStep.label}
        </span>
        <Btn
          id="cloak-tm-workflow-next-cta" primary sm disabled={busy || Boolean(nextAction.disabledReason)}
          title={nextAction.disabledReason} onClick={() => onNextAction(nextAction.id)}
        >
          {nextAction.label}
        </Btn>
      </Row>
      <ol className="grid grid-cols-1 gap-1.5 sm:grid-cols-5">
        {steps.map((s) => {
          const dotCls = s.state === "done" ? "bg-ok" : s.state === "blocked" ? "bg-warn" : s.state === "active" ? "bg-cta" : "bg-muted";
          const boxCls = s.state === "active" ? "border-strong bg-card text-ink"
            : s.state === "blocked" ? "border-warn-border bg-warn-bg/60 text-ink" : "border-hairline bg-card/60 text-sec";
          return (
            <li
              key={s.id} data-testid={`cloak-tm-workflow-step-${s.id}`} data-step-state={s.state}
              className={`rounded-[6px] border px-2 py-1.5 min-w-0 space-y-0.5 ${boxCls}`}
            >
              <div className="flex items-center gap-1.5 font-medium leading-tight">
                <span aria-hidden="true" className={`h-1.5 w-1.5 rounded-full shrink-0 ${dotCls}`} />
                <span className="truncate">{s.stepNumber}. {s.label}</span>
              </div>
              <p className="text-[10.5px] text-sec truncate">{s.detail}</p>
            </li>
          );
        })}
      </ol>
    </div>
  );
}

// 10x Component 2: Honest Windows/Linux WSL2 / Landlock / bubblewrap Sandbox Banner
export function WslSandboxBanner({ compact = false }: { compact?: boolean }) {
  const tm = useTm();
  const posture = describeWslSandboxPosture(tm.state.platform, tm.snap?.platformIsolation, tm.detectedTools);
  const cls = "flex flex-wrap items-start gap-2 rounded-[6px] border border-hairline bg-card "
    + (compact ? "px-2.5 py-1.5 text-[11px]" : "px-3 py-2 text-[11.5px]");
  return (
    <div data-testid="cloak-tm-wsl-sandbox-banner" className={cls}>
      {posture.tone === "ok"
        ? <ShieldCheck aria-hidden="true" className="mt-0.5 h-3.5 w-3.5 shrink-0 text-ok" />
        : <Terminal aria-hidden="true" className="mt-0.5 h-3.5 w-3.5 shrink-0 text-sec" />}
      <div className="min-w-0 flex-1 space-y-0.5 [overflow-wrap:anywhere]">
        <p className="font-medium text-ink">
          {posture.title} <span className="font-normal text-sec">· {posture.boundaryTag}</span>
        </p>
        <p dir="auto" className="text-sec">{posture.detail}</p>
      </div>
    </div>
  );
}

// 10x Component 3: Tempo (OUSD / MPP) vs Base (USDC / x402) Payout Reconciliation Card
export function PayoutReconcileCard() {
  const tm = useTm();
  const summary = summarizePayoutReconciliation(tm.snap?.operations ?? [], tm.chainId, tm.balance);
  const firstPending = summary.pendingIntentOps[0] ?? summary.pendingRefundOps[0] ?? null;
  const walletBalText = !tm.balance ? `— ${summary.stableSymbol}`
    : tm.balance.rpcError ? "Unavailable" : `${formatMicroUsd(tm.balance.stableMicroUsd)} ${summary.stableSymbol}`;
  return (
    <SectionCard
      title="Payout Reconciliation" subtitle={`${summary.railLabel} · ${summary.networkName}`}
      actions={(
        <div className="flex flex-wrap items-center gap-1.5">
          {firstPending && (
            <ActBtn
              id="cloak-tm-reconcile-check-btn" primary sm action="retry_op"
              params={{ opId: firstPending.opId }} notice="Checked payment status"
            >
              Check Status
            </ActBtn>
          )}
          {summary.canDepositPrivateFunds && (
            <Btn
              id="cloak-tm-reconcile-private-btn" primary={!firstPending} sm
              disabled={tm.busy || Boolean(tm.state.offlineSessionEnforced)} onClick={tm.openSendPrivate}
            >
              Deposit Base USDC into Private Funds
            </Btn>
          )}
          <Btn sm onClick={() => tm.setActivityOpen(true)}>Audit Journal</Btn>
        </div>
      )}
    >
      <div data-testid="cloak-tm-payout-reconcile" className="space-y-2.5">
        <StatGrid
          cls="rounded-[8px] border border-hairline bg-subtle p-2.5"
          items={[
            { label: `Wallet (${summary.stableSymbol})`, value: walletBalText, valueCls: tm.balance?.rpcError ? "text-warn" : "text-ink" },
            {
              label: "Pending intents", value: formatCount(summary.pendingIntentOps.length),
              valueCls: summary.pendingIntentOps.length > 0 ? "text-warn" : "text-ink",
            },
            {
              label: "Pending refunds", value: formatCount(summary.pendingRefundOps.length),
              valueCls: summary.pendingRefundOps.length > 0 ? "text-warn" : "text-ink",
            },
            {
              label: "Completed payouts",
              value: `${formatCount(summary.completedPayoutOps.length)} (${formatMicroUsd(summary.totalSettledMicroUsd)})`,
              valueCls: summary.completedPayoutOps.length > 0 ? "text-ok" : "text-ink",
            },
          ]}
        />
        {summary.tempoNotice && (
          <p data-testid="cloak-tm-reconcile-tempo-note" className="flex items-center gap-1.5 text-[11.5px] text-sec">
            <Wallet aria-hidden="true" className="h-3.5 w-3.5 shrink-0" />
            <span>{summary.tempoNotice}</span>
          </p>
        )}
      </div>
    </SectionCard>
  );
}

const PREVIEW_BOX = "max-h-72 overflow-auto rounded-[6px] border border-hairline bg-subtle leading-relaxed";
const DIFF_TONE: Record<string, string> = {
  add: "bg-ok-bg text-ok", del: "bg-err-bg text-err", hunk: "bg-info-bg text-info font-semibold", meta: "text-muted font-medium",
};

export function ArtifactPreviewStudio({ preview, loading, error, onCopy }: {
  preview: Cloak.TaskmarketArtifactPreviewDto | null;
  loading: boolean;
  error: string | null;
  onCopy: (text: string, label: string) => void;
}) {
  const [imgBroken, setImgBroken] = useState(false);
  useEffect(() => {
    setImgBroken(false);
  }, [preview?.artifactId, preview?.sha256]);
  if (loading) return <SubtlePanel><p role="status" className="text-[12px] text-sec">Loading deliverable preview…</p></SubtlePanel>;
  if (error) return <AlertBanner tone="err" title="Preview unavailable"><p dir="auto">{error}</p></AlertBanner>;
  if (!preview) return null;
  const safeImg = preview.renderKind === "image" && isSafePreviewImageDataUrl(preview.imageDataUrl) && !imgBroken;
  const diffLines = preview.renderKind === "diff" && preview.textPreview ? classifyDiffLines(preview.textPreview) : [];
  const hashStatus = classifyArtifactPreviewHash(preview);
  const hashToneCls = hashStatus.tone === "ok" ? "text-ok" : hashStatus.tone === "err" ? "text-err font-semibold"
    : hashStatus.tone === "warn" ? "text-warn" : "text-sec";

  return (
    <div data-testid="cloak-tm-preview-studio" className="space-y-2.5 rounded-[8px] border border-strong bg-card p-3">
      <Row cls="!items-start">
        <div className="min-w-0 flex-1 space-y-0.5 [overflow-wrap:anywhere]">
          <div className="flex flex-wrap items-center gap-2">
            <span dir="auto" className="font-semibold text-[12.5px]" title={preview.fileName}>
              {shortMiddle(preview.fileName, 26, 16)}
            </span>
            <span className="text-[11px] text-sec tabular-nums">
              {preview.mimeType} · {formatBytes(preview.sizeBytes)}{preview.truncated ? " · Truncated" : ""}
            </span>
          </div>
          <p
            data-testid="cloak-tm-preview-hash-status" data-hash-status={hashStatus.status}
            className={`flex flex-wrap items-center gap-1.5 text-[11px] ${hashToneCls}`}
          >
            {hashStatus.status === "verified" ? <CheckCircle2 aria-hidden="true" className="h-3.5 w-3.5 shrink-0" />
              : hashStatus.status === "mismatch" ? <XCircle aria-hidden="true" className="h-3.5 w-3.5 shrink-0" />
              : hashStatus.status === "truncated" ? <AlertTriangle aria-hidden="true" className="h-3.5 w-3.5 shrink-0" />
              : <ShieldAlert aria-hidden="true" className="h-3.5 w-3.5 shrink-0" />}
            <span>{hashStatus.label}:</span>
            <bdi dir="ltr" className="font-mono-cloak text-sec" title={preview.sha256}>{shortMiddle(preview.sha256, 12, 8)}</bdi>
          </p>
        </div>
        {preview.textPreview && (
          <Btn sm cls="inline-flex items-center gap-1 shrink-0" onClick={() => onCopy(preview.textPreview!, preview.fileName)}>
            <Copy aria-hidden="true" className="h-3 w-3" />Copy
          </Btn>
        )}
      </Row>
      <AlertBanner
        tone={preview.safety.flagged
          ? (preview.safety.riskLevel === "high" || preview.safety.riskLevel === "critical" ? "err" : "warn") : "info"}
        title={preview.safety.flagged ? `Safety notice (${lbl(SAFETY_LABEL, preview.safety.riskLevel)})` : "Read-only preview"}
      >
        <p dir="auto">{preview.untrustedDataWarning}</p>
        {preview.safety.flagged && preview.safety.reasons.length > 0 && (
          <p dir="auto" className="text-[11px]">{preview.safety.reasons.join(" · ")}</p>
        )}
      </AlertBanner>
      {preview.renderKind === "image" ? (
        safeImg ? (
          <div className="flex justify-center rounded-[6px] border border-hairline bg-subtle p-2">
            <img
              src={preview.imageDataUrl!} alt={preview.fileName} onError={() => setImgBroken(true)}
              className="max-h-80 w-auto max-w-full rounded object-contain"
            />
          </div>
        ) : (
          <SubtlePanel className="text-[11.5px] text-warn">
            {preview.imageDataUrl?.toLowerCase().startsWith("data:image/svg")
              ? "SVG preview blocked for safety. Inspect the raw text or download locally."
              : "Image preview could not be rendered safely."}
          </SubtlePanel>
        )
      ) : preview.renderKind === "csv" && preview.csvHeaders.length > 0 ? (
        <div className={PREVIEW_BOX}>
          <table className="w-full border-collapse text-left text-[11.5px] tabular-nums">
            <thead className="sticky top-0 bg-card border-b border-hairline">
              <tr>
                {preview.csvHeaders.map((h, i) => (
                  <th key={i} dir="auto" className="px-2.5 py-1.5 font-semibold text-sec whitespace-nowrap">{h || `Col ${i + 1}`}</th>
                ))}
              </tr>
            </thead>
            <tbody className="divide-y divide-hairline">
              {preview.csvRows.map((row, rIdx) => (
                <tr key={rIdx} className="hover:bg-hover">
                  {preview.csvHeaders.map((_, cIdx) => (
                    <td key={cIdx} dir="auto" className="px-2.5 py-1 max-w-[240px] truncate" title={row[cIdx] ?? ""}>
                      {row[cIdx] ?? ""}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : preview.renderKind === "diff" && diffLines.length > 0 ? (
        <div dir="ltr" className={`${PREVIEW_BOX} font-mono-cloak text-[11px]`}>
          {diffLines.map((line) => (
            <div key={line.lineNumber} className={`flex gap-2 px-2 py-0.5 whitespace-pre ${DIFF_TONE[line.kind] ?? "text-ink"}`}>
              <span className="w-8 shrink-0 text-right text-muted tabular-nums">{line.lineNumber}</span>
              <span className="min-w-0 flex-1">{line.text}</span>
            </div>
          ))}
        </div>
      ) : preview.renderKind === "code" || preview.renderKind === "json" ? (
        <pre dir="ltr" className={`${PREVIEW_BOX} p-2.5 font-mono-cloak text-[11px] whitespace-pre`}>{preview.textPreview ?? ""}</pre>
      ) : preview.renderKind === "binary" ? (
        <SubtlePanel className="text-[11.5px] text-sec">
          Binary deliverable ({formatBytes(preview.sizeBytes)}) — text preview omitted.
        </SubtlePanel>
      ) : (
        <pre dir="auto" className={`${PREVIEW_BOX} p-2.5 font-sans text-[12px] whitespace-pre-wrap break-words`}>
          {preview.textPreview ?? ""}
        </pre>
      )}
    </div>
  );
}
