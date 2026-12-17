import { useState, type ReactNode } from "react";
import { Briefcase } from "lucide-react";
import { platformLabel } from "../lib/platform";
import { AntseedView } from "./AntseedView";
import { ArkhaiView } from "./ArkhaiView";
import { BioView } from "./BioView";
import { PearlView } from "./PearlView";
import { VisaView } from "./VisaView";
import { YukonView } from "./YukonView";
import { visaPreview, type VisaBriefDto } from "../lib/visa";
import type { AppStateSnapshot, Phase3RuntimeStatusDto, TaskmarketRichTaskSummaryDto } from "../types/cloak";
import { moveTabFocus, type LocalWorkTab } from "../lib/navigation";
import { OutsideLink } from "../components/Feedback";
import { SendToPrivateModal } from "../components/SendToPrivateModal";
import { IntegrationLogo } from "../components/ProviderLogos";
import { TaskmarketWorkbench } from "../components/TaskmarketWorkbench";
import { GrayPanel } from "../components/GrayPanel";
import { AlertBanner, SectionCard } from "../components/primitives";

const Row = ({ cls = "", children }: { cls?: string; children: ReactNode }) => <div className={`flex flex-wrap items-center justify-between gap-2 ${cls}`}>{children}</div>;
const Btn = ({ id, primary, sm, disabled, title, ariaLabel, cls = "", onClick, children }: { id?: string; primary?: boolean; sm?: boolean; disabled?: boolean; title?: string; ariaLabel?: string; cls?: string; onClick: () => void; children: ReactNode }) => (
  <button type="button" dir="auto" data-testid={id} disabled={disabled} title={title} aria-label={ariaLabel} onClick={onClick} className={`${primary ? "cloak-btn-primary" : "cloak-btn-secondary"} ${sm ? "py-1 text-[11.5px]" : ""} ${cls}`}>{children}</button>
);

