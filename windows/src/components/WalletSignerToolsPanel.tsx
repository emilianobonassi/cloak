import { useState } from "react";
import { Copy, RefreshCw, ShieldCheck, Vault } from "lucide-react";
import { SegmentedControl, StatusPill } from "./Controls";
import { AlertBanner, SectionCard, SubtlePanel } from "./primitives";
import { ClearSignReviewModal } from "./ClearSignReviewModal";
import { errText } from "../lib/format";
import { isMainnetChainId, shortShieldedAddress } from "../lib/shieldedWallet";
import { shieldedWalletIpc } from "../lib/shieldedWalletIpc";
import type {
  ClearSignPreviewResponseDto,
  ClearSignUnsignedTxDto,
  DefiReadStateResponseDto,
  SafeStateResponseDto,
  SafeTxInputDto,
  SafeTxPreviewResponseDto,
  TransportMode,
  WalletAllowanceEntryDto,
} from "../types/shieldedWallet";

type SubSection = "allowances" | "safe" | "defi";
type DefiModuleKey = "morpho" | "stake_eth" | "cow_orders" | "ens";

interface OutcomeState {
  status: "confirmed" | "reverted" | "submitted";
  summary: string;
  txHash: string;
  viaTor: boolean;
}

type ReviewPayload =
  | { kind: "revoke"; tx: ClearSignUnsignedTxDto; preview: ClearSignPreviewResponseDto }
  | { kind: "eoa"; tx: ClearSignUnsignedTxDto; preview: ClearSignPreviewResponseDto }
  | { kind: "safe"; safeTx: SafeTxInputDto; safePreview: SafeTxPreviewResponseDto };

