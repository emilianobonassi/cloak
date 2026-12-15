import { useCallback, useEffect, useState } from "react";
import { ArrowUpRight, CheckCircle2, Lock } from "lucide-react";
import { cloakIpc } from "../lib/ipc";
import type { OgOpgLite, OgStatusLite } from "../lib/cloudPickerState";
import { errText, formatCount, formatDecimalString, formatInt, shortMiddle } from "../lib/format";
import { useDirtyDrafts, useNotifiedAction } from "../lib/hooks";
import { Disclosure, SegmentedControl, StatusPill } from "./Controls";
import { OutsideLink } from "./Feedback";
import { CloudProviderLogo } from "./ProviderLogos";
import { AlertBanner, CopyButton, FilterableList, InlineSaveField, ItemRow, KvList, PaginatedList, ProviderApiKeyForm, RefreshButton, SectionCard, SubtlePanel, TechnicalErrorBanner, UncertainPaymentBanner } from "./primitives";
import { OperatingWalletCard } from "./WalletPrimitives";

interface OgStatus extends OgStatusLite { accountEmail: string | null; relayUrl: string; expectedPcrHash: string | null; settlementMode: "private" | "batchHashed"; verifyBeforeRelease: boolean; }
interface OgOpgStatus extends OgOpgLite { permit2AllowanceDisplay: string; }
interface OgTee { teeId: string; endpoint: string; paymentAddress: string; pcrHash: string; hasOhttp: boolean; hasTlsPin: boolean; }
interface OgReceipt { operationId: string; mode: string; model: string; verifiedLocally: boolean; teeEndpoint: string; paymentTxHash: string | null; settlementMode: string | null; }

const PAGE_SIZE = 20, OG_RELAY_HOSTS = new Set(["chat-api.memchat.io", "chat-api.opengradient.ai"]), OG_RELAY_PATHS = new Set(["/api/v1/developer/ohttp", "/api/v1/chat/ohttp"]);

function formatPermit2Allowance(raw: string): { display: string; unlimited: boolean } {
  const token = raw.trim().replaceAll(",", "").split(/\s+/)[0] ?? raw.trim(), intPart = token.split(".")[0] ?? token;
  if (intPart.length >= 19 || (Number.isFinite(Number(token)) && Number(token) >= 1e18)) return { display: "Unlimited", unlimited: true };
  return { display: `${formatDecimalString(token, 6)} OPG`, unlimited: false };
}

function validateOpgCap(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) return "Enter a positive $OPG cap.";
  if (!/^\d+(\.\d{1,18})?$/.test(trimmed)) return "Use a positive decimal value (up to 18 decimals).";
  const n = Number(trimmed);
  return !Number.isFinite(n) || n <= 0 || n > 1_000_000 ? "Cap must be greater than 0 and at most 1,000,000 OPG." : null;
}

function validateRelayUrl(raw: string): string | null {
  const t = raw.trim();
  if (!t) return "Enter an allowlisted OpenGradient HTTPS relay URL.";
  try {
    const u = new URL(t);
    if (u.protocol !== "https:" || u.username || u.password || u.hash) return "Relay URL must be clean HTTPS without credentials or fragments.";
    if (!OG_RELAY_HOSTS.has(u.hostname.toLowerCase())) return "Host must be chat-api.memchat.io or chat-api.opengradient.ai.";
    return OG_RELAY_PATHS.has(u.pathname) ? null : "Path must be /api/v1/developer/ohttp or /api/v1/chat/ohttp.";
  } catch { return "Enter a valid HTTPS OpenGradient relay URL."; }
}

const validatePcrHash = (raw: string): string | null =>
  !raw.trim() || /^0x[0-9a-fA-F]{64}$/.test(raw.trim()) ? null : "PCR pin must be empty or 0x followed by 64 hex characters.";

