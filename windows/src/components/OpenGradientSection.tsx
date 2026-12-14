import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AlertTriangle, ArrowUpRight, CheckCircle2, Lock, RefreshCw } from "lucide-react";
import { cloakIpc } from "../lib/ipc";
import { errText, formatCount, formatDecimalString, formatInt, shortMiddle } from "../lib/format";
import { useAsyncAction, useFilteredPage } from "../lib/hooks";
import { Disclosure, SegmentedControl, StatusPill } from "./Controls";
import { OutsideLink } from "./Feedback";
import { AlertBanner, CopyButton, KvList, SectionCard, ShowMoreFooter, SubtlePanel, TechnicalErrorBanner } from "./primitives";

interface OgStatus {
  allowedInCurrentProfile: boolean; profileNotice: string | null;
  authKind: "none" | "developerApiKey" | "chatSession" | "refreshUncertain";
  accountEmail: string | null; relayUrl: string; registryRpcUrl: string; expectedPcrHash: string | null;
  settlementMode: "private" | "batchHashed"; verifyBeforeRelease: boolean;
  walletAddress: string | null; paymentUncertainPending: boolean; unresolvedOperations: number;
  recentReceipts: OgReceipt[];
}
interface OgOpgStatus {
  address: string | null; opgBalanceDisplay: string; ethBalanceWei: string; permit2AllowanceDisplay: string;
  hasMinimumGas: boolean;
}
interface OgTee {
  teeId: string; endpoint: string; paymentAddress: string; pcrHash: string;
  hasOhttp: boolean; hasTlsPin: boolean;
}
interface OgReceipt {
  operationId: string; mode: string; model: string; upstreamProvider: string; recordedAt: string; verifiedLocally: boolean;
  teeEndpoint: string; pcrHash: string; paymentTxHash: string | null; settlementMode: string | null;
  costStatus: string; disclosure: string;
}

const PAGE_SIZE = 20;

function formatPermit2Allowance(raw: string): { display: string; unlimited: boolean } {
  const cleaned = raw.trim().replaceAll(",", "");
  const token = cleaned.split(/\s+/)[0] ?? cleaned;
  const intPart = token.split(".")[0] ?? token;
  const numeric = Number(token);
  if (intPart.length >= 19 || (Number.isFinite(numeric) && numeric >= 1e18)) {
    return { display: "Unlimited", unlimited: true };
  }
  return { display: `${formatDecimalString(token, 6)} OPG`, unlimited: false };
}

function validateOpgCap(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) return "Enter a positive $OPG cap.";
  if (!/^\d+(\.\d{1,18})?$/.test(trimmed)) return "Use a positive decimal value (up to 18 decimals).";
  const n = Number(trimmed);
  if (!Number.isFinite(n) || n <= 0 || n > 1_000_000) return "Cap must be greater than 0 and at most 1,000,000 OPG.";
  return null;
}

const OG_RELAY_HOSTS = new Set(["chat-api.memchat.io", "chat-api.opengradient.ai"]);
const OG_RELAY_PATHS = new Set(["/api/v1/developer/ohttp", "/api/v1/chat/ohttp"]);
function validateRelayUrl(raw: string): string | null {
  const t = raw.trim();
  if (!t) return "Enter an allowlisted OpenGradient HTTPS relay URL.";
  try {
    const u = new URL(t);
    if (u.protocol !== "https:" || u.username || u.password || u.hash) return "Relay URL must be clean HTTPS without credentials or fragments.";
    if (!OG_RELAY_HOSTS.has(u.hostname.toLowerCase())) return "Host must be chat-api.memchat.io or chat-api.opengradient.ai.";
    if (!OG_RELAY_PATHS.has(u.pathname)) return "Path must be /api/v1/developer/ohttp or /api/v1/chat/ohttp.";
    return null;
  } catch { return "Enter a valid HTTPS OpenGradient relay URL."; }
}

function validatePcrHash(raw: string): string | null {
  const t = raw.trim();
  return !t || /^0x[0-9a-fA-F]{64}$/.test(t) ? null : "PCR pin must be empty or 0x followed by 64 hex characters.";
}

