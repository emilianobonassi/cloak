import type { CloudPrivacyTag, EvaluatedProviderModeDto, PrivacyTagMetaDto, ProviderDefinitionDto } from "../types/cloak";
import { parsePolicySource } from "../lib/format";
import { OutsideLink } from "./Feedback";

export const PRIVACY_TAG_FALLBACK: Record<CloudPrivacyTag, PrivacyTagMetaDto> = {
  unlinkable: { id: "unlinkable", label: "Unlinkable", tooltip: "Cloak does not send a reusable account, API key, or wallet identity with each request.", lightHex: "#CC79A7", darkHex: "#E6A4D0" },
  anonNet: { id: "anonNet", label: "Anonymous Network", tooltip: "The server does not directly see your IP address because Cloak routes through Tor or an anonymous relay.", lightHex: "#E69F00", darkHex: "#F4B942" },
  e2ee: { id: "e2ee", label: "End-to-End Encrypted", tooltip: "Your message is encrypted on this device for the model server, not just over standard HTTPS.", lightHex: "#0072B2", darkHex: "#56B4E9" },
  attested: { id: "attested", label: "Verified Hardware", tooltip: "Cloak checks hardware proof locally before trusting the server's encryption key.", lightHex: "#009E73", darkHex: "#35C49A" },
  zdr: { id: "zdr", label: "No Logging", tooltip: "Configured not to keep your prompts or replies after answering, and stops if unavailable.", lightHex: "#D55E00", darkHex: "#FF7A59" },
  standard: { id: "standard", label: "Standard", tooltip: "Normal account or API access over HTTPS without extra hardware or anonymous-network protections.", lightHex: "#6B7280", darkHex: "#AAB2BF" },
};

const camelLabel = (s: string) => s.replace(/([A-Z])/g, " $1").replace(/^./, (c) => c.toUpperCase());
const RETENTION_LABELS: Record<string, string> = {
  localOnly: "Local only (nothing leaves this device)", zeroRetentionVerified: "No logging (verified)",
  zeroRetentionContract: "No logging (by policy)", safetyRetentionPossible: "No logging requested · Safety checks may retain",
};
const retentionLabel = (k: ProviderDefinitionDto["privacyMatrix"]["retentionPolicy"]["kind"]) =>
  typeof k === "object" && k && "transientWithErrorLogException" in k
    ? `Temporary (${k.transientWithErrorLogException.days}-day error-log exception)`
    : (RETENTION_LABELS[k] ?? "Provider standard / unverified");

export function ProviderPrivacyModes({ modes }: { modes: EvaluatedProviderModeDto[] }) {
  if (!modes.length) return null;
  return (
    <div className="space-y-1.5 border-t border-hairline/60 pt-2">
      <p className="text-[11px] font-semibold text-muted">Modes &amp; Protections</p>
      {modes.map((m) => (
        <div key={m.id} className="space-y-0.5">
          <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1">
            <span className={`text-[11.5px] font-medium ${m.runnable ? "text-ink" : "text-muted"}`}>{m.label}</span>
            {m.enforcedTags.map((t) => {
              const x = PRIVACY_TAG_FALLBACK[t];
              return (
                <span key={t} title={x.tooltip} className="inline-flex items-center gap-1 text-[11px] font-medium" style={{ color: x.darkHex }}>
                  <span aria-hidden="true" className="h-1.5 w-1.5 rounded-full" style={{ backgroundColor: x.darkHex }} />
                  {x.label}
                </span>
              );
            })}
            {m.upstreamTags.length > 0 && (
              <span title="Supported by the provider, not yet verified by Cloak." className="text-[10.5px] text-muted">
                Upstream: {m.upstreamTags.map((t) => PRIVACY_TAG_FALLBACK[t].label).join(", ")}
              </span>
            )}
            {m.nonPrivacyBadge && <span className="text-[10.5px] text-sec">· {m.nonPrivacyBadge}</span>}
          </div>
          {m.caveat && <p className="text-[10.5px] text-muted [overflow-wrap:anywhere]">{m.caveat}</p>}
        </div>
      ))}
    </div>
  );
}

/** Honest 6-axis Privacy Fact Matrix: never collapses independent trust axes into a single badge. */
export function PrivacyFactMatrix({ def, disclaimer, modes }: { def: ProviderDefinitionDto; disclaimer?: string | null; modes?: EvaluatedProviderModeDto[] }) {
  const m = def.privacyMatrix;
  const rows: Array<[string, string]> = [
    ["Execution location", camelLabel(m.executionLocation)], ["Account linkage", camelLabel(m.accountLinkage)],
    ["Retention policy", retentionLabel(m.retentionPolicy.kind)], ["Plaintext access", camelLabel(m.plaintextAccess)],
    ["Verification", camelLabel(m.verificationStatus)], ["Cancellation", camelLabel(def.cancellationSemantics)],
  ];
  const source = parsePolicySource(m.retentionPolicy.policySource);
  return (
    <div className="rounded-[8px] border border-hairline bg-card/60 p-3 space-y-1.5 text-[12px]">
      <div className="flex flex-wrap min-w-0 items-center justify-between gap-2"><span className="min-w-0 font-semibold [overflow-wrap:anywhere]">Privacy Facts · {def.displayName}</span><span className="shrink-0 text-[11px] text-muted">Tor: {camelLabel(def.torSupport)}</span></div>
      <dl className="grid grid-cols-1 sm:grid-cols-2 gap-x-4 gap-y-1">{rows.map(([k, v]) => <div key={k} className="flex items-baseline justify-between gap-2 border-b border-hairline/40 pb-0.5"><dt className="shrink-0 text-muted">{k}</dt><dd className="min-w-0 font-medium text-right [overflow-wrap:anywhere]">{v}</dd></div>)}</dl>
      {modes && modes.length > 0 && <ProviderPrivacyModes modes={modes} />}
      <div className="flex flex-wrap items-center gap-2 text-[11px] text-muted [overflow-wrap:anywhere]">
        <span>Policy source:</span>
        {source.url && source.host && <OutsideLink href={source.url} label={source.host} name={`Open ${def.displayName} privacy policy`} />}
        {source.note && <span className="text-sec">{source.note}</span>}
        <span>(checked {m.retentionPolicy.checkedAt})</span>
      </div>
      {disclaimer && <p className="text-[11px] text-warn font-medium [overflow-wrap:anywhere]">{disclaimer}</p>}
    </div>
  );
}