export function WalletSignerToolsPanel({
  activeChainId,
  transportMode,
  onlineAllowed,
  canSend,
  publicAddress,
  onCopyText,
  onAnnounce,
}: {
  activeChainId: number;
  transportMode: TransportMode;
  onlineAllowed: boolean;
  canSend: boolean;
  publicAddress: string | null;
  onCopyText: (text: string, label: string, sensitive: boolean) => void;
  onAnnounce: (msg: string) => void;
}) {
  const [section, setSection] = useState<SubSection>("allowances");
  const [allowances, setAllowances] = useState<WalletAllowanceEntryDto[]>([]);
  const [scanned, setScanned] = useState(false);
  const [busy, setBusy] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [outcome, setOutcome] = useState<OutcomeState | null>(null);
  const [review, setReview] = useState<ReviewPayload | null>(null);

  // Safe Vault state
  const [safeAddress, setSafeAddress] = useState("");
  const [safeUseMode, setSafeUseMode] = useState(false);
  const [safeState, setSafeState] = useState<SafeStateResponseDto | null>(null);

  // Local DeFi state
  const [defiMod, setDefiMod] = useState<DefiModuleKey>("stake_eth");
  const [defiAction, setDefiAction] = useState("lido_stake");
  const [defiTarget, setDefiTarget] = useState("");
  const [defiTokenA, setDefiTokenA] = useState("");
  const [defiTokenB, setDefiTokenB] = useState("");
  const [defiAmount, setDefiAmount] = useState("");
  const [defiMinOut, setDefiMinOut] = useState("");
  const [defiParts, setDefiParts] = useState("7");
  const [defiFreq, setDefiFreq] = useState("86400");
  const [defiEns, setDefiEns] = useState("");
  const [defiState, setDefiState] = useState<DefiReadStateResponseDto | null>(null);

  const canRunTor = onlineAllowed && (activeChainId === 31337 || transportMode === "tor");
  const defiBlockedReason =
    defiMod === "stake_eth" && activeChainId !== 1 && activeChainId !== 31337
      ? "Lido and Rocket Pool staking is only available on Ethereum Mainnet (Chain 1) or Local Test Chain (31337)."
      : defiMod === "cow_orders" && (!safeUseMode || !safeAddress.trim())
        ? "CoW standing orders require Gnosis Safe Vault mode (ERC-1271). Enable Safe Vault mode and enter your Safe address first."
        : null;

  async function scanAllowances() {
    setBusy("scan");
    setErr(null);
    try {
      const res = await shieldedWalletIpc.allowanceScan({ owner: publicAddress ?? undefined });
      setAllowances(res.allowances);
      setScanned(true);
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  }

  async function prepareRevoke(entry: WalletAllowanceEntryDto) {
    setBusy(`revoke:${entry.token}:${entry.spender}`);
    setErr(null);
    try {
      const built = await shieldedWalletIpc.allowanceRevokeBuild({
        chainId: activeChainId,
        token: entry.token,
        spender: entry.spender,
        from: publicAddress ?? undefined,
        simulate: canRunTor,
        populateLiveParams: canRunTor,
      });
      setReview({ kind: "revoke", tx: built.tx, preview: built.preview });
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  }

  async function inspectSafe() {
    setBusy("safe");
    setErr(null);
    try {
      setSafeState(await shieldedWalletIpc.safeState({ safeAddress: safeAddress.trim() }));
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  }

  async function readDefi() {
    setBusy("defi-read");
    setErr(null);
    try {
      const t = defiTarget.trim();
      setDefiState(
        await shieldedWalletIpc.defiReadState({
          module: defiMod,
          owner: (safeUseMode && safeAddress.trim()) || publicAddress || undefined,
          vaultAddress: defiMod === "morpho" && t.length === 42 ? t : undefined,
          morphoMarketIdHex: defiMod === "morpho" && t.length === 66 ? t : undefined,
          ensName: defiMod === "ens" && defiEns.trim() ? defiEns.trim() : undefined,
        }),
      );
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  }

  async function buildDefi() {
    setBusy("defi-build");
    setErr(null);
    try {
      const safe = safeUseMode ? safeAddress.trim() : "";
      const plan = await shieldedWalletIpc.defiBuildPlan({
        module: defiMod,
        action: defiAction,
        chainId: activeChainId,
        from: publicAddress ?? undefined,
        safeAddress: safe || undefined,
        safeNonce: safeState?.nonce ?? 0,
        resetApprovalAfter: true,
        vaultAddress: defiMod === "morpho" ? defiTarget.trim() || undefined : undefined,
        assetToken: defiMod === "morpho" ? defiTokenA.trim() || undefined : undefined,
        amountRaw: defiMod !== "cow_orders" && defiMod !== "ens" ? defiAmount.trim() : undefined,
        sellToken: defiMod === "cow_orders" ? defiTokenA.trim() || undefined : undefined,
        buyToken: defiMod === "cow_orders" ? defiTokenB.trim() || undefined : undefined,
        partSellAmountRaw: defiMod === "cow_orders" ? defiAmount.trim() : undefined,
        minPartLimitRaw: defiMod === "cow_orders" ? defiMinOut.trim() : undefined,
        numParts: defiMod === "cow_orders" ? Number(defiParts) : undefined,
        frequencySeconds: defiMod === "cow_orders" ? Number(defiFreq) : undefined,
        orderHashHex: defiMod === "cow_orders" && defiAction === "cancel_order" ? defiTarget.trim() : undefined,
        ensName: defiMod === "ens" ? defiEns.trim() : undefined,
        ensResolver: defiMod === "ens" ? defiTarget.trim() || undefined : undefined,
        ensTargetAddress: defiMod === "ens" && defiAction === "set_addr" ? defiTokenA.trim() : undefined,
        ensTextKey: defiMod === "ens" && defiAction === "set_text" ? defiTokenA.trim() : undefined,
        ensTextValue: defiMod === "ens" && defiAction === "set_text" ? defiTokenB.trim() : undefined,
        simulate: canRunTor && !safe,
        populateLiveParams: canRunTor && !safe,
      });
      if (plan.tx && plan.clearSignPreview) {
        setReview({ kind: "eoa", tx: plan.tx, preview: plan.clearSignPreview });
      } else if (plan.safeTx && plan.safePreview) {
        setReview({ kind: "safe", safeTx: plan.safeTx, safePreview: plan.safePreview });
      }
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(null);
    }
  }

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <SegmentedControl<SubSection>
          ariaLabel="Signer & DeFi tools"
          value={section}
          onChange={setSection}
          options={[
            { value: "allowances", label: "Allowances" },
            { value: "safe", label: "Safe Vault" },
            { value: "defi", label: "Local DeFi" },
          ]}
        />
        <StatusPill tone={isMainnetChainId(activeChainId) ? "amber" : "green"}>
          {isMainnetChainId(activeChainId)
            ? `Mainnet (${activeChainId}) · Opt-in per tx`
            : `Test network (${activeChainId}) · Broadcast ready`}
        </StatusPill>
      </div>

      {!canRunTor && (
        <AlertBanner tone="warn" title="Tor required for live reads & broadcasts">
          Live allowance scans, Safe state reads, simulation, and broadcasts require Tor routing (or Local test chain).
        </AlertBanner>
      )}

      {outcome && (
        <AlertBanner
          tone={outcome.status === "confirmed" ? "neutral" : outcome.status === "reverted" ? "err" : "warn"}
          title={
            outcome.status === "confirmed"
              ? "Confirmed on-chain"
              : outcome.status === "reverted"
                ? "Transaction reverted on-chain"
                : "Broadcast submitted (confirmation pending)"
          }
        >
          <div className="space-y-1.5">
            <p>
              {outcome.summary} ({outcome.viaTor ? "via Tor" : "local test chain"}).
            </p>
            <div className="flex items-center gap-2">
              <code className="font-mono-cloak text-[11.5px]">{shortShieldedAddress(outcome.txHash)}</code>
              <button
                type="button"
                className="cloak-btn-secondary inline-flex items-center gap-1 px-2 py-0.5 text-[11px]"
                onClick={() => onCopyText(outcome.txHash, "Transaction hash", false)}
              >
                <Copy aria-hidden="true" className="h-3 w-3" />
                <span>Copy hash</span>
              </button>
            </div>
          </div>
        </AlertBanner>
      )}

      {err && <AlertBanner tone="err" role="alert">{err}</AlertBanner>}

      {section === "allowances" && (
        <SectionCard
          title="Token Allowances & Clear-Signed Revoke"
          subtitle="Scan active ERC-20 spending approvals over Tor and broadcast exact zero-allowance revokes."
          icon={<ShieldCheck aria-hidden="true" className="h-4 w-4" />}
          actions={
            <button
              type="button"
              className="cloak-btn-secondary inline-flex items-center gap-1.5"
              disabled={!canRunTor || busy !== null}
              onClick={() => void scanAllowances()}
            >
              <RefreshCw aria-hidden="true" className={`h-3.5 w-3.5 ${busy === "scan" ? "animate-spin" : ""}`} />
              <span>{busy === "scan" ? "Scanning…" : "Scan Allowances"}</span>
            </button>
          }
        >
          {!allowances.length ? (
            <p className="text-[12.5px] text-sec">
              {scanned
                ? "No active ERC-20 spending approvals found for your wallet."
                : "Click Scan Allowances to inspect active CoW, Permit2, Uniswap, and Morpho approvals over Tor."}
            </p>
          ) : (
            <ul className="divide-y divide-hairline">
              {allowances.map((a) => (
                <li key={`${a.token}:${a.spender}`} className="flex flex-wrap items-center justify-between gap-2 py-2.5">
                  <div className="min-w-0">
                    <div className="flex items-center gap-2">
                      <span className="text-[13px] font-medium truncate">{a.spenderLabel}</span>
                      {a.isUnlimited && <StatusPill tone="red">Unlimited</StatusPill>}
                    </div>
                    <p className="text-[11.5px] text-sec tabular-nums">{a.allowanceFormatted}</p>
                  </div>
                  <button
                    type="button"
                    className="cloak-btn-primary text-[12px]"
                    disabled={!canRunTor || !canSend || busy !== null}
                    onClick={() => void prepareRevoke(a)}
                  >
                    Revoke Access…
                  </button>
                </li>
              ))}
            </ul>
          )}
        </SectionCard>
      )}

      {section === "safe" && (
        <SectionCard
          title="Gnosis Safe v1.4.1 Vault"
          subtitle="MultiSendCallOnly batches (zero inner delegatecall), exact-amount approvals, and per-spender Zodiac daily caps."
          icon={<Vault aria-hidden="true" className="h-4 w-4" />}
        >
          <div className="space-y-3">
            <div className="flex flex-wrap gap-2">
              <input
                type="text"
                className="cloak-input font-mono-cloak flex-1 min-w-[220px]"
                placeholder="Safe address (0x…)"
                value={safeAddress}
                onChange={(e) => setSafeAddress(e.target.value)}
              />
              <button
                type="button"
                className="cloak-btn-secondary"
                disabled={!canRunTor || !safeAddress.trim() || busy !== null}
                onClick={() => void inspectSafe()}
              >
                {busy === "safe" ? "Loading…" : "Inspect Safe"}
              </button>
            </div>
            <label className="flex items-center gap-2 text-[12.5px] cursor-pointer">
              <input
                type="checkbox"
                checked={safeUseMode}
                disabled={!safeAddress.trim()}
                onChange={(e) => setSafeUseMode(e.target.checked)}
              />
              <span>Route Local DeFi plans through this Safe (atomic MultiSendCallOnly batching)</span>
            </label>
            {safeState && (
              <SubtlePanel className="space-y-1 text-[12px]">
                <p>
                  <strong>Nonce:</strong> {safeState.nonce} · <strong>Threshold:</strong> {safeState.threshold} of{" "}
                  {safeState.owners.length}
                </p>
                {safeState.owners.map((o, i) => (
                  <p key={o} className="font-mono-cloak text-sec">
                    Owner {i + 1}: {o}
                  </p>
                ))}
              </SubtlePanel>
            )}
          </div>
        </SectionCard>
      )}

      {section === "defi" && (
        <SectionCard
          title="Native Local DeFi Modules"
          subtitle="Zero webview, zero mkcert — every action goes through ERC-7730 Clear-Signing and Ambire mutation lock."
        >
          <div className="space-y-3">
            <SegmentedControl<DefiModuleKey>
              ariaLabel="DeFi module"
              value={defiMod}
              onChange={(m) => {
                setDefiMod(m);
                setDefiState(null);
                setDefiAction(
                  m === "morpho" ? "earn_deposit" : m === "stake_eth" ? "lido_stake" : m === "cow_orders" ? "create_twap" : "set_primary_name",
                );
              }}
              options={[
                { value: "morpho", label: "Morpho" },
                { value: "stake_eth", label: "Stake ETH" },
                { value: "cow_orders", label: "CoW Orders" },
                { value: "ens", label: "ENS" },
              ]}
            />

            <div className="grid gap-2 sm:grid-cols-2">
              {defiMod === "morpho" && (
                <>
                  <select className="cloak-input" value={defiAction} onChange={(e) => setDefiAction(e.target.value)}>
                    <option value="earn_deposit">Vault Deposit (Earn)</option>
                    <option value="earn_withdraw">Vault Withdraw</option>
                  </select>
                  <input className="cloak-input font-mono-cloak" placeholder="Vault address (0x…)" value={defiTarget} onChange={(e) => setDefiTarget(e.target.value)} />
                  <input className="cloak-input font-mono-cloak" placeholder="Asset token for Safe batch (optional 0x…)" value={defiTokenA} onChange={(e) => setDefiTokenA(e.target.value)} />
                  <input className="cloak-input font-mono-cloak" placeholder="Exact amount (raw units)" value={defiAmount} onChange={(e) => setDefiAmount(e.target.value)} />
                </>
              )}
              {defiMod === "stake_eth" && (
                <>
                  <select className="cloak-input" value={defiAction} onChange={(e) => setDefiAction(e.target.value)}>
                    <option value="lido_stake">Lido Stake ETH → stETH</option>
                    <option value="lido_wrap">Lido Wrap stETH → wstETH</option>
                    <option value="lido_unwrap">Lido Unwrap wstETH → stETH</option>
                    <option value="rocketpool_stake">Rocket Pool Stake ETH → rETH</option>
                  </select>
                  <input className="cloak-input font-mono-cloak" placeholder="Exact amount (wei)" value={defiAmount} onChange={(e) => setDefiAmount(e.target.value)} />
                </>
              )}
              {defiMod === "cow_orders" && (
                <>
                  <select className="cloak-input" value={defiAction} onChange={(e) => setDefiAction(e.target.value)}>
                    <option value="create_twap">Create TWAP / Daily DCA</option>
                    <option value="cancel_order">Cancel Standing Order</option>
                  </select>
                  {defiAction === "create_twap" ? (
                    <>
                      <input className="cloak-input font-mono-cloak" placeholder="Sell token (0x…)" value={defiTokenA} onChange={(e) => setDefiTokenA(e.target.value)} />
                      <input className="cloak-input font-mono-cloak" placeholder="Buy token (0x…)" value={defiTokenB} onChange={(e) => setDefiTokenB(e.target.value)} />
                      <input className="cloak-input font-mono-cloak" placeholder="Part sell amount (raw)" value={defiAmount} onChange={(e) => setDefiAmount(e.target.value)} />
                      <input className="cloak-input font-mono-cloak" placeholder="Min buy per part (raw)" value={defiMinOut} onChange={(e) => setDefiMinOut(e.target.value)} />
                      <input className="cloak-input font-mono-cloak" placeholder="Parts (1–365)" value={defiParts} onChange={(e) => setDefiParts(e.target.value)} />
                      <input className="cloak-input font-mono-cloak" placeholder="Interval (sec)" value={defiFreq} onChange={(e) => setDefiFreq(e.target.value)} />
                    </>
                  ) : (
                    <input className="cloak-input font-mono-cloak" placeholder="Order hash (0x…)" value={defiTarget} onChange={(e) => setDefiTarget(e.target.value)} />
                  )}
                </>
              )}
              {defiMod === "ens" && (
                <>
                  <select className="cloak-input" value={defiAction} onChange={(e) => setDefiAction(e.target.value)}>
                    <option value="set_primary_name">Set Primary Reverse Name</option>
                    <option value="set_addr">Set Forward Address</option>
                    <option value="set_text">Set Text Record</option>
                  </select>
                  <input className="cloak-input" placeholder="ENS name (e.g. alice.eth)" value={defiEns} onChange={(e) => setDefiEns(e.target.value)} />
                  {defiAction !== "set_primary_name" && (
                    <input className="cloak-input font-mono-cloak" placeholder="Resolver contract (0x…)" value={defiTarget} onChange={(e) => setDefiTarget(e.target.value)} />
                  )}
                  {defiAction === "set_addr" && (
                    <input className="cloak-input font-mono-cloak" placeholder="Target address (0x…)" value={defiTokenA} onChange={(e) => setDefiTokenA(e.target.value)} />
                  )}
                  {defiAction === "set_text" && (
                    <>
                      <input className="cloak-input" placeholder="Record key (e.g. url)" value={defiTokenA} onChange={(e) => setDefiTokenA(e.target.value)} />
                      <input className="cloak-input" placeholder="Record value" value={defiTokenB} onChange={(e) => setDefiTokenB(e.target.value)} />
                    </>
                  )}
                </>
              )}
            </div>

            {defiBlockedReason && (
              <AlertBanner tone="warn" title="Module unavailable on current setup">
                {defiBlockedReason}
              </AlertBanner>
            )}

            <div className="flex flex-wrap items-center justify-between gap-2">
              <button type="button" className="cloak-btn-secondary" disabled={!canRunTor || busy !== null} onClick={() => void readDefi()}>
                {busy === "defi-read" ? "Checking…" : "Check Live State"}
              </button>
              <button type="button" className="cloak-btn-primary" disabled={busy !== null || defiBlockedReason !== null} onClick={() => void buildDefi()}>
                {busy === "defi-build" ? "Building…" : "Review Clear-Sign Plan…"}
              </button>
            </div>

            {defiState && (
              <SubtlePanel className="space-y-1 text-[12px]">
                <p className="font-medium text-ink">{defiState.summary}</p>
                {defiState.fields.map((f) => (
                  <div key={f.label} className="flex items-center justify-between gap-2">
                    <span className="text-sec">{f.label}</span>
                    <code className="font-mono-cloak truncate">{f.value}</code>
                  </div>
                ))}
              </SubtlePanel>
            )}
          </div>
        </SectionCard>
      )}

      {review && (
        <ClearSignReviewModal
          open
          chainId={review.kind === "safe" ? review.safeTx.chainId : review.tx.chainId}
          nonce={review.kind === "safe" ? review.safeTx.nonce : review.tx.nonce}
          preview={
            review.kind === "safe"
              ? {
                  decoded: review.safePreview.decoded,
                  risks: review.safePreview.risks,
                  binding: review.safePreview.binding,
                  requiresExplicitRiskAck: review.safePreview.requiresExplicitRiskAck,
                }
              : review.preview
          }
          isOffline={transportMode === "offline"}
          isSafeMode={review.kind === "safe"}
          policyNotice={review.kind === "safe" ? (review.safePreview.policyDecision?.reason ?? null) : null}
          onCopy={(t, l) => onCopyText(t, l, false)}
          onClose={() => setReview(null)}
          onConfirm={async ({ allowMainnet, riskAcknowledged }) => {
            if (review.kind === "safe") {
              const res = await shieldedWalletIpc.safeTxExecute({
                safeTx: review.safeTx,
                binding: review.safePreview.binding,
                signatures: [{ kind: "local_wallet" }],
                allowMainnet,
                riskAcknowledged,
              });
              setOutcome({ status: res.status, summary: res.actionSummary, txHash: res.txHash, viaTor: res.routedViaTor });
              onAnnounce(`Safe transaction ${res.status}`);
            } else {
              const req = {
                tx: review.tx,
                binding: review.preview.binding,
                allowMainnet,
                riskAcknowledged,
              };
              const res =
                review.kind === "revoke"
                  ? await shieldedWalletIpc.allowanceRevokeBroadcast(req)
                  : await shieldedWalletIpc.eip1559SignAndBroadcast(req);
              setOutcome({ status: res.status, summary: res.actionSummary, txHash: res.txHash, viaTor: res.routedViaTor });
              onAnnounce(`Transaction ${res.status}`);
              if (review.kind === "revoke" && res.status === "confirmed") {
                void scanAllowances();
              }
            }
          }}
        />
      )}
    </div>
  );
}
