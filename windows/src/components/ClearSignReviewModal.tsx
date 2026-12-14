import { useState } from "react";
import { AlertTriangle, CheckCircle2, Copy, ShieldCheck, XCircle } from "lucide-react";
import { Disclosure, Modal } from "./Controls";
import { AlertBanner, ConfirmActionBar, SubtlePanel } from "./primitives";
import {
  HARDWARE_TX_SIGNING_DISCLOSURE,
  evaluateClearSignApprovalGate,
  isMainnetChainId,
  shortShieldedAddress,
} from "../lib/shieldedWallet";
import { errText } from "../lib/format";
import type { ClearSignPreviewResponseDto } from "../types/shieldedWallet";

export interface ClearSignReviewModalProps {
  open: boolean;
  chainId: number;
  nonce: number;
  preview: ClearSignPreviewResponseDto;
  isOffline: boolean;
  isSafeMode?: boolean;
  policyNotice?: string | null;
  mutated?: boolean;
  onCopy: (text: string, label: string) => void;
  onClose: () => void;
  onConfirm: (opts: { allowMainnet: boolean; riskAcknowledged: boolean }) => Promise<void>;
}

export function ClearSignReviewModal({
  open,
  chainId,
  nonce,
  preview,
  isOffline,
  isSafeMode = false,
  policyNotice = null,
  mutated = false,
  onCopy,
  onClose,
  onConfirm,
}: ClearSignReviewModalProps) {
  const [allowMainnet, setAllowMainnet] = useState(false);
  const [riskAck, setRiskAck] = useState(false);
  const [showDetails, setShowDetails] = useState(false);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  const disabledReason = evaluateClearSignApprovalGate({
    chainId,
    preview,
    mutated,
    isOffline,
    allowMainnet,
    riskAcknowledged: riskAck,
  });

  const destination = preview.decoded.spenderOrRecipient ?? preview.decoded.target;
  const isMainnet = isMainnetChainId(chainId);
  const needsRiskAck = preview.requiresExplicitRiskAck || preview.binding.requiresExplicitRiskAck === true;

  async function submit() {
    if (disabledReason || busy) return;
    setBusy(true);
    setErr(null);
    try {
      await onConfirm({ allowMainnet, riskAcknowledged: riskAck });
      onClose();
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Modal
      open={open}
      onClose={() => !busy && onClose()}
      title={preview.decoded.action}
      subtitle={`${preview.decoded.protocol} · Clear-Signing review`}
      maxWidth="max-w-lg"
    >
      <div className="space-y-3.5 text-[13px]">
        {mutated && (
          <AlertBanner tone="err" role="alert" title="Changed after review">
            The transaction changed after preview generation. Close and re-verify before signing.
          </AlertBanner>
        )}

        {isMainnet && (
          <div className="space-y-2">
            <AlertBanner tone="warn" title="Mainnet opt-in required">
              Local test chain and Sepolia broadcast by default. Mainnet (Chain {chainId}) spends real funds and requires explicit opt-in.
            </AlertBanner>
            <label className="flex items-start gap-2.5 text-[12.5px] cursor-pointer">
              <input
                type="checkbox"
                className="mt-0.5"
                checked={allowMainnet}
                disabled={busy || mutated}
                onChange={(e) => setAllowMainnet(e.target.checked)}
              />
              <span>Enable live mainnet broadcast on Chain {chainId}</span>
            </label>
          </div>
        )}

        <SubtlePanel className="space-y-2">
          <div className="flex items-start gap-2">
            {preview.decoded.blindCalldataWarning ? (
              <AlertTriangle aria-hidden="true" className="h-4 w-4 text-err shrink-0 mt-0.5" />
            ) : (
              <ShieldCheck aria-hidden="true" className="h-4 w-4 text-ok shrink-0 mt-0.5" />
            )}
            <p className="font-medium text-ink">{preview.decoded.summary}</p>
          </div>
          {preview.decoded.amountFormatted && (
            <div className="flex items-center justify-between text-[12px]">
              <span className="text-sec">Amount</span>
              <span className="font-semibold tabular-nums">{preview.decoded.amountFormatted}</span>
            </div>
          )}
          <div className="flex items-center justify-between gap-2 text-[12px]">
            <span className="text-sec">Target / Spender</span>
            <span className="inline-flex items-center gap-1.5 font-mono-cloak">
              <span title={destination}>{shortShieldedAddress(destination)}</span>
              <button
                type="button"
                className="cloak-btn-secondary px-1.5 py-0.5 text-[11px]"
                onClick={() => onCopy(destination, "Target address")}
              >
                <Copy aria-hidden="true" className="h-3 w-3" />
              </button>
            </span>
          </div>
          {preview.simulation && (
            <div className="flex items-center justify-between gap-2 text-[12px]">
              <span className="text-sec">Simulation</span>
              <span className={`inline-flex items-center gap-1 ${preview.simulation.status === "ok" ? "text-ok" : "text-err"}`}>
                {preview.simulation.status === "ok" ? (
                  <CheckCircle2 aria-hidden="true" className="h-3.5 w-3.5" />
                ) : (
                  <XCircle aria-hidden="true" className="h-3.5 w-3.5" />
                )}
                <span>
                  {preview.simulation.status === "ok"
                    ? preview.simulation.routedViaTor
                      ? "Checked over Tor"
                      : "Simulated on local test chain"
                    : preview.simulation.revertReason ?? "Simulation reverted"}
                </span>
              </span>
            </div>
          )}
        </SubtlePanel>

        {(preview.risks.length > 0 || Boolean(policyNotice) || needsRiskAck) && (
          <div className="space-y-2">
            {policyNotice && (
              <AlertBanner tone="warn" title="Safe policy escalation">
                {policyNotice}
              </AlertBanner>
            )}
            {preview.risks.map((flag) => (
              <AlertBanner
                key={`${flag.code}:${flag.title}`}
                tone={flag.severity === "critical" ? "err" : "warn"}
                title={flag.title}
              >
                {flag.detail}
              </AlertBanner>
            ))}
            {preview.risks.length === 0 && !policyNotice && needsRiskAck && (
              <AlertBanner tone="warn" title="Additional confirmation required">
                This transaction requires explicit confirmation before signing or broadcasting.
              </AlertBanner>
            )}
            {needsRiskAck && (
              <label className="flex items-start gap-2.5 text-[12.5px] cursor-pointer">
                <input
                  type="checkbox"
                  className="mt-0.5"
                  checked={riskAck}
                  disabled={busy || mutated}
                  onChange={(e) => setRiskAck(e.target.checked)}
                />
                <span>I understand this safety warning and still want to continue.</span>
              </label>
            )}
          </div>
        )}

        <Disclosure
          title="Technical details & review lock"
          open={showDetails}
          onToggle={() => setShowDetails((v) => !v)}
        >
          <div className="space-y-1.5 text-[11.5px] text-sec">
            <p className="font-mono-cloak">
              Chain {chainId} · Nonce {nonce} · Selector {preview.decoded.selectorHex}
            </p>
            <div className="flex items-center justify-between gap-2">
              <code className="font-mono-cloak truncate">{preview.binding.localClearSigningDigestHex}</code>
              <button
                type="button"
                className="cloak-btn-secondary px-1.5 py-0.5 text-[11px] shrink-0"
                onClick={() => onCopy(preview.binding.localClearSigningDigestHex, "Review lock digest")}
              >
                Copy
              </button>
            </div>
            {preview.decoded.subcalls?.map((sub, i) => (
              <p key={i}>
                {i + 1}. {sub.summary}
              </p>
            ))}
            <p className="pt-1 text-[11px]">{HARDWARE_TX_SIGNING_DISCLOSURE}</p>
          </div>
        </Disclosure>

        {err && <AlertBanner tone="err" role="alert">{err}</AlertBanner>}

        <ConfirmActionBar
          confirmLabel={isSafeMode ? "Execute Safe Tx" : "Sign & Broadcast"}
          busyLabel="Broadcasting…"
          busy={busy}
          disabled={disabledReason !== null}
          onCancel={onClose}
          onConfirm={() => void submit()}
        />
        {disabledReason && !busy && <p className="text-[11.5px] text-sec text-right">{disabledReason}</p>}
      </div>
    </Modal>
  );
}