export function OpenGradientSection({ canReachCloud, termsAccepted, onOpenOverview, onAnnounce }: {
  canReachCloud: boolean; termsAccepted: boolean; onOpenOverview: () => void; onAnnounce: (msg: string) => void;
}) {
  const [tab, setTab] = useState<"private" | "verified" | "receipts">("private"), [status, setStatus] = useState<OgStatus | null>(null);
  const [opg, setOpg] = useState<OgOpgStatus | null>(null), [tees, setTees] = useState<OgTee[]>([]), [receipts, setReceipts] = useState<OgReceipt[]>([]);
  const [advancedOpen, setAdvancedOpen] = useState(false), [authUrl, setAuthUrl] = useState<string | null>(null), [lastTxHash, setLastTxHash] = useState<string | null>(null), [capDraft, setCapDraft] = useState("5.0");
  const action = useNotifiedAction(onAnnounce), { busy, error, setError, notice } = action;
  const { drafts, setDraft, clearDirty } = useDirtyDrafts({ relay: status?.relayUrl ?? "", pcr: status?.expectedPcrHash ?? "" });

  const refresh = useCallback(async () => {
    try {
      const [st, r] = await Promise.all([cloakIpc.opengradientAction<OgStatus>("status"), cloakIpc.opengradientAction<OgReceipt[]>("recent_receipts")]);
      setStatus(st); setReceipts(r);
      if (st.authKind === "chatSession") setAuthUrl(null);
    } catch (e) { setError(errText(e)); }
  }, [setError]);
  useEffect(() => { void refresh(); }, [refresh]);

  const run = (fn: () => Promise<string | void>) => action.run(async () => { setLastTxHash(null); const msg = await fn(); await refresh(); return msg; });
  const capError = validateOpgCap(capDraft), relayError = validateRelayUrl(drafts.relay), pcrError = validatePcrHash(drafts.pcr);
  const permit2Fmt = opg ? formatPermit2Allowance(opg.permit2AllowanceDisplay) : null;
  const connBadge: [tone: "green" | "amber" | "neutral", label: string] = !status ? ["neutral", "Checking…"]
    : status.authKind === "refreshUncertain" ? ["amber", "Reconnect needed"]
    : status.paymentUncertainPending ? ["amber", "Payment pending"]
    : status.verifyBeforeRelease === false ? ["amber", "Signature check off"]
    : status.authKind !== "none" || status.walletAddress ? ["green", "Connected"] : ["neutral", "Not connected"];

  return (
    <SectionCard title="OpenGradient" icon={<CloudProviderLogo id="opengradient" className="h-4 w-4 shrink-0" />} className="p-5 space-y-3.5" subtitle="Use an OpenGradient account or API key, or pay per message in Base $OPG. Cloak verifies response signatures locally before showing answers." badge={<StatusPill tone={connBadge[0]}>{connBadge[1]}</StatusPill>}>
      <SegmentedControl<"private" | "verified" | "receipts"> ariaLabel="OpenGradient mode" value={tab} onChange={setTab} options={[
        { value: "private", label: "Account / Key" }, { value: "verified", label: "Pay per message ($OPG)" }, { value: "receipts", label: `Receipts (${formatInt(receipts.length)})` },
      ]} />

      <AlertBanner tone="info" title="Upstream provider notice">
        <p className="text-[12px] text-sec">OpenGradient runs your request through a verified proxy server and forwards it to commercial AI providers (OpenAI, Anthropic, Google, xAI), who receive plaintext.</p>
      </AlertBanner>
      <TechnicalErrorBanner error={error} />
      {notice && (
        <AlertBanner tone="ok" actions={lastTxHash ? <CopyButton value={lastTxHash} label="Copy Tx Hash" size="sm" onAnnounce={onAnnounce} announceMsg="Copied transaction hash" /> : undefined}>
          <p className="text-[12px] [overflow-wrap:anywhere]">{notice}</p>
        </AlertBanner>
      )}
      {authUrl && (
        <AlertBanner tone="info" title="Finish signing in with your browser" actions={<><OutsideLink href={authUrl} label="Open Sign-in Page" /><CopyButton value={authUrl} label="Copy Link" size="sm" onAnnounce={onAnnounce} announceMsg="Copied OpenGradient sign-in link" /></>}>
          <p className="text-[12px] text-sec">If your browser didn&apos;t open automatically, open the sign-in page or copy the link.</p>
        </AlertBanner>
      )}

      {tab === "private" && (
        <SubtlePanel className="p-3.5 space-y-2.5">
          {status?.authKind === "chatSession" && status.accountEmail && (
            <p className="text-[11.5px] text-sec [overflow-wrap:anywhere]" title={status.accountEmail}>Signed in as <span className="font-mono-cloak text-ink">{status.accountEmail}</span></p>
          )}
          <ProviderApiKeyForm id="og-api-key-input" label="OpenGradient API Key (no wallet needed)" placeholder="df_sk_..." clearLabel="Disconnect" hasKey={Boolean(status && status.authKind !== "none")}
            onSave={async (apiKey) => { await cloakIpc.opengradientAction("set_api_key", { apiKey }); onAnnounce("Saved OpenGradient API key"); await refresh(); }}
            onClear={async () => { await cloakIpc.opengradientAction("disconnect"); setAuthUrl(null); onAnnounce("Disconnected OpenGradient"); await refresh(); }} />
          <div className="flex flex-wrap items-center gap-2 pt-1">
            <button type="button" disabled={busy || !canReachCloud} className="cloak-btn-secondary inline-flex items-center gap-1" onClick={() => void run(async () => { const res = await cloakIpc.opengradientAction<{ authUrl: string; callbackPort: number }>("start_cli_auth"); setAuthUrl(res.authUrl); return "Browser sign-in started. Complete sign-in in your browser."; })}>Sign in with Browser<ArrowUpRight aria-hidden="true" className="h-3.5 w-3.5 shrink-0" /></button>
            <RefreshButton busy={busy} disabled={!canReachCloud} label="Test Connection" onClick={() => void run(async () => { const d = await cloakIpc.opengradientAction<{ activeTeeCount: number }>("doctor"); return `Connection verified: ${formatCount(d.activeTeeCount, "active server", "active servers")} ready.`; })} />
          </div>
        </SubtlePanel>
      )}

      {tab === "verified" && (
        <div className="space-y-3">
          {!termsAccepted ? (
            <ItemRow className="cloak-subtle p-3.5" primary={<span className="font-normal text-sec">Accept Beta Wallet Terms in Overview to create or spend from an OpenGradient Base $OPG wallet.</span>} actions={<button type="button" className="cloak-btn-primary shrink-0" onClick={onOpenOverview}>Review Terms…</button>} />
          ) : <>
            {status?.paymentUncertainPending && (
              <UncertainPaymentBanner title="Previous Base $OPG payment status is pending" busy={busy} clearLabel="I checked my balance" detail="Check your Base $OPG balance before clearing this guard so Cloak never double-pays an uncertain charge." onClear={() => void run(async () => { await cloakIpc.opengradientAction("clear_payment_guard"); return "Cleared payment guard after verification."; })} />
            )}
            {!status?.walletAddress ? (
              <ItemRow className="cloak-subtle p-3.5" primary="Dedicated Base $OPG Wallet" actions={<button type="button" disabled={busy} className="cloak-btn-primary" onClick={() => void run(async () => { await cloakIpc.opengradientAction("create_wallet"); return "Created OpenGradient Base wallet"; })}>Create $OPG Wallet</button>} />
            ) : <>
              <OperatingWalletCard title="Dedicated Base $OPG Wallet" address={status.walletAddress} refreshing={busy} onAnnounce={onAnnounce}
                onRefresh={canReachCloud ? () => void run(async () => { setOpg(await cloakIpc.opengradientAction<OgOpgStatus>("opg_status")); }) : undefined}
                extra={!canReachCloud ? <button type="button" disabled className="cloak-btn-secondary py-0.5 px-2 text-[11px]">Check Balance</button> : undefined} />
              <SubtlePanel className="p-3 space-y-2.5">
                {opg && permit2Fmt && (
                  <KvList rows={[
                    { label: "$OPG Balance (Base)", value: `${formatDecimalString(opg.opgBalanceDisplay, 6)} OPG`, mono: true },
                    { label: "Base ETH gas", value: opg.hasMinimumGas ? "Ready" : "Low (<0.0002 ETH)", mono: true },
                    { label: "Spending allowance", value: <span title={`Raw allowance: ${opg.permit2AllowanceDisplay} OPG`}>{permit2Fmt.display}</span>, mono: !permit2Fmt.unlimited, actions: permit2Fmt.unlimited ? <CopyButton label="Copy Raw" ariaLabel="Copy raw spending allowance" value={opg.permit2AllowanceDisplay} size="xs" onAnnounce={onAnnounce} /> : undefined },
                  ]} />
                )}
                <InlineSaveField label="Spending cap ($OPG)" htmlFor="og-opg-cap-input" buttonLabel="Approve Cap" busy={busy} error={capError}
                  disabled={!canReachCloud || capError !== null || Boolean(status.paymentUncertainPending) || (opg !== null && !opg.hasMinimumGas)}
                  hint={!capError && opg !== null && !opg.hasMinimumGas ? <span className="text-warn">Base ETH gas is below 0.0002 ETH — fund Base ETH before approving a spending cap.</span> : undefined}
                  onSubmit={() => void run(async () => { const r = await cloakIpc.opengradientAction<{ txHash: string }>("opg_approve_permit2", { opgCap: capDraft.trim() }); setLastTxHash(r.txHash); return `Spending cap approval sent (${shortMiddle(r.txHash, 10, 6)}).`; })}>
                  <input id="og-opg-cap-input" type="text" inputMode="decimal" value={capDraft} onChange={(e) => setCapDraft(e.target.value)} aria-invalid={capError !== null} className="cloak-input font-mono-cloak min-w-[6rem] w-28" />
                </InlineSaveField>
              </SubtlePanel>
            </>}
          </>}
        </div>
      )}

      {tab === "receipts" && (
        <SubtlePanel className="p-3.5 space-y-2">
          <p className="text-[12.5px] font-semibold">Recent Verified Receipts ({formatInt(receipts.length)})</p>
          <PaginatedList items={receipts} step={PAGE_SIZE} as="div" className="space-y-1.5 max-h-64 overflow-y-auto" empty={<p className="text-[12px] text-muted">No OpenGradient turns completed yet.</p>} renderItem={(r) => (
            <ItemRow key={r.operationId} className="rounded-[7px] border border-hairline bg-card px-3 py-2" primary={`${r.model} (${r.mode})`}
              badge={<StatusPill tone={r.verifiedLocally ? "green" : "red"} icon={r.verifiedLocally ? <CheckCircle2 aria-hidden="true" className="h-3 w-3 shrink-0" /> : <Lock aria-hidden="true" className="h-3 w-3 shrink-0" />}>{r.verifiedLocally ? "Verified" : "Blocked"}</StatusPill>}
              secondary={<span className="font-mono-cloak text-[10.5px] text-muted">{r.teeEndpoint}{r.paymentTxHash ? ` · tx ${shortMiddle(r.paymentTxHash, 8, 6)}` : ""}{r.settlementMode ? ` · ${r.settlementMode}` : ""}</span>}
              actions={<><CopyButton label="Copy Endpoint" ariaLabel="Copy endpoint URL" value={r.teeEndpoint} size="xs" onAnnounce={onAnnounce} announceMsg="Copied endpoint URL" />{r.paymentTxHash && <CopyButton label="Copy Tx" ariaLabel="Copy transaction hash" value={r.paymentTxHash} size="xs" onAnnounce={onAnnounce} announceMsg="Copied transaction hash" />}</>} />
          )} />
        </SubtlePanel>
      )}

      <Disclosure title="Advanced" subtitle="Relay URL, settlement mode & enclave pin" open={advancedOpen} onToggle={() => setAdvancedOpen((v) => !v)}>
        <div className="space-y-3">
          <InlineSaveField label="OHTTP Relay URL (allowlisted OpenGradient hosts only)" buttonLabel="Save Relay" busy={busy} disabled={relayError !== null} error={relayError} onSubmit={() => void run(async () => { await cloakIpc.opengradientAction("set_relay_url", { relayUrl: drafts.relay.trim() }); clearDirty("relay"); return "Updated OHTTP relay URL."; })}>
            <input type="text" value={drafts.relay} onChange={(e) => setDraft({ relay: e.target.value })} aria-invalid={relayError !== null} className="cloak-input font-mono-cloak min-w-[12rem] flex-1" />
          </InlineSaveField>
          <ItemRow className="border-t border-hairline pt-3" primary="Settlement Mode" secondary="Defaults to Private (off-chain proof only). Batch Hashed commits hashes only; plaintext is never put on-chain."
            actions={<SegmentedControl<"private" | "batch"> ariaLabel="Settlement mode" value={status?.settlementMode === "batchHashed" ? "batch" : "private"} onChange={(m) => void run(async () => { await cloakIpc.opengradientAction("set_settlement_mode", { settlementMode: m }); return `OpenGradient settlement set to ${m}`; })} options={[{ value: "private", label: "Private" }, { value: "batch", label: "Batch Hashed" }]} />} />
          <div className="space-y-2 border-t border-hairline pt-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <p className="text-[12px] font-semibold">Optional Enclave PCR Pin (fail-closed)</p>
              <RefreshButton busy={busy} disabled={!canReachCloud} label="Discover Enclaves" onClick={() => void run(async () => { const list = await cloakIpc.opengradientAction<OgTee[]>("list_active_tees"); setTees(list); return `Loaded ${formatCount(list.length, "active enclave", "active enclaves")}.`; })} />
            </div>
            <InlineSaveField buttonLabel="Save Pin" busy={busy} disabled={pcrError !== null} error={pcrError} onSubmit={() => void run(async () => { await cloakIpc.opengradientAction("set_pcr_pin", { pcrHash: drafts.pcr.trim() || null }); clearDirty("pcr"); return drafts.pcr.trim() ? "Saved enclave PCR pin." : "Cleared PCR pin."; })}>
              <input type="text" value={drafts.pcr} onChange={(e) => setDraft({ pcr: e.target.value })} aria-invalid={pcrError !== null} placeholder="Optional 0x... 64-hex PCR hash" className="cloak-input font-mono-cloak min-w-[12rem] flex-1" />
            </InlineSaveField>
            <FilterableList items={tees} step={PAGE_SIZE} minToFilter={6} showCount placeholder="Filter enclaves by endpoint, ID, or PCR…" emptyMatchText="No active enclaves match your filter."
              match={(t, q) => t.endpoint.toLowerCase().includes(q) || t.teeId.toLowerCase().includes(q) || t.pcrHash.toLowerCase().includes(q) || t.paymentAddress.toLowerCase().includes(q)}
              renderItem={(t) => (
                <ItemRow key={t.teeId} mono className="rounded-[7px] border border-hairline bg-card px-3 py-2" primary={t.endpoint}
                  badge={<span className="text-[11px] font-normal text-sec">{[t.hasOhttp && "OHTTP", t.hasTlsPin && "TLS Pin"].filter(Boolean).join(" · ")}</span>}
                  secondary={<span className="font-mono-cloak text-[10.5px] text-muted">PCR: {shortMiddle(t.pcrHash, 12, 8)} · PayTo: {shortMiddle(t.paymentAddress, 8, 6)}</span>}
                  actions={<><CopyButton label="Copy URL" ariaLabel="Copy enclave endpoint" value={t.endpoint} size="xs" onAnnounce={onAnnounce} announceMsg="Copied enclave endpoint" /><CopyButton label="Copy PCR" ariaLabel="Copy PCR hash" value={t.pcrHash} size="xs" onAnnounce={onAnnounce} /></>} />
              )} />
          </div>
        </div>
      </Disclosure>
    </SectionCard>
  );
}
