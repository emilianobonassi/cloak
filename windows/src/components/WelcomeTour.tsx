import { useEffect, useState, type ComponentType, type ReactNode } from "react";
import { Activity, Briefcase, Cable, CheckCircle2, Cloud, Compass, EyeOff, Laptop, Lock, ShieldAlert, ShieldCheck, Smartphone, Terminal, Wallet, X } from "lucide-react";
import { SECURITY_PROFILE_META, type AppStateSnapshot, type DetectedCodingTool, type DiscoveredLocalServerDto, type GgufCatalogSnapshotDto, type SecurityProfile } from "../types/cloak";
import { cloakIpc } from "../lib/ipc";
import { Modal, SegmentedControl, StatusPill } from "./Controls";
import { CopyButton } from "./primitives";

type TourDestination = "apps" | "local" | "cloud";
type TourTrack = "getStarted" | "connectApps";
type RowTuple = [Icon: ComponentType<{ className?: string; "aria-hidden"?: boolean }>, tone: string, title: string, detail: string, badge?: ReactNode, action?: ReactNode];
const TOTAL_STEPS = 3;

const CloseBtn = ({ label, onClick }: { label: string; onClick: () => void }) => (
  <button type="button" onClick={onClick} aria-label={label} className="cloak-icon-btn inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-subtle text-sec hover:text-ink cursor-pointer">
    <X aria-hidden="true" className="h-3.5 w-3.5" />
  </button>
);

const TourRow = ({ row: [Icon, tone, title, detail, badge, action] }: { row: RowTuple }) => (
  <div className="flex items-start gap-3 rounded-[10px] border border-hairline bg-subtle/60 p-3">
    <span className="mt-0.5 inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-[7px] border border-hairline bg-card"><Icon aria-hidden className={`h-4 w-4 ${tone}`} /></span>
    <div className="min-w-0 flex-1 space-y-0.5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2"><h3 className="text-[13px] font-semibold">{title}</h3>{badge}</div>
        {action}
      </div>
      <p className="text-[12px] leading-relaxed text-sec">{detail}</p>
    </div>
  </div>
);

