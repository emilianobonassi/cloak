import { useState } from "react";
import { KeyRound, Play, ShieldCheck, Wallet } from "lucide-react";
import {
  formatMicroUsd, parseUsdToMicro, type AppStateSnapshot, type ProviderCredentialsStatusDto,
  type SurplusPermit2Status, type SurplusPrivacyLevel, type SurplusProviderCatalog,
  type SurplusRouteObjective, type SurplusRouteProbeResult, type VaultWalletDto,
} from "../types/cloak";
import { cloakIpc } from "../lib/ipc";
import { SURPLUS_DEFAULT_MODEL } from "../lib/models";
import { useDirtyDrafts, useKeyedAsync } from "../lib/hooks";
import { Disclosure, SegmentedControl, StatusPill } from "./Controls";
import { AlertBanner, CopyButton, FormRow, InlineSaveField, ProviderApiKeyForm, RefreshButton, SectionCard, StatusNote, SubtlePanel, ToggleRow, UncertainPaymentBanner } from "./primitives";
import { OperatingWalletCard } from "./WalletPrimitives";
import { CloudProviderLogo } from "./ProviderLogos";

const PRIVACY_LEVELS: Array<{ value: SurplusPrivacyLevel; label: string }> = [{ value: "none", label: "Default" }, { value: "seller_private", label: "Seller Private" }, { value: "zero_retention", label: "Zero Retention" }, { value: "confidential", label: "Confidential" }];
const ROUTE_OBJECTIVES: Array<{ value: SurplusRouteObjective; label: string }> = [{ value: "price", label: "Cheapest" }, { value: "latency", label: "Fastest" }, { value: "reliability", label: "Reliable" }, { value: "cache", label: "Cache" }];

