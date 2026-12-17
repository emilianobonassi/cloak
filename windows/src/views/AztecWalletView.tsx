import { useEffect, useMemo, useState } from "react";
import { ShieldCheck } from "lucide-react";
import { SegmentedControl, StatusPill } from "../components/Controls";
import { OutsideLink } from "../components/Feedback";
import { AlertBanner, CopyButton, FormRow, SectionCard, SubtlePanel } from "../components/primitives";
import { encodeQrCode } from "../lib/qrCode";
import {
  createPreviewRevolutHandoff,
  evaluateZkMoneyFundingQuote,
  normalizeZkMoneyTag,
  ZKMONEY_PROFILE,
  type AztecFiatCurrency,
  type AztecPreviewHandoffSession,
  type AztecTargetAsset,
  type AztecWireNetwork,
  type AztecZkTlsScheme,
} from "../lib/aztecZkMoney";

const SCHEME_LABELS: Record<AztecZkTlsScheme, string> = {
  peer_tee_nitro_v3: "Peer Nitro TEE v3",
  zktls_tlsnotary_v1: "TLSNotary zkTLS",
  zktls_primus_v1: "Primus zkTLS",
  zkemail_dkim_v1: "zkEmail DKIM",
};

function QrSvg({ payload }: { payload: string }) {
  const qr = useMemo(() => {
    try {
      return encodeQrCode(payload);
    } catch {
      return null;
    }
  }, [payload]);
  if (!qr) return null;
  const cells: string[] = [];
  for (let r = 0; r < qr.size; r++) {
    for (let c = 0; c < qr.size; c++) {
      if (qr.modules[r][c]) cells.push(`M${c + 2},${r + 2}h1v1h-1z`);
    }
  }
  const view = qr.size + 4;
  return (
    <svg
      role="img"
      aria-label="Regents Mobile Aztec handoff QR code"
      viewBox={`0 0 ${view} ${view}`}
      className="h-40 w-40 rounded-lg bg-white p-1.5 text-black"
    >
      <path d={cells.join("")} fill="currentColor" />
    </svg>
  );
}