export function LocalWorkView({
  state,
  phase3Status,
  requestedTab,
  setTab,
  chatAvailable,
  onOpenGeneral,
  onOpenFunds,
  onOpenApps,
  onOpenModels,
  onOpenCloud,
  onOpenLocalModels,
  onDisableOfflineSession,
  onSwitchToCloudAllowed,
  onOpenInChat,
  onStartTor,
  onAnnounce,
}: {
  state: AppStateSnapshot;
  phase3Status: Phase3RuntimeStatusDto | null;
  requestedTab?: { tab: LocalWorkTab; seq: number } | null;
  setTab: (tab: LocalWorkTab) => void;
  chatAvailable: boolean;
  onOpenGeneral: () => void;
  onOpenFunds: () => void;
  onOpenApps?: () => void;
  onOpenModels?: () => void;
  onOpenCloud?: () => void;
  onOpenLocalModels?: () => void;
  onDisableOfflineSession?: () => void;
  onSwitchToCloudAllowed?: () => void;
  onOpenInChat: (promptSeed: string, source?: "taskmarket") => void;
  onStartTor: () => void;
  onAnnounce: (msg: string) => void;
}) {
  const tab = requestedTab?.tab ?? "taskmarket";
  const [visaBrief, setVisaBrief] = useState<VisaBriefDto | null>(null);
  const [tempoPreviews, setTempoPreviews] = useState<TaskmarketRichTaskSummaryDto[]>([]);
  const [previewProject, setPreviewProject] = useState(state.activeProjectId);
  if (previewProject !== state.activeProjectId) {
    setPreviewProject(state.activeProjectId);
    setVisaBrief(null);
    setTempoPreviews([]);
  }
  const [darkbloomSendOpen, setDarkbloomSendOpen] = useState(false);

  const tabBtn = (id: LocalWorkTab, label: string) => (
    <button
      type="button"
      role="tab"
      data-testid={`cloak-tm-tab-${id}`}
      aria-selected={tab === id}
      tabIndex={tab === id ? 0 : -1}
      onClick={() => setTab(id)}
      className={
        "inline-flex items-center gap-1.5 rounded-[6px] px-3 py-1.5 text-[12.5px] font-medium cursor-pointer "
        + (tab === id
          ? "bg-cta text-cta-text shadow-[0_1px_2px_rgba(0,0,0,0.14)]"
          : "text-sec hover:bg-hover hover:text-ink")
      }
    >
      <IntegrationLogo id={id} className="h-3.5 w-3.5 shrink-0" />
      <span>{label}</span>
    </button>
  );

  return (
    <div className={`mx-auto ${tab === "taskmarket" ? "max-w-6xl" : "max-w-4xl"} space-y-4 pb-10 select-text`}>
      <Row cls="gap-3">
        <div className="min-w-0">
          <h1 className="flex items-center gap-2 text-[19px] font-semibold tracking-tight">
            <Briefcase aria-hidden="true" className="h-5 w-5 shrink-0" />
            Local Work
          </h1>
          <p dir="auto" className="text-[12.5px] text-sec">Unified local earning, supervised tasks, and local agent harness workflows.</p>
        </div>
        <div role="tablist" onKeyDown={moveTabFocus} aria-label="Local Work modules" className="flex min-w-0 max-w-full flex-wrap items-center gap-1 rounded-[8px] border border-hairline bg-subtle p-1">
          {tabBtn("darkbloom", "Darkbloom")}{tabBtn("antseed", "Antseed")}{tabBtn("taskmarket", "Taskmarket")}
          {tabBtn("arkhai", "Arkhai SCM")}
          {tabBtn("bio", "Bio & Molecule")}
          {tabBtn("yukon", "Yukon")}
          {tabBtn("pearl", "Pearl")}
          {tabBtn("visa", "Visa")}
          {tabBtn("gray", "Gray.ai")}
        </div>
      </Row>

      {tab === "antseed" && (
        <AntseedView
          state={state}
          onOpenGeneral={onOpenGeneral}
          onStartTor={onStartTor}
          onOpenFunds={onOpenFunds}
          onAnnounce={onAnnounce}
        />
      )}

      {tab === "arkhai" && (
        <ArkhaiView
          state={state}
          chatAvailable={chatAvailable}
          isVisible={tab === "arkhai"}
          openChat={onOpenInChat}
          onAnnounce={onAnnounce}
        />
      )}

      {tab === "bio" && (
        <BioView
          state={state}
          phase3Status={phase3Status}
          chatAvailable={chatAvailable}
          onOpenGeneral={onOpenGeneral}
          onStartTor={onStartTor}
          onOpenFunds={onOpenFunds}
          onOpenInChat={(draft) => onOpenInChat(draft)}
          onAnnounce={onAnnounce}
        />
      )}

      {tab === "yukon" && (
        <YukonView
          state={state} phase3Status={phase3Status} chatAvailable={chatAvailable}
          onOpenGeneral={onOpenGeneral} onStartTor={onStartTor} onOpenFunds={onOpenFunds}
          onOpenApps={onOpenApps} onOpenModels={onOpenModels} onOpenCloud={onOpenCloud}
          onOpenInChat={(draft) => onOpenInChat(draft)} onAnnounce={onAnnounce}
        />
      )}

      {tab === "pearl" && (
        <PearlView state={state} phase3Status={phase3Status} onOpenGeneral={onOpenGeneral} onStartTor={onStartTor} onAnnounce={onAnnounce} />
      )}

      {tab === "gray" && (
        <GrayPanel
          mode="work"
          state={state}
          torRunning={phase3Status?.torState === "running"}
          isVisible={tab === "gray"}
          onOpenCloud={onOpenCloud}
          onAnnounce={onAnnounce}
        />
      )}

      {tab === "visa" && (
        <VisaView
          key={state.activeProjectId}
          state={state}
          isVisible={tab === "visa"}
          chatAvailable={chatAvailable}
          tempoPreviews={tempoPreviews}
          incomingBrief={visaBrief}
          onClearIncomingBrief={() => setVisaBrief(null)}
          onOpenGeneral={onOpenGeneral}
          onOpenTaskmarket={() => setTab("taskmarket")}
          onOpenInChat={(draft) => onOpenInChat(draft)}
          onAnnounce={onAnnounce}
        />
      )}

      {tab === "darkbloom" && (
        <SectionCard title="Darkbloom Idle Earn" subtitle="Apple Silicon Mac only">
          <AlertBanner tone="info" title={`Running on ${platformLabel(state.platform)}`}><p dir="auto">Darkbloom Idle Earn runs on Apple Silicon Macs inside Regents Cloak for macOS. Switch to <strong>Taskmarket</strong> for supervised local tasks on this computer.</p></AlertBanner>
          <div className="flex flex-wrap items-center gap-3 text-[12.5px]">
            <OutsideLink href="https://darkbloom.dev" label="Learn about Darkbloom" />
            <Btn onClick={() => setDarkbloomSendOpen(true)}>Deposit into Private Funds…</Btn>
            <Btn primary onClick={() => setTab("taskmarket")}>Open Taskmarket</Btn>
          </div>
        </SectionCard>
      )}

      {tab === "taskmarket" && (
        <TaskmarketWorkbench
          onTempoPreviews={setTempoPreviews}
          onPreviewVisa={(task) => {
            setVisaBrief(visaPreview(task));
            setTab("visa");
          }}
          state={state}
          phase3Status={phase3Status}
          chatAvailable={chatAvailable}
          onOpenGeneral={onOpenGeneral}
          onOpenFunds={onOpenFunds}
          onOpenLocalModels={onOpenLocalModels}
          onDisableOfflineSession={onDisableOfflineSession}
          onSwitchToCloudAllowed={onSwitchToCloudAllowed}
          onOpenInChat={onOpenInChat}
          onStartTor={onStartTor}
          onAnnounce={onAnnounce}
        />
      )}

      <SendToPrivateModal
        open={darkbloomSendOpen}
        initialSourceKind="darkbloom"
        torRunning={phase3Status?.torState === "running"}
        securityProfile={state.offlineSessionEnforced ? "localOnly" : state.securityProfile}
        platform={state.platform}
        onClose={() => setDarkbloomSendOpen(false)}
        onStartTor={onStartTor}
        onOpenGeneral={onOpenGeneral}
        onCompleted={() => onOpenFunds()}
        onAnnounce={onAnnounce}
      />
    </div>
  );
}