export function OpenGradientSection({ canReachCloud, termsAccepted, onOpenOverview, onAnnounce }: {
  canReachCloud: boolean; termsAccepted: boolean; onOpenOverview: () => void; onAnnounce: (msg: string) => void;
}) {
  const [tab, setTab] = useState<"private" | "verified" | "receipts">("private");
  const [status, setStatus] = useState<OgStatus | null>(null);
  const [opg, setOpg] = useState<OgOpgStatus | null>(null);
  const [tees, setTees] = useState<OgTee[]>([]);
  const [receipts, setReceipts] = useState<OgReceipt[]>([]);
  const [apiKeyDraft, setApiKeyDraft] = useState("");
  const [relayDraft, setRelayDraft] = useState("");
  const [pcrDraft, setPcrDraft] = useState("");
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const [authUrl, setAuthUrl] = useState<string | null>(null);
  const [lastTxHash, setLastTxHash] = useState<string | null>(null);
  const dirtyRef = useRef({ relay: false, pcr: false });
  const [capDraft, setCapDraft] = useState("5.0");
  const [receiptsShown, setReceiptsShown] = useState(PAGE_SIZE);
  const [note, setNote] = useState<string | null>(null);
  const action = useAsyncAction(async (fn: () => Promise<void>) => { setNote(null); setLastTxHash(null); await fn(); await refresh(); });
  const { busy, error, setError, run } = action;

  const refresh = useCallback(async () => {
    try {
      const [st, r] = await Promise.all([
        cloakIpc.opengradientAction<OgStatus>("status"),
        cloakIpc.opengradientAction<OgReceipt[]>("recent_receipts"),
      ]);
      setStatus(st); setReceipts(r);
      if (st.authKind === "chatSession") setAuthUrl(null);
      if (!dirtyRef.current.relay) setRelayDraft(st.relayUrl);
      if (!dirtyRef.current.pcr) setPcrDraft(st.expectedPcrHash ?? "");
    } catch (e) { setError(errText(e)); }
  }, [setError]);

  useEffect(() => { void refresh(); }, [refresh]);

  const capError = useMemo(() => validateOpgCap(capDraft), [capDraft]);
  const relayError = useMemo(() => validateRelayUrl(relayDraft), [relayDraft]);
  const pcrError = useMemo(() => validatePcrHash(pcrDraft), [pcrDraft]);
  const teesPage = useFilteredPage(tees, (t, q) =>
    t.endpoint.toLowerCase().includes(q) || t.teeId.toLowerCase().includes(q) || t.pcrHash.toLowerCase().includes(q) || t.paymentAddress.toLowerCase().includes(q), PAGE_SIZE);

  const permit2Fmt = opg ? formatPermit2Allowance(opg.permit2AllowanceDisplay) : null;
  const connBadge: { tone: "green" | "amber" | "neutral"; label: string } = !status
    ? { tone: "neutral", label: "Checking…" }
    : status.authKind === "refreshUncertain" ? { tone: "amber", label: "Reconnect needed" }
    : status.paymentUncertainPending ? { tone: "amber", label: "Payment pending" }
    : status.verifyBeforeRelease === false ? { tone: "amber", label: "Signature check off" }
    : status.authKind !== "none" || status.walletAddress ? { tone: "green", label: "Connected" }
    : { tone: "neutral", label: "Not connected" };

  return (
    <div className="space-y-4">
      <SectionCard
        title="OpenGradient"
        subtitle="Use an OpenGradient account or API key, or pay per message in Base $OPG. Cloak verifies response signatures locally before showing answers."
        badge={<StatusPill tone={connBadge.tone}>{connBadge.label}</StatusPill>}
        className="p-5 space-y-3.5"
      >
        <div className="min-w-0 max-w-full">
          <SegmentedControl<"private" | "verified" | "receipts"> ariaLabel="OpenGradient mode" value={tab} onChange={setTab} options={[
            { value: "private", label: "Account / Key" },
            { value: "verified", label: "Pay per message ($OPG)" },
            { value: "receipts", label: `Receipts (${formatInt(receipts.length)})` },
          ]} />
        </div>

        <AlertBanner tone="info" title="Upstream provider notice">
          <p className="text-[12px] text-sec">OpenGradient runs your request through a verified proxy server and forwards it to commercial AI providers (OpenAI, Anthropic, Google, xAI), who receive plaintext.</p>
        </AlertBanner>
        <TechnicalErrorBanner error={error} />
        {note && (
          <AlertBanner tone="ok" actions={lastTxHash ? <CopyButton value={lastTxHash} label="Copy Tx Hash" onAnnounce={onAnnounce} announceMsg="Copied transaction hash" className="cloak-btn-secondary py-0.5 px-2 text-[11px]" /> : undefined}>
            <p className="text-[12px] [overflow-wrap:anywhere]">{note}</p>
          </AlertBanner>
        )}
        {authUrl && (
          <AlertBanner tone="info" title="Finish signing in with your browser" actions={
            <>
              <OutsideLink href={authUrl} label="Open Sign-in Page" />
              <CopyButton value={authUrl} label="Copy Link" onAnnounce={onAnnounce} announceMsg="Copied OpenGradient sign-in link" className="cloak-btn-secondary py-0.5 px-2 text-[11px]" />
            </>
          }>
            <p className="text-[12px] text-sec">If your browser didn&apos;t open automatically, open the sign-in page or copy the link.</p>
          </AlertBanner>
        )}

        {tab === "private" && (
          <div className="space-y-3">
            <SubtlePanel className="p-3.5 space-y-2.5">
              <form className="space-y-2.5" onSubmit={(e) => { e.preventDefault(); if (!busy && apiKeyDraft.trim()) void run(async () => { await cloakIpc.opengradientAction("set_api_key", { apiKey: apiKeyDraft.trim() }); setApiKeyDraft(""); onAnnounce("Saved OpenGradient API key"); }); }}>
                <label htmlFor="og-api-key-input" className="text-[12.5px] font-semibold block cursor-pointer">OpenGradient API Key (no wallet needed)</label>
                {status?.authKind === "chatSession" && status.accountEmail && (
                  <p className="text-[11.5px] text-sec [overflow-wrap:anywhere]" title={status.accountEmail}>
                    Signed in as <span className="font-mono-cloak text-ink">{status.accountEmail}</span>
                  </p>
                )}
                <div className="flex flex-wrap gap-2">
                  <input id="og-api-key-input" type="password" value={apiKeyDraft} onChange={(e) => setApiKeyDraft(e.target.value)} placeholder="df_sk_..." className="cloak-input font-mono-cloak min-w-[12rem] flex-1" />
                  <button type="submit" disabled={busy || !apiKeyDraft.trim()} className="cloak-btn-primary shrink-0">Save Key</button>
                  {status && status.authKind !== "none" && <button type="button" disabled={busy} className="cloak-btn-secondary shrink-0" onClick={() => void run(async () => { await cloakIpc.opengradientAction("disconnect"); setAuthUrl(null); onAnnounce("Disconnected OpenGradient"); })}>Disconnect</button>}
                </div>
              </form>
              <div className="flex flex-wrap items-center gap-2 pt-1">
                <button type="button" disabled={busy || !canReachCloud} className="cloak-btn-secondary inline-flex items-center gap-1" onClick={() => void run(async () => { const res = await cloakIpc.opengradientAction<{ authUrl: string; callbackPort: number }>("start_cli_auth"); setAuthUrl(res.authUrl); setNote("Browser sign-in started. Complete sign-in in your browser."); })}>Sign in with Browser<ArrowUpRight aria-hidden="true" className="h-3.5 w-3.5 shrink-0" /></button>
                <button type="button" disabled={busy || !canReachCloud} className="cloak-btn-secondary inline-flex items-center gap-1" onClick={() => void run(async () => { const d = await cloakIpc.opengradientAction<{ activeTeeCount: number }>("doctor"); setNote(`Connection verified: ${formatCount(d.activeTeeCount, "active server", "active servers")} ready.`); })}><RefreshCw aria-hidden="true" className="h-3.5 w-3.5 shrink-0" />Test Connection</button>
              </div>
            </SubtlePanel>
          </div>
        )}

        {tab === "verified" && (
          <div className="space-y-3">
            {!termsAccepted ? (
              <SubtlePanel className="flex flex-wrap items-center justify-between gap-3 p-3.5 text-[12.5px]"><span className="min-w-0 flex-1 text-sec">Accept Beta Wallet Terms in Overview to create or spend from an OpenGradient Base $OPG wallet.</span><button type="button" className="cloak-btn-primary shrink-0" onClick={onOpenOverview}>Review Terms…</button></SubtlePanel>
            ) : (
              <>
                {status?.paymentUncertainPending && (
                  <AlertBanner tone="warn" icon={<AlertTriangle aria-hidden="true" className="h-4 w-4" />} title="Previous Base $OPG payment status is pending" actions={<button type="button" disabled={busy} className="cloak-btn-secondary" onClick={() => void run(async () => { await cloakIpc.opengradientAction("clear_payment_guard"); setNote("Cleared payment guard after verification."); })}>I checked my balance</button>}>
                    <p className="text-[12px] text-sec">Check your Base $OPG balance before clearing this guard so Cloak never double-pays an uncertain charge.</p>
                  </AlertBanner>
                )}
                <SubtlePanel className="p-3.5 space-y-2.5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <p className="text-[12.5px] font-semibold">Dedicated Base $OPG Wallet</p>
                    {!status?.walletAddress
                      ? <button type="button" disabled={busy} className="cloak-btn-primary" onClick={() => void run(async () => { await cloakIpc.opengradientAction("create_wallet"); onAnnounce("Created OpenGradient Base wallet"); })}>Create $OPG Wallet</button>
                      : <div className="flex flex-wrap items-center gap-2"><code className="font-mono-cloak text-[11.5px]" title={status.walletAddress}>{shortMiddle(status.walletAddress, 10, 8)}</code><CopyButton label="Copy" ariaLabel="Copy wallet address" value={status.walletAddress} onAnnounce={onAnnounce} /><button type="button" disabled={busy || !canReachCloud} className="cloak-btn-secondary shrink-0" onClick={() => void run(async () => { const s = await cloakIpc.opengradientAction<OgOpgStatus>("opg_status"); setOpg(s); })}>Check Balance</button></div>}
                  </div>
                  {opg && permit2Fmt && (
                    <KvList rows={[
                      { label: "$OPG Balance (Base)", value: `${formatDecimalString(opg.opgBalanceDisplay, 6)} OPG`, mono: true },
                      { label: "Base ETH gas", value: opg.hasMinimumGas ? "Ready" : "Low (<0.0002 ETH)", mono: true },
                      {
                        label: "Spending allowance",
                        value: <span title={`Raw allowance: ${opg.permit2AllowanceDisplay} OPG`}>{permit2Fmt.display}</span>,
                        mono: !permit2Fmt.unlimited,
                        actions: permit2Fmt.unlimited ? <CopyButton label="Copy Raw" ariaLabel="Copy raw spending allowance" value={opg.permit2AllowanceDisplay} onAnnounce={onAnnounce} className="cloak-btn-secondary px-2 py-0.5 text-[10.5px]" /> : undefined,
                      },
                    ]} />
                  )}
                  {status?.walletAddress && (
                    <div className="space-y-1 pt-1 border-t border-hairline">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="text-[12px] text-sec">Spending cap ($OPG):</span>
                        <input type="text" inputMode="decimal" value={capDraft} onChange={(e) => setCapDraft(e.target.value)} aria-invalid={capError !== null} className="cloak-input font-mono-cloak min-w-[6rem] w-28" />
                        <button type="button" disabled={busy || !canReachCloud || capError !== null || Boolean(status.paymentUncertainPending) || (opg !== null && !opg.hasMinimumGas)} title={status.paymentUncertainPending ? "Clear the pending payment guard first." : opg !== null && !opg.hasMinimumGas ? "Fund at least 0.0002 Base ETH for gas before approving a spending cap." : undefined} className="cloak-btn-secondary shrink-0" onClick={() => void run(async () => { const r = await cloakIpc.opengradientAction<{ txHash: string }>("opg_approve_permit2", { opgCap: capDraft.trim() }); setLastTxHash(r.txHash); setNote(`Spending cap approval sent (${shortMiddle(r.txHash, 10, 6)}).`); })}>Approve Cap</button>
                      </div>
                      {capError && <p role="alert" className="text-[11px] text-err">{capError}</p>}
                      {!capError && opg !== null && !opg.hasMinimumGas && <p className="text-[11px] text-warn">Base ETH gas is below 0.0002 ETH — fund Base ETH before approving a spending cap.</p>}
                    </div>
                  )}
                </SubtlePanel>
              </>
            )}
          </div>
        )}

        {tab === "receipts" && (
          <div className="space-y-3">
            <SubtlePanel className="p-3.5 space-y-2">
              <p className="text-[12.5px] font-semibold">Recent Verified Receipts ({formatInt(receipts.length)})</p>
              {receipts.length === 0 ? <p className="text-[12px] text-muted">No OpenGradient turns completed yet.</p> : (
                <div className="space-y-1.5 max-h-64 overflow-y-auto">
                  {receipts.slice(0, receiptsShown).map((r) => (
                    <div key={r.operationId} className="rounded-[7px] border border-hairline bg-card px-3 py-2 text-[11.5px] space-y-1">
                      <div className="flex items-center justify-between gap-2">
                        <span className="min-w-0 flex-1 font-medium truncate" title={`${r.model} (${r.mode})`}>{r.model} ({r.mode})</span>
                        <StatusPill tone={r.verifiedLocally ? "green" : "red"} icon={r.verifiedLocally ? <CheckCircle2 aria-hidden="true" className="h-3 w-3 shrink-0" /> : <Lock aria-hidden="true" className="h-3 w-3 shrink-0" />}>{r.verifiedLocally ? "Verified" : "Blocked"}</StatusPill>
                      </div>
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <p className="min-w-0 flex-1 font-mono-cloak text-[10.5px] text-muted truncate" title={`${r.teeEndpoint}${r.paymentTxHash ? ` · tx ${r.paymentTxHash}` : ""}${r.settlementMode ? ` · ${r.settlementMode}` : ""}`}>{r.teeEndpoint}{r.paymentTxHash ? ` · tx ${shortMiddle(r.paymentTxHash, 8, 6)}` : ""}{r.settlementMode ? ` · ${r.settlementMode}` : ""}</p>
                        <div className="flex shrink-0 items-center gap-1">
                          <CopyButton label="Copy Endpoint" ariaLabel="Copy endpoint URL" value={r.teeEndpoint} onAnnounce={onAnnounce} announceMsg="Copied endpoint URL" className="cloak-btn-secondary px-2 py-0.5 text-[10.5px]" />
                          {r.paymentTxHash && <CopyButton label="Copy Tx" ariaLabel="Copy transaction hash" value={r.paymentTxHash} onAnnounce={onAnnounce} announceMsg="Copied transaction hash" className="cloak-btn-secondary px-2 py-0.5 text-[10.5px]" />}
                        </div>
                      </div>
                    </div>
                  ))}
                  <ShowMoreFooter shown={Math.min(receiptsShown, receipts.length)} total={receipts.length} step={PAGE_SIZE} onMore={() => setReceiptsShown((n) => n + PAGE_SIZE)} />
                </div>
              )}
            </SubtlePanel>
          </div>
        )}

        <Disclosure title="Advanced" subtitle="Relay URL, settlement mode & enclave pin" open={advancedOpen} onToggle={() => setAdvancedOpen((v) => !v)}>
          <div className="space-y-3">
            <div className="space-y-2">
              <p className="text-[12px] font-medium text-sec">OHTTP Relay URL (allowlisted OpenGradient hosts only)</p>
              <div className="flex flex-wrap gap-2">
                <input type="text" value={relayDraft} onChange={(e) => { dirtyRef.current.relay = true; setRelayDraft(e.target.value); }} aria-invalid={relayError !== null} className="cloak-input font-mono-cloak min-w-[12rem] flex-1" />
                <button type="button" disabled={busy || relayError !== null} className="cloak-btn-secondary shrink-0" onClick={() => void run(async () => { await cloakIpc.opengradientAction("set_relay_url", { relayUrl: relayDraft.trim() }); dirtyRef.current.relay = false; setNote("Updated OHTTP relay URL."); })}>Save Relay</button>
              </div>
              {relayError && <p role="alert" className="text-[11px] text-err">{relayError}</p>}
            </div>

            <div className="flex flex-wrap items-center justify-between gap-2 border-t border-hairline pt-3">
              <div className="min-w-0 flex-1">
                <p className="text-[12px] font-semibold">Settlement Mode</p>
                <p className="text-[11.5px] text-sec">Defaults to Private (off-chain proof only). Batch Hashed commits hashes only; plaintext is never put on-chain.</p>
              </div>
              <div className="min-w-0 max-w-full">
                <SegmentedControl<"private" | "batch"> ariaLabel="Settlement mode" value={status?.settlementMode === "batchHashed" ? "batch" : "private"} onChange={(m) => void run(async () => { await cloakIpc.opengradientAction("set_settlement_mode", { settlementMode: m }); onAnnounce(`OpenGradient settlement set to ${m}`); })} options={[{ value: "private", label: "Private" }, { value: "batch", label: "Batch Hashed" }]} />
              </div>
            </div>

            <div className="space-y-2 border-t border-hairline pt-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <p className="text-[12px] font-semibold">Optional Enclave PCR Pin (fail-closed)</p>
                <button type="button" disabled={busy || !canReachCloud} className="cloak-btn-secondary inline-flex items-center gap-1 shrink-0" onClick={() => void run(async () => { const list = await cloakIpc.opengradientAction<OgTee[]>("list_active_tees"); setTees(list); teesPage.resetPage(); setNote(`Loaded ${formatCount(list.length, "active enclave", "active enclaves")}.`); })}><RefreshCw aria-hidden="true" className="h-3.5 w-3.5 shrink-0" />Discover Enclaves</button>
              </div>
              <div className="flex flex-wrap gap-2">
                <input type="text" value={pcrDraft} onChange={(e) => { dirtyRef.current.pcr = true; setPcrDraft(e.target.value); }} aria-invalid={pcrError !== null} placeholder="Optional 0x... 64-hex PCR hash" className="cloak-input font-mono-cloak min-w-[12rem] flex-1" />
                <button type="button" disabled={busy || pcrError !== null} className="cloak-btn-secondary shrink-0" onClick={() => void run(async () => { await cloakIpc.opengradientAction("set_pcr_pin", { pcrHash: pcrDraft.trim() || null }); dirtyRef.current.pcr = false; setNote(pcrDraft.trim() ? "Saved enclave PCR pin." : "Cleared PCR pin."); })}>Save Pin</button>
              </div>
              {pcrError && <p role="alert" className="text-[11px] text-err">{pcrError}</p>}
              {tees.length > 0 && (
                <div className="space-y-2 pt-1">
                  {tees.length > 5 && (
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <input type="search" value={teesPage.query} onChange={(e) => teesPage.setQuery(e.target.value)} placeholder="Filter enclaves by endpoint, ID, or PCR…" className="cloak-input min-w-[12rem] flex-1" />
                      <span className="text-[11px] text-muted tabular-nums">Showing {formatInt(Math.min(teesPage.shown, teesPage.filtered.length))} of {formatInt(teesPage.filtered.length)}</span>
                    </div>
                  )}
                  {teesPage.filtered.length === 0 ? (
                    <p className="text-[12px] text-muted">No active enclaves match your filter.</p>
                  ) : (
                    <div className="space-y-1.5 max-h-64 overflow-y-auto">
                      {teesPage.filtered.slice(0, teesPage.shown).map((t) => (
                        <div key={t.teeId} className="rounded-[7px] border border-hairline bg-card px-3 py-2 text-[11.5px] space-y-1">
                          <div className="flex items-center justify-between gap-2">
                            <span className="min-w-0 flex-1 font-mono-cloak font-medium truncate" title={t.endpoint}>{t.endpoint}</span>
                            <div className="flex items-center gap-1.5 shrink-0">
                              <span className="text-[11px] text-sec">{[t.hasOhttp && "OHTTP", t.hasTlsPin && "TLS Pin"].filter(Boolean).join(" · ")}</span>
                              <CopyButton label="Copy URL" ariaLabel="Copy enclave endpoint" value={t.endpoint} onAnnounce={onAnnounce} announceMsg="Copied enclave endpoint" className="cloak-btn-secondary px-2 py-0.5 text-[10.5px]" />
                            </div>
                          </div>
                          <div className="flex items-center justify-between gap-2">
                            <p className="min-w-0 flex-1 font-mono-cloak text-[10.5px] text-muted truncate" title={`PCR: ${t.pcrHash} · PayTo: ${t.paymentAddress}`}>PCR: {shortMiddle(t.pcrHash, 12, 8)} · PayTo: {shortMiddle(t.paymentAddress, 8, 6)}</p>
                            <CopyButton label="Copy PCR" ariaLabel="Copy PCR hash" value={t.pcrHash} onAnnounce={onAnnounce} className="cloak-btn-secondary px-2 py-0.5 text-[10.5px]" />
                          </div>
                        </div>
                      ))}
                      <ShowMoreFooter shown={Math.min(teesPage.shown, teesPage.filtered.length)} total={teesPage.filtered.length} step={PAGE_SIZE} onMore={teesPage.showMore} />
                    </div>
                  )}
                </div>
              )}
            </div>
          </div>
        </Disclosure>
      </SectionCard>
    </div>
  );
}