/** Welcome sheet matching `TourView.swift`: both "Get started" and "Connect apps" open a focused 3-step guided tour. */
export function WelcomeTour({ state, tools, localServers, boundless, onSelectProfile, onOpenLocalChat, onOpenNearChat, onOpen, onOpenPhonePairing, onOpenQuickBar, onClose }: {
  state: AppStateSnapshot; tools: DetectedCodingTool[]; localServers: DiscoveredLocalServerDto[]; boundless: boolean;
  onSelectProfile: (profile: SecurityProfile) => Promise<void>; onOpenLocalChat: () => void; onOpenNearChat?: () => void; onOpen: (destination: TourDestination) => void;
  onOpenPhonePairing?: () => void; onOpenQuickBar?: () => void; onClose: () => void;
}) {
  const [track, setTrack] = useState<TourTrack | null>(null);
  const [step, setStep] = useState(0);
  const [catalog, setCatalog] = useState<GgufCatalogSnapshotDto | null>(null);
  useEffect(() => { void cloakIpc.listGgufCatalog().then(setCatalog).catch(() => {}); }, []);

  const profile = state.securityProfile;
  const installed = catalog?.models.find((m) => m.installed);
  const fits = !catalog || catalog.memoryGb == null || catalog.models.some((m) => catalog.memoryGb! >= m.needsMemoryGb);
  const ready = Boolean(installed || localServers.find((s) => s.models.length > 0));
  const nearAllowed = profile === "privateCloud";
  const detected = [...new Set([...tools.map((t) => t.name), ...localServers.map((s) => s.kind)])].slice(0, 5);
  const toolNames = tools.slice(0, 4).map((t) => t.name).join(" · ");
  const providers = `${boundless ? "Boundless, " : ""}NEAR Private Cloud, Venice, Surplus, and Anon Inference`;
  const caption = !fits ? (nearAllowed ? "This PC can't run a local model, so Cloak starts with NEAR Private Cloud." : "This PC can't run a local model.") : null;
  const offlineDetail = !fits ? (nearAllowed ? "This PC can't fit a local model, so finishing starts Chat with NEAR Private Cloud." : "This PC can't fit a local model.") : "Start by choosing recent AI models to download. These run privately on this PC and never need an internet connection.";

  const finish = (active: TourTrack) => {
    if (active === "getStarted") {
      if (fits) onOpenLocalChat();
      else if (nearAllowed && onOpenNearChat) onOpenNearChat();
      else onOpen("cloud");
    } else {
      onOpen("apps");
    }
  };

  if (track === null) {
    return (
      <Modal open id="welcome-tour" hideHeader maxWidth="max-w-[440px]" bodyClassName="p-6" onClose={onClose}>
        <div className="space-y-5">
          <div className="flex items-start justify-between gap-2">
            <div className="w-6 shrink-0" />
            <div className="text-center space-y-1"><h2 className="text-[20px] font-semibold tracking-tight">Welcome</h2><p className="text-[13px] text-sec">Private AI that runs on this PC.</p></div>
            <CloseBtn label="Close welcome" onClick={onClose} />
          </div>
          {detected.length > 0 && <p className="flex items-center justify-center gap-1.5 text-[12px] text-sec"><CheckCircle2 aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-ok" /><span className="truncate">Detected: {detected.join(" · ")}</span></p>}
          <div className="space-y-2.5">
            <button type="button" data-autofocus onClick={() => { setTrack("getStarted"); setStep(0); }} className="cloak-btn-primary w-full py-2.5 text-[13.5px]">Get started</button>
            <button type="button" onClick={() => { setTrack("connectApps"); setStep(0); }} className="cloak-btn-secondary w-full py-2.5 text-[13.5px]">Connect apps</button>
            {onOpenPhonePairing && <button type="button" onClick={onOpenPhonePairing} className="cloak-btn-secondary w-full inline-flex items-center justify-center gap-2 py-2.5 text-[13.5px]"><Smartphone aria-hidden="true" className="h-4 w-4" />Pair Phone</button>}
          </div>
          {caption && <p className="text-center text-[12px] text-sec">{caption}</p>}
        </div>
      </Modal>
    );
  }

  const profilePicker = (
    <div className="space-y-2 rounded-[10px] border border-hairline bg-subtle p-3">
      <p className="text-[12px] font-semibold text-sec">Allowed connections</p>
      <SegmentedControl<SecurityProfile> ariaLabel="Allowed connections" value={profile} onChange={(next) => void onSelectProfile(next)} options={[{ value: "localOnly", label: "Local PC only" }, { value: "anonCloud", label: "Anonymous Cloud only" }, { value: "privateCloud", label: "Cloud allowed" }]} />
      <p className="text-[11.5px] text-sec">{SECURITY_PROFILE_META[profile].summary}</p>
    </div>
  );
  const steps: Record<TourTrack, Array<[string, string, RowTuple[], ReactNode?]>> = {
    getStarted: [
      ["Offline Local AI", "Open-weight models run right on this PC at $0 — no account or internet required.", [
        [Laptop, "text-ok", "Best Local Models", offlineDetail, !fits ? <StatusPill tone="amber">Cloud fallback</StatusPill> : ready ? <StatusPill tone="green">Ready offline</StatusPill> : undefined],
        [ShieldCheck, "text-info", "Local Library & Voice", "Search local folders and PDFs or record offline voice notes inside Local."],
        [Lock, "text-sec", "Zero Unintended Traffic", "Your files and prompts stay on this PC unless you choose a cloud model."],
      ]],
      ["Cloud AI & Connection Rules", "Choose when Cloak is allowed to reach Private Cloud or API-key providers.", [
        [Cloud, "text-info", "Private & Anonymous Cloud", `Use encrypted cloud servers, anonymous passes over Tor, or no-logging providers (${providers}).`],
        [ShieldAlert, "text-warn", "Personal Details Masking", "Cloak blocks leaked secrets and masks personal details locally before any cloud prompt is sent."],
      ], profilePicker],
      ["Quick Access, Funds & Work", "Everything else in Cloak stays one click or shortcut away.", [
        [Compass, "text-info", "Quick Bar & Command Wheel", state.quickBarShortcut ? `Open Quick Bar with ${state.quickBarShortcut} or Command Wheel with Alt+Shift+Space.` : "Ask Cloak from the system tray or open Command Wheel with Alt+Shift+Space.", undefined, onOpenQuickBar && <button type="button" onClick={onOpenQuickBar} className="cloak-btn-secondary py-0.5 px-2 text-[11px] shrink-0">Try Quick Bar</button>],
        [Briefcase, "text-ok", "Private Funds & Work", "Hold private balances in Private, and earn while idle in Work (Darkbloom & Taskmarket)."],
        [Cable, "text-sec", "Protect Coding Apps Later", "Open Apps anytime to route Claude Code, Codex, OpenCode, or Cursor through Cloak."],
      ]],
    ],
    connectApps: [
      ["Local Proxy", "Point your coding apps at Cloak on this PC — zero cloud middleman.", [
        [Cable, "text-info", "Local Proxy", "Your coding apps talk to Cloak on this PC first. Cloak checks every request before forwarding.", undefined, <CopyButton value={`http://127.0.0.1:${state.doorPort}/v1`} label="Copy Local URL" size="sm" />],
        [Terminal, "text-ok", toolNames ? "Detected on This PC" : "Works With Your Coding Tools", toolNames ? `${toolNames} — plus any OpenAI or Anthropic-compatible app.` : "Supports Claude Code, Codex, OpenCode, Cursor, Goose, Grok Build, and any OpenAI/Anthropic-compatible app."],
        [Laptop, "text-sec", "Local ($0) or Cloud Routing", "Route connected apps to your local models for free, or forward to Private Cloud with Tor and safety rules."],
      ]],
      ["Secrets, Personal Details & Spend Caps", "Three local checks inspect every app request before anything leaves this PC.", [
        [ShieldAlert, "text-warn", "Personal Details Masking", "Replaces personal details with placeholders before cloud upload and restores them locally in replies, while blocking API keys and secret files before they leave. Easy to toggle off anytime."],
        [EyeOff, "text-info", "Instant Pause", "Masks sensitive details locally. Click Pause apps in the tray anytime to pause all connected app traffic immediately."],
        [Wallet, "text-ok", "Daily Spend Caps", "Set a hard local USD spend limit per day so connected apps can never run up an unexpected bill."],
      ]],
      ["Connect & Inspect Live Traffic", "Connect your tools in Connected Apps and test safety protection in seconds.", [
        [Terminal, "text-info", "1. Connect Your Coding App", "Pick your app inside Connected Apps for one-click setup or copy the setup snippet."],
        [ShieldCheck, "text-ok", "2. Run the Fake-Key Safety Test", "Trigger the built-in fake-key test to confirm Cloak blocks secrets locally before your first real run."],
        [Activity, "text-sec", "3. Watch Live Traffic & Receipts", "Inspect every request, blocked secret, masked detail, and spend receipt live in the Activity tab."],
      ]],
    ],
  };
  const [title, sub, rows, lead] = steps[track][step];

  return (
    <Modal open id="welcome-tour" hideHeader maxWidth="max-w-[520px]" bodyClassName="flex min-h-0 flex-1 flex-col p-0" onClose={onClose}>
      <div className="flex items-start justify-between gap-3 border-b border-hairline px-6 py-4">
        <div className="space-y-1">
          <p className="text-[11px] font-semibold uppercase tracking-wide text-info">{track === "getStarted" ? "Get Started" : "Connect Apps"} · {step + 1} of {TOTAL_STEPS}</p>
          <h2 className="text-[18px] font-semibold tracking-tight">{title}</h2>
          <p className="text-[12.5px] text-sec">{sub}</p>
        </div>
        <CloseBtn label="Close tour" onClick={onClose} />
      </div>
      <div className="min-h-[250px] flex-1 overflow-y-auto px-6 py-4 space-y-2.5">
        {lead}
        {rows.map((row) => <TourRow key={row[2]} row={row} />)}
      </div>
      <div className="flex items-center justify-between gap-3 border-t border-hairline px-5 py-3.5 shrink-0">
        <button type="button" onClick={() => (step > 0 ? setStep(step - 1) : setTrack(null))} className="cloak-btn-secondary">Back</button>
        <div className="flex items-center gap-0.5">
          {Array.from({ length: TOTAL_STEPS }, (_, i) => (
            <button key={i} type="button" aria-label={`Step ${i + 1} of ${TOTAL_STEPS}`} aria-current={i === step ? "step" : undefined} onClick={() => setStep(i)} className="inline-flex h-6 w-6 items-center justify-center rounded-full cursor-pointer hover:bg-hover">
              <span aria-hidden="true" className={`h-[7px] w-[7px] rounded-full ${i === step ? "bg-ink" : "bg-strong"}`} />
            </button>
          ))}
        </div>
        <button type="button" data-autofocus className="cloak-btn-primary" onClick={() => (step < TOTAL_STEPS - 1 ? setStep(step + 1) : finish(track))}>
          {step < TOTAL_STEPS - 1 ? "Next" : track === "getStarted" ? "Start Chatting" : "Open Connected Apps"}
        </button>
      </div>
    </Modal>
  );
}