export function AztecWalletView({
  isVisible = true,
  desktopFingerprint,
  onOpenEvm,
  onAnnounce,
}: {
  isVisible?: boolean;
  desktopFingerprint?: string;
  onOpenEvm: () => void;
  onAnnounce: (msg: string) => void;
}) {
  const [network, setNetwork] = useState<AztecWireNetwork>("aztec-testnet");
  const [handleInput, setHandleInput] = useState("");
  const [fundAsset, setFundAsset] = useState<"DAI" | "USDC" | "USDT">("DAI");
  const [fundAmount, setFundAmount] = useState("100");
  const [currency, setCurrency] = useState<AztecFiatCurrency>("EUR");
  const [revAmount, setRevAmount] = useState("40.00");
  const [targetAsset, setTargetAsset] = useState<AztecTargetAsset>("OXDAI");
  const [scheme, setScheme] = useState<AztecZkTlsScheme>("peer_tee_nitro_v3");
  const [revtag, setRevtag] = useState("");
  const [memoTag, setMemoTag] = useState("");
  const [handoffs, setHandoffs] = useState<AztecPreviewHandoffSession[]>([]);
  const [handoffFilter, setHandoffFilter] = useState("");
  const [handoffError, setHandoffError] = useState<string | null>(null);
  const [revisionGen, setRevisionGen] = useState(0);

  useEffect(() => {
    if (!isVisible) return;
    setRevisionGen((g) => g + 1);
  }, [isVisible, network]);

  const normalizedTag = useMemo(() => normalizeZkMoneyTag(handleInput), [handleInput]);
  const quote = useMemo(() => evaluateZkMoneyFundingQuote(fundAsset, fundAmount), [fundAsset, fundAmount]);
  const activeQr = handoffs.find((h) => h.status === "intent_ready");
  const filteredHandoffs = useMemo(() => {
    const q = handoffFilter.trim().toLowerCase();
    if (!q) return handoffs;
    return handoffs.filter(
      (h) =>
        h.expectedAmountDisplay.toLowerCase().includes(q) ||
        h.status.toLowerCase().includes(q) ||
        (h.memoTag ?? "").toLowerCase().includes(q),
    );
  }, [handoffs, handoffFilter]);

  const handleCreateHandoff = () => {
    setHandoffError(null);
    if (!desktopFingerprint) {
      setHandoffError("Revolut zkTLS handoffs are unavailable on Windows/Linux until the runtime pack ships.");
      return;
    }
    const sid = crypto.randomUUID().toLowerCase();
    const res = createPreviewRevolutHandoff({
      sessionId: sid,
      network,
      fiatCurrency: currency,
      amountDecimal: revAmount,
      targetAsset,
      zkTlsScheme: scheme,
      fingerprint: desktopFingerprint,
      revolutRevtag: revtag,
      memoTag,
    });
    if (!res.ok) {
      setHandoffError(res.error);
      return;
    }
    setHandoffs((prev) => [res.session, ...prev].slice(0, 64));
    onAnnounce("Created Revolut zkTLS mobile handoff QR");
  };

  return (
    <div className="space-y-5" data-revision-gen={revisionGen}>
      <SectionCard
        title="Aztec Private & zk.money (Preview)"
        subtitle="Tor-routed zk.money quotes, Oxide PCR0 pin, and Revolut zkTLS mobile handoff."
        className="p-5 space-y-3"
        actions={
          <div className="flex flex-wrap items-center gap-2">
            <StatusPill tone="amber">Mainnet Locked</StatusPill>
            <SegmentedControl<AztecWireNetwork>
              ariaLabel="Aztec preview network"
              value={network}
              onChange={setNetwork}
              options={[
                { value: "aztec-testnet", label: "Testnet Alpha" },
                { value: "aztec-sandbox", label: "Local Sandbox" },
              ]}
            />
          </div>
        }
      >
        <AlertBanner tone="info" title="Preview Network & Custody Scope">
          Aztec Mainnet remains locked until independent audit completes. Windows &amp; Linux preview provides zk.money
          handle checks, DAI/USDC/USDT quotes, and Regents Mobile Revolut zkTLS handoffs.
        </AlertBanner>
      </SectionCard>

      <SectionCard
        title="Revolut -> Private Aztec (Unavailable on Windows/Linux)"
        subtitle="Preview stub requires macOS desktop companion and the Aztec runtime pack."
        className="p-5 space-y-4"
      >
        <AlertBanner tone="info" title="Runtime Pack Pending">
          Local QR creation is disabled on Windows &amp; Linux while the companion backend returns{" "}
          <code>501 aztec_pack_pending</code>. Use macOS dev preview once the runtime pack is installed.
        </AlertBanner>
        {handoffError && <AlertBanner tone="warn" title="Handoff Validation">{handoffError}</AlertBanner>}
        <div className="grid gap-3 sm:grid-cols-2">
          <FormRow label="Fiat Currency">
            <SegmentedControl<AztecFiatCurrency>
              ariaLabel="Fiat currency"
              value={currency}
              onChange={setCurrency}
              options={[
                { value: "EUR", label: "EUR" },
                { value: "GBP", label: "GBP" },
                { value: "USD", label: "USD" },
              ]}
            />
          </FormRow>
          <FormRow label="Target Asset">
            <SegmentedControl<AztecTargetAsset>
              ariaLabel="Target asset"
              value={targetAsset}
              onChange={setTargetAsset}
              options={[
                { value: "OXDAI", label: "OXDAI" },
                { value: "DAI", label: "DAI" },
                { value: "USDC", label: "USDC" },
              ]}
            />
          </FormRow>
          <FormRow label={`Fiat Amount (${currency})`}>
            <input
              type="text"
              value={revAmount}
              onChange={(e) => setRevAmount(e.target.value)}
              placeholder="40.00"
              className="cloak-input w-full tabular-nums"
            />
          </FormRow>
          <FormRow label="zkTLS Verifier">
            <select
              value={scheme}
              onChange={(e) => setScheme(e.target.value as AztecZkTlsScheme)}
              className="cloak-input w-full"
            >
              {(Object.keys(SCHEME_LABELS) as AztecZkTlsScheme[]).map((k) => (
                <option key={k} value={k}>{SCHEME_LABELS[k]}</option>
              ))}
            </select>
          </FormRow>
          <FormRow label="Maker @revtag (Optional)">
            <input
              type="text"
              value={revtag}
              onChange={(e) => setRevtag(e.target.value)}
              placeholder="Leave blank to choose on mobile"
              className="cloak-input font-mono-cloak w-full"
            />
          </FormRow>
          <FormRow label="Label (Optional)">
            <input
              type="text"
              value={memoTag}
              onChange={(e) => setMemoTag(e.target.value)}
              placeholder="Private top-up"
              className="cloak-input w-full"
            />
          </FormRow>
        </div>
        <div className="flex flex-wrap gap-2">
          <button
            type="button"
            className="cloak-btn-primary opacity-60 cursor-not-allowed"
            disabled
            title="Disabled until the Windows/Linux Aztec runtime pack ships"
            onClick={handleCreateHandoff}
          >
            Create Mobile Handoff QR (macOS Dev Only)
          </button>
        </div>

        {activeQr && (
          <SubtlePanel className="flex flex-wrap items-center gap-4 p-4">
            <QrSvg payload={activeQr.qrUrl} />
            <div className="min-w-0 flex-1 space-y-2">
              <p className="text-[13px] font-medium text-ink">
                Scan in Regents Mobile ({activeQr.expectedAmountDisplay} -&gt; {activeQr.targetAsset})
              </p>
              <p className="text-[12px] text-sec">
                QR holds only session ID, network, and desktop fingerprint — zero bank cookies, IBANs, or amounts.
              </p>
              <div className="flex flex-wrap items-center gap-2">
                <CopyButton value={activeQr.qrUrl} label="Copy Handoff Link" />
              </div>
            </div>
          </SubtlePanel>
        )}

        {handoffs.length > 0 && (
          <div className="space-y-2">
            {handoffs.length > 5 && (
              <input
                type="search"
                value={handoffFilter}
                onChange={(e) => setHandoffFilter(e.target.value)}
                placeholder="Filter handoffs by currency, status, or label…"
                className="cloak-input w-full"
              />
            )}
            <div className="max-h-72 overflow-y-auto space-y-2 pr-1">
              {filteredHandoffs.map((h) => (
                <SubtlePanel key={h.sessionId} className="flex flex-wrap items-center justify-between gap-2 p-3">
                  <div className="min-w-0">
                    <p className="text-[13px] font-medium text-ink tabular-nums">
                      {h.expectedAmountDisplay} -&gt; {h.targetAsset}
                    </p>
                    <p className="text-[12px] text-sec">
                      {SCHEME_LABELS[h.zkTlsScheme]} · {h.network} · rev {h.revision}
                      {h.memoTag ? ` · ${h.memoTag}` : ""}
                    </p>
                  </div>
                  <div className="flex flex-wrap items-center gap-2">
                    <StatusPill tone={h.status === "rejected" ? "neutral" : "blue"}>{h.status}</StatusPill>
                    {h.status !== "rejected" && (
                      <button
                        type="button"
                        className="cloak-btn-secondary text-xs"
                        onClick={() =>
                          setHandoffs((prev) =>
                            prev.map((item) =>
                              item.sessionId === h.sessionId
                                ? { ...item, status: "rejected", revision: item.revision + 1 }
                                : item,
                            ),
                          )
                        }
                      >
                        Cancel
                      </button>
                    )}
                  </div>
                </SubtlePanel>
              ))}
            </div>
          </div>
        )}
      </SectionCard>

      <SectionCard
        title="zk.money Handles & Private DAI Funding"
        subtitle={`Profile ${ZKMONEY_PROFILE.profileId} · Oxide DAI Portal ${ZKMONEY_PROFILE.daiPortalAddress.slice(0, 10)}…`}
        className="p-5 space-y-3"
      >
        <div className="grid gap-3 sm:grid-cols-2">
          <FormRow label="Validate zk.money Handle">
            <input
              type="text"
              value={handleInput}
              onChange={(e) => setHandleInput(e.target.value)}
              placeholder="alice.zk.money or @alice"
              className="cloak-input font-mono-cloak w-full"
            />
            {handleInput.trim() && (
              <p className={`text-[12px] ${normalizedTag ? "text-ok" : "text-err"}`}>
                {normalizedTag ? `Valid tag: ${normalizedTag}.zk.money` : "Invalid zk.money tag (1-31 chars, a-z, 0-9, hyphen)."}
              </p>
            )}
          </FormRow>
          <FormRow label="Funding Asset & Amount">
            <div className="space-y-2">
              <SegmentedControl<"DAI" | "USDC" | "USDT">
                ariaLabel="Funding asset"
                value={fundAsset}
                onChange={setFundAsset}
                options={[
                  { value: "DAI", label: "DAI" },
                  { value: "USDC", label: "USDC -> DAI" },
                  { value: "USDT", label: "USDT -> DAI" },
                ]}
              />
              <input
                type="text"
                value={fundAmount}
                onChange={(e) => setFundAmount(e.target.value)}
                className="cloak-input w-full tabular-nums"
              />
            </div>
          </FormRow>
        </div>
        {quote && !quote.withinPolicyLimit && (
          <AlertBanner tone="warn" title="Over $5,000 Policy Limit">
            Lower the deposit amount within zk.money per-operation caps ($2,500 early-launch guidance, $5,000 limit).
          </AlertBanner>
        )}
        <div className="flex flex-wrap items-center gap-2">
          <button type="button" className="cloak-btn-primary inline-flex items-center gap-1.5" onClick={onOpenEvm}>
            <ShieldCheck aria-hidden="true" className="h-3.5 w-3.5 shrink-0" />
            <span>Fund from Cloak EVM Wallet</span>
          </button>
          <OutsideLink href="https://wallet.zk.money" label="Open wallet.zk.money" />
        </div>
      </SectionCard>
    </div>
  );
}