export function SurplusProviderSection({
  state, creds, surplusWallet, canReachCloud, onStateUpdated, onCredentialsUpdated, onCreateSurplusWallet, onShowWalletQr, onRevealWalletKey, onAnnounce,
}: {
  state: AppStateSnapshot; creds: ProviderCredentialsStatusDto | null; surplusWallet: VaultWalletDto | null; canReachCloud: boolean;
  onStateUpdated: (next: AppStateSnapshot) => void; onCredentialsUpdated: (next: ProviderCredentialsStatusDto) => void;
  onCreateSurplusWallet: () => void; onShowWalletQr: (wallet: VaultWalletDto) => void; onRevealWalletKey: (wallet: VaultWalletDto) => void; onAnnounce: (msg: string) => void;
}) {
  const { drafts, setDraft, clearDirty } = useDirtyDrafts({ cap: ((state.surplusMaxTurnMicroUSD ?? 250_000) / 1_000_000).toFixed(2), disc: state.surplusMinDiscountPct != null ? String(state.surplusMinDiscountPct) : "", pin: state.surplusProviderPin ?? "" });
  const [providers, setProviders] = useState<SurplusProviderCatalog | null>(null), [permit2, setPermit2] = useState<SurplusPermit2Status | null>(null);
  const [permit2CapMicro, setPermit2CapMicro] = useState<number>(50_000_000);
  const [probeResult, setProbeResult] = useState<SurplusRouteProbeResult | null>(null), [showRouting, setShowRouting] = useState(false);
  const act = useKeyedAsync();

  const patchSettings = (patch: Partial<import("../types/cloak").AppSettingsPatch>, msg?: string) => void act.run("settings", async () => { onStateUpdated(await cloakIpc.updateSettings(patch)); if (msg) onAnnounce(msg); });
  const saveKey = async (key: string | null) => { const n = await cloakIpc.setSurplusApiKey(key); onCredentialsUpdated(n); onAnnounce(n.hasSurplusKey ? "Saved Surplus API key." : "Cleared Surplus API key."); };
  const runPermit2 = (amountMicroUsd: number | null) => void act.run("permit2", async () => {
    const tx = amountMicroUsd !== null ? await cloakIpc.surplusPermit2Approve(amountMicroUsd) : null;
    setPermit2(await cloakIpc.surplusPermit2Status());
    onAnnounce(tx ? (amountMicroUsd === 0 ? `Revoked Permit2 allowance (${tx.slice(0, 12)}…).` : `Approved ${formatMicroUsd(amountMicroUsd ?? 0)} Permit2 allowance (${tx.slice(0, 12)}…).`) : "Checked Surplus Permit2 allowance.");
  });
  const hasKey = creds?.hasSurplusKey ?? false, uncertain = state.surplusUncertainPayment ?? null;
  const canProbe = canReachCloud && (hasKey || Boolean(surplusWallet)) && !act.isBusy("probe") && !uncertain;
  const probeReportText = probeResult ? [probeResult.summary, probeResult.receipt?.requestId ? `Request: ${probeResult.receipt.requestId}` : null, probeResult.receipt?.discountPct != null ? `Discount: ${Math.round(probeResult.receipt.discountPct)}%` : null, probeResult.receipt?.paymentScheme ? `Scheme: ${probeResult.receipt.paymentScheme}` : null].filter(Boolean).join(" · ") : "";

  return (
    <SectionCard headingId="surplus-provider-heading" title="Surplus Intelligence" icon={<CloudProviderLogo id="surplus" className="h-4 w-4 shrink-0" />} className="p-5 space-y-4"
      badge={<StatusPill tone={hasKey || surplusWallet ? "green" : "neutral"}>{surplusWallet ? "Isolated Base Wallet" : hasKey ? "API Key Saved" : "Not configured"}</StatusPill>}
      subtitle="Pay per message with Base USDC or a Surplus API key across 500+ no-logging models. Uses an isolated Base wallet separate from Venice."
      actions={<button type="button" className="cloak-btn-secondary inline-flex items-center gap-1.5" disabled={!canProbe} title={!hasKey && !surplusWallet ? "Create a Surplus Base wallet or save a Surplus API key first." : uncertain ? "Clear the uncertain payment alert first." : undefined} onClick={() => void act.run("probe", async () => { setProbeResult(null); const r = await cloakIpc.probeSurplusRoute(state.chatModels.surplus || SURPLUS_DEFAULT_MODEL); setProbeResult(r); onAnnounce(r.summary); })}><Play aria-hidden="true" className="h-3.5 w-3.5" />{act.isBusy("probe") ? "Testing route…" : "Test Route ($0.05 cap)"}</button>}>
      {uncertain && (
        <UncertainPaymentBanner
          title="Surplus payment status uncertain" clearLabel="Clear alert"
          detail={`A payment up to ${formatMicroUsd(uncertain.amountMicroUsd)} did not confirm cleanly. Check your Surplus Base USDC balance before clearing so Cloak never pays twice.`}
          onClear={() => patchSettings({ clearSurplusUncertainPayment: true }, "Cleared Surplus uncertain payment guard.")}
        />
      )}

      {surplusWallet ? (
        <OperatingWalletCard
          title={<span className="inline-flex items-center gap-2"><Wallet aria-hidden="true" className="h-4 w-4 shrink-0 text-sec" />Surplus Base USDC Wallet <span className="text-[11px] font-normal text-muted">(Isolated from Venice Base wallet)</span></span>}
          address={surplusWallet.address} onShowQr={() => onShowWalletQr(surplusWallet)} onRevealKey={() => onRevealWalletKey(surplusWallet)} onAnnounce={onAnnounce}
        />
      ) : (
        <SubtlePanel className="rounded-[10px] p-3.5 flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2"><Wallet aria-hidden="true" className="h-4 w-4 shrink-0 text-sec" /><span className="text-[13px] font-medium">Surplus Base USDC Wallet</span><span className="text-[11px] text-muted">(Isolated from Venice Base wallet)</span></div>
          <button type="button" className="cloak-btn-primary" onClick={onCreateSurplusWallet}>Create Surplus Wallet</button>
        </SubtlePanel>
      )}

      <ProviderApiKeyForm id="surplus-api-key-input" hasKey={hasKey} placeholder="si_live_… (optional when paying with Base USDC)"
        label={<span className="inline-flex items-center gap-1.5 text-sec"><KeyRound aria-hidden="true" className="h-3.5 w-3.5" />Surplus API key {hasKey ? "(saved)" : ""}</span>}
        onSave={saveKey} onClear={() => saveKey(null)} />

      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <SubtlePanel className="rounded-[9px]"><ToggleRow title="Require Zero Data Retention" description="Ensures providers do not keep your prompts or replies." checked={state.surplusRequireZdr ?? true} onChange={(v) => patchSettings({ surplusRequireZdr: v }, v ? "Zero Data Retention required." : "Zero Data Retention relaxed.")} /></SubtlePanel>
        <SubtlePanel className="rounded-[9px]"><ToggleRow title="Trusted providers only" description="Prefer verified upstream partners in the Surplus marketplace." checked={state.surplusTrustedOnly ?? true} onChange={(v) => patchSettings({ surplusTrustedOnly: v })} /></SubtlePanel>
      </div>

      <Disclosure title="Spending Cap & Advanced Billing" open={showRouting} onToggle={() => { const n = !showRouting; setShowRouting(n); if (n && !providers && canReachCloud) void act.run("providers", async () => { setProviders(await cloakIpc.listSurplusProviders()); }); }}>
        <div className="space-y-3.5 pt-2">
          <FormRow label="Minimum privacy tier"><SegmentedControl ariaLabel="Surplus minimum privacy tier" value={state.surplusPrivacyLevel ?? "zero_retention"} options={PRIVACY_LEVELS} onChange={(v) => patchSettings({ surplusPrivacyLevel: v })} /></FormRow>
          <FormRow label="Route objective"><SegmentedControl ariaLabel="Surplus route objective" value={state.surplusRouteObjective ?? "price"} options={ROUTE_OBJECTIVES} onChange={(v) => patchSettings({ surplusRouteObjective: v })} /></FormRow>
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
            <InlineSaveField label="Per-turn cap (USD)" buttonLabel="Save" onSubmit={() => { const m = parseUsdToMicro(drafts.cap); if (!m || m <= 0) return act.setError("Enter a positive USD amount (e.g. 0.25)."); clearDirty("cap"); patchSettings({ surplusMaxTurnMicroUSD: m }, `Updated Surplus per-turn cap to ${formatMicroUsd(m)}.`); }}>
              <input type="text" inputMode="decimal" value={drafts.cap} onChange={(e) => setDraft({ cap: e.target.value })} className="cloak-input min-w-0 flex-1" placeholder="0.25" />
            </InlineSaveField>
            <InlineSaveField label="Min discount % (1–99)" buttonLabel="Set" onSubmit={() => {
              const r = drafts.disc.trim(), p = r === "" ? null : Number.parseInt(r, 10);
              if (p !== null && (!Number.isInteger(p) || p < 1 || p > 99)) return act.setError("Minimum discount must be 1–99% or blank.");
              clearDirty("disc"); patchSettings({ surplusMinDiscountPct: p }, "Updated Surplus minimum discount.");
            }}>
              <input type="number" min={1} max={99} value={drafts.disc} onChange={(e) => setDraft({ disc: e.target.value })} className="cloak-input min-w-0 flex-1" placeholder="Any" />
            </InlineSaveField>
            <InlineSaveField label="Pin upstream provider" buttonLabel="Set" onSubmit={() => { clearDirty("pin"); patchSettings({ surplusProviderPin: drafts.pin.trim() || null }, "Updated Surplus provider pin."); }}>
              <input type="text" maxLength={200} value={drafts.pin} onChange={(e) => setDraft({ pin: e.target.value })} list="surplus-provider-pin-options" className="cloak-input min-w-0 flex-1" placeholder="Auto" />
              <datalist id="surplus-provider-pin-options">{providers?.providers.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}</datalist>
            </InlineSaveField>
          </div>
          <SubtlePanel className="rounded-[9px] space-y-2.5">
            <ToggleRow title="Pay exact token usage" description="Off by default (standard gasless payments). Turn on to pay exact actual token usage after a one-time spending approval on Base." checked={state.surplusPreferPermit2Upto ?? false} onChange={(v) => patchSettings({ surplusPreferPermit2Upto: v })} />
            {surplusWallet && (
              <div className="flex flex-wrap items-center justify-between gap-2 pt-1 text-[12px]">
                <span className="tabular-nums text-sec">{permit2 ? `Base USDC: ${formatMicroUsd(permit2.usdcBalanceMicroUsd)} · Spending allowance: ${formatMicroUsd(permit2.allowanceMicroUsd)}` : "Check Base USDC & spending allowance"}</span>
                <div className="flex flex-wrap items-center gap-1.5">
                  <RefreshButton busy={act.isBusy("permit2")} disabled={!canReachCloud} label="Check Allowance" onClick={() => runPermit2(null)} />
                  <select aria-label="Spending allowance cap" value={permit2CapMicro} onChange={(e) => setPermit2CapMicro(Number(e.target.value))} className="cloak-input py-1 text-[12px]">
                    <option value={10_000_000}>$10</option><option value={25_000_000}>$25</option><option value={50_000_000}>$50</option><option value={100_000_000}>$100</option>
                  </select>
                  <button type="button" className="cloak-btn-secondary" disabled={act.isBusy("permit2") || !canReachCloud} onClick={() => runPermit2(permit2CapMicro)}>Approve {formatMicroUsd(permit2CapMicro)}</button>
                  <button type="button" className="cloak-btn-secondary" disabled={act.isBusy("permit2") || !canReachCloud} onClick={() => runPermit2(0)}>Revoke ($0)</button>
                </div>
              </div>
            )}
          </SubtlePanel>
        </div>
      </Disclosure>

      {probeResult && (
        <AlertBanner tone="ok" role="status" title={probeResult.summary} actions={<CopyButton value={probeReportText} label="Copy Report" ariaLabel="Copy Surplus route probe report" onAnnounce={onAnnounce} announceMsg="Copied Surplus route probe report." />}>
          {probeResult.receipt && <p className="flex flex-wrap items-center gap-2 text-[11.5px] text-sec"><span className="inline-flex min-w-0 items-center gap-1 [overflow-wrap:anywhere]"><ShieldCheck aria-hidden="true" className="h-3.5 w-3.5 shrink-0" />Request {probeResult.receipt.requestId ?? "—"}</span>{probeResult.receipt.discountPct != null && <span>· {Math.round(probeResult.receipt.discountPct)}% discount</span>}{probeResult.receipt.paymentScheme && <span>· Scheme: {probeResult.receipt.paymentScheme}</span>}</p>}
        </AlertBanner>
      )}
      <StatusNote error={act.error} />
    </SectionCard>
  );
}
