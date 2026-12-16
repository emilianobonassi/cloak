import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AlertTriangle, Check, Copy, FileText, FolderOpen, RefreshCw, ShieldCheck } from "lucide-react";
import { cloakIpc, pickVisaFiles } from "../lib/ipc";
import { errText, formatBytes } from "../lib/format";
import { useCopyText } from "../lib/hooks";
import type { CloakPlatform } from "../lib/platform";
import {
  VISA_AGENTS_URL,
  VISA_DOCS_URL,
  VISA_WALLET_URL,
  buildVisaAgentPrompt,
  formatOusdMicros,
  formatUnixStamp,
  isProductionVisaDirectory,
  submissionOutcomeLabel,
  validateVisaHandoffUrl,
  visaInstallCommand,
  type VisaBriefDto,
  type VisaPage,
  type VisaProposalDto,
  type VisaSnapshotDto,
  type VisaSubmissionDto,
} from "../lib/visa";
import type { AppStateSnapshot, TaskmarketRichTaskSummaryDto } from "../types/cloak";
import { Disclosure, Modal } from "../components/Controls";
import { OutsideLink } from "../components/Feedback";
import { IntegrationLogo } from "../components/ProviderLogos";
import { AlertBanner, CopyButton, SectionCard, SubtlePanel } from "../components/primitives";
import { VirtualList } from "../components/VirtualList";

const SUB_TABS: ReadonlyArray<{ id: VisaPage; label: string }> = [
  { id: "overview", label: "Overview" },
  { id: "tasks", label: "Tasks" },
  { id: "wallet", label: "Wallet" },
  { id: "activity", label: "Activity" },
];

const OS_CHOICES: ReadonlyArray<{ id: CloakPlatform; label: string }> = [
  { id: "windows", label: "WINDOWS" },
  { id: "linux", label: "LINUX" },
  { id: "macos", label: "MACOS" },
];

export function VisaView({
  state,
  isVisible,
  chatAvailable,
  tempoPreviews = [],
  incomingBrief,
  onClearIncomingBrief,
  onOpenGeneral,
  onOpenTaskmarket,
  onOpenInChat,
  onAnnounce,
}: {
  state: AppStateSnapshot;
  isVisible: boolean;
  chatAvailable: boolean;
  tempoPreviews?: TaskmarketRichTaskSummaryDto[];
  incomingBrief?: VisaBriefDto | null;
  onClearIncomingBrief?: () => void;
  onOpenGeneral: () => void;
  onOpenTaskmarket: () => void;
  onOpenInChat: (draft: string) => void;
  onAnnounce: (msg: string) => void;
}) {
  const [page, setPage] = useState<VisaPage>("overview");
  const [mine, setMine] = useState(false);
  const [data, setData] = useState<VisaSnapshotDto | null>(null);
  const [inspection, setInspection] = useState<VisaSnapshotDto["inspection"]>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [reviewClean, setReviewClean] = useState<boolean | null>(null);
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<VisaBriefDto | null>(null);
  const [activeProposalId, setActiveProposalId] = useState<string | null>(null);
  const [draftEdits, setDraftEdits] = useState<Record<string, { text: string; revision: number; task: VisaBriefDto }>>({});
  const [disclosureAck, setDisclosureAck] = useState(false);
  const [installOpen, setInstallOpen] = useState(false);
  const [fingerprintOpen, setFingerprintOpen] = useState(false);
  const [installOs, setInstallOs] = useState<CloakPlatform>(state.platform);
  const [handoff, setHandoff] = useState<{ url: string; agent: string | null; expiresAt: number } | null>(null);
  const [confirmDisconnect, setConfirmDisconnect] = useState(false);
  const [confirmSubmit, setConfirmSubmit] = useState<{ operation: string | null } | null>(null);
  const [confirmClearFiles, setConfirmClearFiles] = useState(false);

  const genRef = useRef(0);
  const { copy } = useCopyText(onAnnounce);

  const online = state.securityProfile === "privateCloud" && !state.offlineSessionEnforced;
  const termsAccepted = Boolean(state.walletTermsAccepted);
  const connected =
    online && termsAccepted && Boolean(data?.enabled) && data?.disclosure === 1 && Boolean(data?.account);

  const stopActive = useCallback(() => {
    genRef.current += 1;
    setBusy(null);
    setHandoff(null);
    setReviewClean(null);
    void cloakIpc.visaStop().catch(() => {});
  }, []);

  const runAction = useCallback(
    async (
      action: string,
      extra: Record<string, unknown> = {},
      opts?: { onSuccess?: (snap: VisaSnapshotDto) => void },
    ) => {
      genRef.current += 1;
      const gen = genRef.current;
      setBusy(action);
      setFailure(null);
      setNotice(null);
      try {
        const params: Record<string, unknown> = {
          project: state.activeProjectId ?? null,
          agent: data?.account?.agent ?? null,
          wallet: data?.account?.wallet ?? null,
          ...extra,
        };
        const snap = await cloakIpc.visaAction<VisaSnapshotDto>(action, params);
        if (gen !== genRef.current) return;
        setData(snap);
        if (snap.inspection) setInspection(snap.inspection);
        if (snap.link) {
          setHandoff({
            url: snap.link,
            agent: snap.account?.agent ?? null,
            expiresAt: Date.now() + 90_000,
          });
        }
        if (action === "review") setReviewClean(snap.reviewClean);
        if (action === "submit" || action === "check") {
          setActiveProposalId(null);
          setPage("activity");
        }
        if (action === "compose" && snap.message) {
          onOpenInChat(snap.message);
          return;
        }
        if (snap.message && action !== "compose") setNotice(snap.message);
        opts?.onSuccess?.(snap);
      } catch (err) {
        if (gen !== genRef.current) return;
        setFailure(errText(err) || "Could not update Visa records. Check Activity before continuing.");
      } finally {
        if (gen === genRef.current) setBusy(null);
      }
    },
    [state.activeProjectId, data?.account?.agent, data?.account?.wallet, onOpenInChat],
  );

  // Explicit isVisible lifecycle + posture & project isolation teardown.
  useEffect(() => {
    if (!isVisible) {
      stopActive();
      return;
    }
    void runAction("state");
    return () => {
      stopActive();
    };
  }, [isVisible, state.activeProjectId, online, termsAccepted]); // eslint-disable-line react-hooks/exhaustive-deps

  useEffect(() => {
    if (!incomingBrief) return;
    setSelected(incomingBrief);
    setPage("tasks");
    setMine(false);
    setReviewClean(null);
    onClearIncomingBrief?.();
  }, [incomingBrief, onClearIncomingBrief]);

  const localDraftTasks = useMemo(() => {
    const map = new Map<string, VisaBriefDto>();
    for (const [id, d] of Object.entries(data?.workspace.drafts ?? {})) map.set(id, d.task);
    for (const [id, e] of Object.entries(draftEdits)) map.set(id, e.task);
    return Array.from(map.values()).sort((a, b) => a.title.localeCompare(b.title) || a.id.localeCompare(b.id));
  }, [data?.workspace.drafts, draftEdits]);

  const pendingProposals = useMemo(
    () => (data?.proposals ?? []).filter((p) => p.status === "pending" || p.status === "stale"),
    [data?.proposals],
  );

  const selectedText = selected
    ? (draftEdits[selected.id]?.text ?? data?.workspace.drafts[selected.id]?.text ?? "")
    : "";
  const selectedRevision = selected
    ? (draftEdits[selected.id]?.revision ?? data?.workspace.drafts[selected.id]?.revision ?? 0)
    : 0;
  const selectedUnsaved = Boolean(selected && draftEdits[selected.id]);

  const updateSelectedText = (next: string) => {
    if (!selected) return;
    const saved = data?.workspace.drafts[selected.id];
    setReviewClean(null);
    setNotice(null);
    if (saved && saved.text === next && saved.task.id === selected.id) {
      setDraftEdits((prev) => {
        const copyMap = { ...prev };
        delete copyMap[selected.id];
        return copyMap;
      });
    } else {
      setDraftEdits((prev) => ({
        ...prev,
        [selected.id]: { text: next, revision: selectedRevision, task: selected },
      }));
    }
  };

  const priorSubmissionFor = (taskId: string): VisaSubmissionDto | undefined =>
    [...(data?.submissions ?? [])].reverse().find((s) => s.task === taskId && s.outcome !== "declined");

  const openProposalInDraft = (prop: VisaProposalDto) => {
    const match =
      data?.workspace.results.find((r) => r.task.id === prop.taskId)?.task ??
      data?.workspace.drafts[prop.taskId]?.task;
    if (!match) return;
    setSelected(match);
    setActiveProposalId(prop.id);
    setReviewClean(null);
    setPage("tasks");
  };

  const handleOpenHandoff = async () => {
    if (!handoff) return;
    const current = handoff;
    setHandoff(null);
    if (
      Date.now() > current.expiresAt ||
      !online ||
      !termsAccepted ||
      !data?.enabled ||
      current.agent !== (data.account?.agent ?? null) ||
      !validateVisaHandoffUrl(current.url, Boolean(current.agent))
    ) {
      setFailure("Could not open the Visa request. Check its status before continuing.");
      return;
    }
    try {
      await cloakIpc.openVisaUrl(current.url, Boolean(current.agent));
    } catch (err) {
      setFailure(errText(err) || "Could not open the browser.");
    }
  };

  const handleStageFiles = async () => {
    if (!selected) return;
    const paths = await pickVisaFiles();
    if (paths.length === 0) return;
    await runAction(
      "stage_paths",
      { task: selected, text: "", revision: selectedRevision, paths },
      { onSuccess: () => setNotice("Files staged and checked locally.") },
    );
  };

  const installCommand = visaInstallCommand(installOs);

  return (
    <div className="space-y-4 select-text">
      <div
        role="tablist"
        aria-label="Visa sections"
        className="flex flex-wrap items-center gap-1 rounded-[8px] border border-hairline bg-subtle p-1"
      >
        {SUB_TABS.map((t) => (
          <button
            key={t.id}
            type="button"
            role="tab"
            data-testid={`cloak-visa-subtab-${t.id}`}
            aria-selected={page === t.id}
            onClick={() => {
              setPage(t.id);
              setReviewClean(null);
            }}
            className={`inline-flex items-center gap-1.5 rounded-[6px] px-3 py-1.5 text-[12px] font-medium cursor-pointer transition-colors ${
              page === t.id
                ? "bg-cta text-cta-text shadow-[0_1px_2px_rgba(0,0,0,0.14)]"
                : "text-sec hover:bg-hover hover:text-ink"
            }`}
          >
            <span>{t.label}</span>
            {t.id === "activity" && pendingProposals.length > 0 && (
              <span className="text-[11px] font-semibold tabular-nums opacity-85">
                ({pendingProposals.length})
              </span>
            )}
          </button>
        ))}
      </div>

      {!online && (
        <AlertBanner
          tone="warn"
          title="Local records only"
          actions={
            <button type="button" className="cloak-btn-primary text-[11.5px]" onClick={onOpenGeneral}>
              Open Settings…
            </button>
          }
        >
          <p>
            Visa connects directly without Tor. Switch to <strong>Cloud allowed</strong> and turn off{" "}
            <strong>Strict Offline Session</strong> to go online.
          </p>
        </AlertBanner>
      )}

      {failure && (
        <AlertBanner
          tone="err"
          title="Visa action could not complete"
          actions={
            <button
              type="button"
              className="cloak-btn-secondary text-[11.5px]"
              disabled={busy !== null}
              onClick={() => void runAction("state")}
            >
              Reload local records
            </button>
          }
        >
          <p className="[overflow-wrap:anywhere]">{failure}</p>
        </AlertBanner>
      )}

      {notice && (
        <AlertBanner tone="info" title="Visa update">
          <p className="[overflow-wrap:anywhere]">{notice}</p>
        </AlertBanner>
      )}

      {busy && (
        <SubtlePanel className="flex flex-wrap items-center justify-between gap-2 text-[12px]">
          <span className="inline-flex items-center gap-2 text-sec">
            <RefreshCw aria-hidden="true" className="h-3.5 w-3.5 animate-spin" />
            {busy === "inspect" ? "Checking local Visa CLI installation…" : "Updating Visa…"}
          </span>
          {["connect", "refresh", "find", "include_all", "submit", "check"].includes(busy) && (
            <button
              type="button"
              className="cloak-btn-secondary py-1 text-[11.5px]"
              onClick={() => {
                const pending = busy === "submit" || busy === "check";
                stopActive();
                if (pending) {
                  setPage("activity");
                  void runAction("state");
                }
              }}
            >
              Stop
            </button>
          )}
        </SubtlePanel>
      )}

      {page === "overview" && (
        <div className="space-y-4">
          <SectionCard
            title="Visa CLI"
            icon={<IntegrationLogo id="visa" className="h-4 w-4 shrink-0" />}
            subtitle="Find screened Tempo tasks, save local drafts, and supervise free submissions. Purchases are off."
            actions={<OutsideLink href={VISA_DOCS_URL} label="Read the docs" variant="inline" />}
          >
            {data?.account && (
              <SubtlePanel className="space-y-1 text-[12px]">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="font-medium">{connected ? "Connected agent" : "Saved account · Offline"}</span>
                  <span className="text-[11px] text-sec tabular-nums">
                    {formatUnixStamp(data.account.refreshed)}
                  </span>
                </div>
                <p className="text-sec [overflow-wrap:anywhere]">
                  {data.account.name} · <span className="font-mono-cloak text-[11px]">{data.account.agent}</span>
                </p>
                <p className="text-sec [overflow-wrap:anywhere]">
                  Directory: {data.account.directory} · Tempo wallet:{" "}
                  <span className="font-mono-cloak text-[11px]">
                    {data.account.wallet || "Unverified"}
                  </span>
                </p>
              </SubtlePanel>
            )}

            {pendingProposals.length > 0 && (
              <SubtlePanel className="flex flex-wrap items-center justify-between gap-2 text-[12px]">
                <span className="text-warn font-medium">
                  {pendingProposals.length === 1
                    ? "1 agent submission proposal awaiting your review"
                    : `${pendingProposals.length.toLocaleString()} agent submission proposals awaiting your review`}
                </span>
                <button
                  type="button"
                  className="cloak-btn-secondary py-1 text-[11.5px]"
                  onClick={() => setPage("activity")}
                >
                  Review proposals
                </button>
              </SubtlePanel>
            )}

            <div className="flex flex-wrap items-center gap-2">
              <button
                type="button"
                className="cloak-btn-primary"
                onClick={() => {
                  setSelected(null);
                  setMine(false);
                  setPage("tasks");
                }}
              >
                {connected ? "Find work" : "Open tasks and drafts"}
              </button>
              <button
                type="button"
                className="cloak-btn-secondary"
                disabled={busy !== null}
                onClick={() => void runAction("inspect")}
              >
                {inspection ? "Check installation again" : "Check installation"}
              </button>
            </div>
          </SectionCard>

          <SectionCard
            title="Connection & Verification"
            subtitle="Visa verifies US personal card ownership in Visa’s browser flow. Earnings settle in OUSD on Tempo."
          >
            <p className="text-[12px] text-sec">
              Visa CLI connects directly without Tor. Enter card details and bank verification codes only in Visa.
              No deposit is required for free submissions.
            </p>
            {inspection ? (
              <SubtlePanel className="space-y-1.5 text-[12px]">
                <p className="font-medium [overflow-wrap:anywhere]">{inspection.detail}</p>
                {inspection.version && (
                  <p className="text-sec">
                    Visa CLI version: <span className="font-mono-cloak">{inspection.version}</span>
                  </p>
                )}
                {inspection.fingerprint && (
                  <Disclosure
                    title="Installation fingerprint"
                    open={fingerprintOpen}
                    onToggle={() => setFingerprintOpen((v) => !v)}
                  >
                    <p className="font-mono-cloak text-[11px] [overflow-wrap:anywhere]">
                      {inspection.fingerprint}
                    </p>
                  </Disclosure>
                )}
              </SubtlePanel>
            ) : (
              <p className="text-[12px] text-sec">
                Check Visa CLI 5.0.1 and Node.js locally. The check hashes files without executing them.
              </p>
            )}

            <Disclosure
              title="Install Visa CLI & Coding Agent MCP"
              open={installOpen}
              onToggle={() => setInstallOpen((v) => !v)}
            >
              <div className="space-y-2.5 pt-1">
                <div className="overflow-hidden rounded-[10px] border border-white/10 bg-[#1E1B32] text-white dark:bg-[#0A0B10]">
                  <div className="flex flex-wrap items-center justify-between gap-2 border-b border-white/10 bg-[#26223D] px-3 py-1.5 dark:bg-[#141520]">
                    <div className="flex items-center gap-1">
                      {OS_CHOICES.map((os) => (
                        <button
                          key={os.id}
                          type="button"
                          onClick={() => setInstallOs(os.id)}
                          className={`rounded px-2 py-0.5 text-[10.5px] font-semibold cursor-pointer ${
                            installOs === os.id
                              ? "bg-white/15 text-white"
                              : "text-white/55 hover:text-white/85"
                          }`}
                        >
                          {os.label}
                        </button>
                      ))}
                    </div>
                    <button
                      type="button"
                      onClick={() => void copy(installCommand, "Visa CLI install command")}
                      className="inline-flex items-center gap-1 rounded border border-white/15 bg-white/5 px-2 py-0.5 text-[11px] text-white hover:bg-white/10 cursor-pointer"
                    >
                      <Copy aria-hidden="true" className="h-3 w-3" />
                      Copy
                    </button>
                  </div>
                  <div className="space-y-1 p-3 font-mono-cloak text-[12px] leading-relaxed">
                    <p className="text-white/55"># 1. Install pinned @visa/cli@5.0.1 with lifecycle scripts disabled</p>
                    <p className="[overflow-wrap:anywhere]">
                      <span className="mr-1.5 text-emerald-400">$</span>
                      {installCommand}
                    </p>
                  </div>
                </div>
                <div className="flex flex-wrap items-center justify-between gap-2 text-[12px]">
                  <span className="text-sec">Using a coding agent? Stage local drafts via cloak_visa_* MCP tools.</span>
                  <CopyButton
                    value={buildVisaAgentPrompt()}
                    label="Copy agent prompt"
                    onAnnounce={onAnnounce}
                    announceMsg="Copied Visa agent prompt"
                  />
                </div>
              </div>
            </Disclosure>

            {inspection?.ready && online && (
              <div className="space-y-2 border-t border-hairline pt-3">
                {!termsAccepted ? (
                  <p className="text-[12px] text-warn">
                    Accept Cloak’s wallet terms in Settings before enabling Visa.
                  </p>
                ) : !data?.enabled || data.disclosure !== 1 ? (
                  <div className="space-y-2">
                    <p className="text-[12px] text-sec">
                      Visa receives your agent details and search terms. Marketplace submissions and OUSD transfers on
                      Tempo can be public.
                    </p>
                    <label className="flex items-start gap-2 text-[12px] cursor-pointer">
                      <input
                        type="checkbox"
                        className="mt-0.5"
                        checked={disclosureAck}
                        onChange={(e) => setDisclosureAck(e.target.checked)}
                      />
                      <span>I understand how Visa connects and handles my data.</span>
                    </label>
                    <button
                      type="button"
                      className="cloak-btn-primary"
                      disabled={!disclosureAck || busy !== null}
                      onClick={() => void runAction("enable", { disclosure: 1 })}
                    >
                      Enable Visa
                    </button>
                  </div>
                ) : !data.account ? (
                  <div className="space-y-2">
                    <p className="text-[12px] text-sec">
                      Approve Cloak in your browser. Never approve a payment to start working.
                    </p>
                    <button
                      type="button"
                      className="cloak-btn-primary"
                      disabled={busy !== null}
                      onClick={() => void runAction("connect")}
                    >
                      {data.settingUp ? "Continue setup" : "Connect Visa"}
                    </button>
                  </div>
                ) : (
                  <button
                    type="button"
                    className="cloak-btn-secondary"
                    disabled={busy !== null}
                    onClick={() => void runAction("refresh")}
                  >
                    Refresh status
                  </button>
                )}
              </div>
            )}
          </SectionCard>

          {data && (data.enabled || data.account || data.settingUp) && (
            <SectionCard title="Access" subtitle="Pause local calls or clear saved Visa session data on this device.">
              <div className="flex flex-wrap items-center gap-2">
                {data.enabled && (
                  <>
                    <OutsideLink href={VISA_AGENTS_URL} label="Manage agents in Visa" />
                    <button
                      type="button"
                      className="cloak-btn-secondary"
                      disabled={busy !== null}
                      onClick={() => {
                        setDisclosureAck(false);
                        void runAction("disable");
                      }}
                    >
                      Disable in Cloak
                    </button>
                  </>
                )}
                <button
                  type="button"
                  className="cloak-btn-secondary text-err"
                  disabled={busy !== null}
                  onClick={() => setConfirmDisconnect(true)}
                >
                  Disconnect…
                </button>
              </div>
              <p className="text-[11.5px] text-sec">
                Disable stops local calls. Pause or revoke the agent in Visa to change its permissions.
              </p>
            </SectionCard>
          )}
        </div>
      )}

      {page === "tasks" && !selected && (
        <div className="space-y-4">
          <div className="inline-flex rounded-[8px] border border-hairline bg-subtle p-1">
            <button
              type="button"
              onClick={() => setMine(false)}
              className={`rounded-[6px] px-3 py-1 text-[12px] font-medium cursor-pointer ${
                !mine ? "bg-cta text-cta-text" : "text-sec hover:text-ink"
              }`}
            >
              Earn
            </button>
            <button
              type="button"
              onClick={() => setMine(true)}
              className={`rounded-[6px] px-3 py-1 text-[12px] font-medium cursor-pointer ${
                mine ? "bg-cta text-cta-text" : "text-sec hover:text-ink"
              }`}
            >
              My work ({localDraftTasks.length})
            </button>
          </div>

          {mine ? (
            <SectionCard title="Local drafts" subtitle="Saved inside Cloak’s encrypted local Visa journal.">
              {localDraftTasks.length === 0 ? (
                <div className="space-y-2 text-[12px] text-sec">
                  <p>Choose a task in Earn or open a Tempo preview from Taskmarket to start a local draft.</p>
                  <button type="button" className="cloak-btn-secondary" onClick={onOpenTaskmarket}>
                    Open Taskmarket
                  </button>
                </div>
              ) : (
                <VirtualList
                  items={localDraftTasks}
                  itemKey={(t) => t.id}
                  rowHeight={62}
                  filterPlaceholder="Filter drafts by title or ID"
                  matchesFilter={(t, q) =>
                    t.title.toLowerCase().includes(q) || t.id.toLowerCase().includes(q)
                  }
                  emptyMatchText="No matching drafts."
                  renderItem={(task) => (
                    <button
                      type="button"
                      onClick={() => setSelected(task)}
                      className="block w-full text-left cursor-pointer hover:underline"
                    >
                      <p className="text-[13px] font-medium [overflow-wrap:anywhere]">
                        {task.title || task.id}
                      </p>
                      <p className="font-mono-cloak text-[11px] text-sec [overflow-wrap:anywhere]">
                        {task.id} · {formatOusdMicros(task.reward)}
                      </p>
                    </button>
                  )}
                />
              )}
            </SectionCard>
          ) : (
            <div className="space-y-4">
              <SectionCard title="Find screened work" subtitle="Free, zero-deposit Tempo bounties.">
                {connected ? (
                  <form
                    onSubmit={(e) => {
                      e.preventDefault();
                      if (!busy) void runAction("find", { query });
                    }}
                    className="flex flex-wrap items-center gap-2"
                  >
                    <input
                      type="search"
                      value={query}
                      maxLength={200}
                      onChange={(e) => setQuery(e.target.value)}
                      placeholder="Search screened tasks"
                      className="cloak-input min-w-0 flex-1 basis-48 text-[12.5px]"
                    />
                    <button type="submit" className="cloak-btn-primary" disabled={busy !== null}>
                      Find work
                    </button>
                  </form>
                ) : (
                  <div className="space-y-2 text-[12px] text-sec">
                    <p>
                      Visa screening requires a connected agent. Open a Tempo listing in Taskmarket to draft locally.
                    </p>
                    <button type="button" className="cloak-btn-secondary" onClick={onOpenTaskmarket}>
                      Browse Taskmarket
                    </button>
                  </div>
                )}
              </SectionCard>

              {!connected && tempoPreviews.length > 0 && (
                <SectionCard
                  title="Taskmarket previews · Tempo"
                  subtitle="Previously loaded listings. Visa screening and deadlines are unverified."
                >
                  <VirtualList
                    items={tempoPreviews}
                    itemKey={(t) => t.id}
                    rowHeight={64}
                    filterPlaceholder="Filter Tempo previews"
                    matchesFilter={(t, q) =>
                      t.title.toLowerCase().includes(q) || t.id.toLowerCase().includes(q)
                    }
                    emptyMatchText="No matching Tempo previews."
                    renderItem={(brief) => (
                      <button
                        type="button"
                        onClick={() =>
                          setSelected({
                            id: brief.id,
                            title: brief.title,
                            description: brief.descriptionPreview,
                            flagged: brief.briefSafety.flagged,
                            reward: brief.rewardMicroUsd,
                            source: null,
                            due: null,
                            reviewSeconds: brief.settlement.reviewWindowSecs ?? null,
                          })
                        }
                        className="block w-full text-left cursor-pointer hover:underline"
                      >
                        <p className="text-[13px] font-medium [overflow-wrap:anywhere]">{brief.title}</p>
                        <p className="text-[11.5px] text-sec tabular-nums">
                          {formatOusdMicros(brief.rewardMicroUsd)}
                        </p>
                      </button>
                    )}
                  />
                </SectionCard>
              )}

              {data?.workspace.searched && (
                <SectionCard
                  title={
                    data.workspace.unrestricted
                      ? "Last Visa search · All tasks"
                      : "Last Visa search · Verified workers"
                  }
                  subtitle={`${formatUnixStamp(data.workspace.searched)} · ${data.workspace.query || "All search terms"}`}
                >
                  {data.workspace.partial && (
                    <p className="text-[12px] text-warn">
                      Only part of this search was available. Search again for current results.
                    </p>
                  )}
                  {data.workspace.alternative && connected && data.workspace.query === query.trim() && (
                    <button
                      type="button"
                      className="cloak-btn-secondary"
                      disabled={busy !== null}
                      onClick={() => void runAction("include_all", { query })}
                    >
                      Include unrestricted tasks
                    </button>
                  )}
                  <VirtualList
                    items={data.workspace.results}
                    itemKey={(r) => r.task.id}
                    rowHeight={68}
                    filterPlaceholder="Filter search results"
                    matchesFilter={(r, q) =>
                      r.task.title.toLowerCase().includes(q) || r.task.id.toLowerCase().includes(q)
                    }
                    emptyText="No matching tasks in this search."
                    emptyMatchText="No matching search results."
                    renderItem={(item) => (
                      <button
                        type="button"
                        onClick={() => setSelected(item.task)}
                        className="block w-full text-left cursor-pointer hover:underline"
                      >
                        <p className="text-[13px] font-medium [overflow-wrap:anywhere]">{item.task.title}</p>
                        <p className="text-[11.5px] text-sec tabular-nums">
                          <span className="font-mono-cloak">{item.task.id}</span> ·{" "}
                          {formatOusdMicros(item.task.reward)}
                          {item.eligible ? " · Free bounty eligible" : ""}
                        </p>
                      </button>
                    )}
                  />
                </SectionCard>
              )}
            </div>
          )}
        </div>
      )}

      {page === "tasks" && selected && (() => {
        const listing = data?.workspace.results.find((r) => r.task.id === selected.id);
        const savedDraft = data?.workspace.drafts[selected.id];
        const prior = priorSubmissionFor(selected.id);
        const committed = Boolean(prior);
        const canSubmit =
          reviewClean === true &&
          connected &&
          listing?.eligible === true &&
          (!prior || prior.outcome === "waiting") &&
          !selectedUnsaved &&
          Boolean(data?.account?.wallet) &&
          isProductionVisaDirectory(data?.account?.directory ?? "") &&
          typeof selected.due === "number" &&
          selected.due * 1000 > Date.now();

        return (
          <div className="space-y-4">
            <SectionCard
              title={selected.title || selected.id}
              subtitle={`${selected.id} · Visa · OUSD on Tempo`}
              actions={
                <button
                  type="button"
                  className="cloak-btn-secondary py-1 text-[11.5px]"
                  onClick={() => {
                    setSelected(null);
                    setActiveProposalId(null);
                    setReviewClean(null);
                  }}
                >
                  All tasks
                </button>
              }
            >
              {activeProposalId && (
                <p className="text-[12px] font-medium text-warn">
                  Reviewing agent-staged proposal {activeProposalId.slice(0, 8)}… (0 OUSD limit)
                </p>
              )}
              {selected.flagged && (
                <AlertBanner tone="warn" title="Flagged brief">
                  <p>Taskmarket flagged this brief. Review it manually and keep it out of Chat.</p>
                </AlertBanner>
              )}
              <p className="whitespace-pre-wrap text-[12.5px] leading-relaxed [overflow-wrap:anywhere]">
                {selected.description || "No description provided."}
              </p>
              <div className="grid grid-cols-1 gap-2 border-t border-hairline pt-2 text-[12px] sm:grid-cols-2">
                <div>
                  <span className="text-sec">Listed reward: </span>
                  <span className="font-medium tabular-nums">{formatOusdMicros(selected.reward)}</span>
                </div>
                <div>
                  <span className="text-sec">Deposit: </span>
                  <span className="font-medium tabular-nums">{formatOusdMicros(listing?.deposit)}</span>
                </div>
                <div>
                  <span className="text-sec">Submission fee limit: </span>
                  <span className="font-medium tabular-nums">{formatOusdMicros(listing?.feeCap)}</span>
                </div>
                <div>
                  <span className="text-sec">Due: </span>
                  <span className="font-medium tabular-nums">{formatUnixStamp(selected.due)}</span>
                </div>
              </div>
              {chatAvailable && !selected.flagged && (
                <div className="border-t border-hairline pt-2">
                  <button
                    type="button"
                    className="cloak-btn-secondary text-[12px]"
                    disabled={busy !== null}
                    onClick={() =>
                      void runAction("compose", {
                        task: selected,
                        text: selectedText,
                        revision: selectedRevision,
                      })
                    }
                  >
                    Draft in Isolated Chat
                  </button>
                </div>
              )}
            </SectionCard>

            {savedDraft && savedDraft.files.length > 0 ? (
              <SectionCard title="Saved files" subtitle={`Revision ${savedDraft.revision} · ${formatUnixStamp(savedDraft.updated)}`}>
                <div className="space-y-2">
                  {savedDraft.files.map((file) => (
                    <SubtlePanel key={file.name} className="space-y-1 text-[12px]">
                      <p className="font-medium [overflow-wrap:anywhere]">
                        <FileText aria-hidden="true" className="mr-1 inline h-3.5 w-3.5 text-sec" />
                        {file.name}
                      </p>
                      <p className="text-sec tabular-nums">
                        {file.mime} · {formatBytes(file.size)}
                        {file.scrubbed ? " · Metadata removed" : ""}
                      </p>
                      {file.flagged && (
                        <p className="text-warn">
                          <AlertTriangle aria-hidden="true" className="mr-1 inline h-3.5 w-3.5" />
                          Review this file manually for sensitive information.
                        </p>
                      )}
                      <p className="font-mono-cloak text-[11px] text-sec [overflow-wrap:anywhere]">
                        {file.digest}
                      </p>
                    </SubtlePanel>
                  ))}
                </div>
                <div className="flex flex-wrap items-center gap-2 pt-1">
                  <button
                    type="button"
                    className="cloak-btn-primary"
                    disabled={busy !== null}
                    onClick={() =>
                      void runAction("review", {
                        task: selected,
                        text: "",
                        revision: savedDraft.revision,
                      })
                    }
                  >
                    Review saved files
                  </button>
                  <button
                    type="button"
                    className="cloak-btn-secondary text-err"
                    disabled={committed || busy !== null}
                    onClick={() => setConfirmClearFiles(true)}
                  >
                    Remove copies…
                  </button>
                </div>
                {reviewClean === true && canSubmit && (
                  <div className="border-t border-hairline pt-2 space-y-2">
                    <p className="text-[12px] text-ok inline-flex items-center gap-1.5">
                      <ShieldCheck aria-hidden="true" className="h-4 w-4" />
                      Checked locally. Ready for free 0 OUSD submission.
                    </p>
                    <div>
                      <button
                        type="button"
                        className="cloak-btn-primary"
                        disabled={busy !== null}
                        onClick={() => setConfirmSubmit({ operation: prior?.id ?? null })}
                      >
                        {prior ? "Continue submission…" : "Submit for free…"}
                      </button>
                    </div>
                  </div>
                )}
              </SectionCard>
            ) : (
              <SectionCard
                title="Local draft"
                subtitle={
                  savedDraft
                    ? `Saved rev ${savedDraft.revision} · ${formatUnixStamp(savedDraft.updated)}`
                    : "Saving and reviewing stay strictly local on this device."
                }
              >
                <textarea
                  rows={7}
                  value={selectedText}
                  disabled={committed || busy === "stage_paths" || busy === "submit"}
                  onChange={(e) => updateSelectedText(e.target.value)}
                  placeholder="Write your submission draft here (under 64 KB)…"
                  className="cloak-input w-full font-mono-cloak text-[12px]"
                />
                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    className="cloak-btn-primary"
                    disabled={committed || !selectedUnsaved || busy !== null}
                    onClick={() =>
                      void runAction(
                        "save",
                        { task: selected, text: selectedText, revision: selectedRevision },
                        {
                          onSuccess: () => {
                            setDraftEdits((prev) => {
                              const next = { ...prev };
                              delete next[selected.id];
                              return next;
                            });
                            setNotice("Draft saved locally.");
                          },
                        },
                      )
                    }
                  >
                    Save draft
                  </button>
                  <button
                    type="button"
                    className="cloak-btn-secondary"
                    disabled={!selectedText.trim() || busy !== null}
                    onClick={() =>
                      void runAction("review", {
                        task: selected,
                        text: selectedText,
                        revision: selectedRevision,
                      })
                    }
                  >
                    Review draft
                  </button>
                  {selectedText.length === 0 && !committed && (
                    <button
                      type="button"
                      className="cloak-btn-secondary inline-flex items-center gap-1"
                      disabled={busy !== null}
                      onClick={() => void handleStageFiles()}
                    >
                      <FolderOpen aria-hidden="true" className="h-3.5 w-3.5" />
                      Choose files…
                    </button>
                  )}
                </div>

                {reviewClean === true && (
                  <SubtlePanel className="space-y-2 text-[12px]">
                    <p className="inline-flex items-center gap-1.5 font-medium text-ok">
                      <Check aria-hidden="true" className="h-4 w-4" />
                      Local disclosure & secret review passed.
                    </p>
                    {canSubmit ? (
                      <div className="space-y-2">
                        <p className="text-sec">
                          Visa and Taskmarket will receive this exact draft. It may become public. Fee limit: 0 OUSD.
                        </p>
                        <button
                          type="button"
                          className="cloak-btn-primary"
                          disabled={busy !== null}
                          onClick={() => setConfirmSubmit({ operation: prior?.id ?? null })}
                        >
                          {prior ? "Continue submission…" : "Submit for free…"}
                        </button>
                      </div>
                    ) : (
                      <p className="text-sec">
                        Save this draft and connect a verified production Visa agent on a screened free bounty to submit.
                      </p>
                    )}
                  </SubtlePanel>
                )}
              </SectionCard>
            )}
          </div>
        );
      })()}

      {page === "wallet" && (
        <SectionCard title="Visa wallet" subtitle="OUSD on Tempo (chain 4217)">
          {data?.account ? (
            <div className="space-y-2 text-[12.5px]">
              <SubtlePanel className="space-y-1">
                <p>
                  <span className="text-sec">Last known balance: </span>
                  <span className="font-semibold tabular-nums">{formatOusdMicros(data.account.balance)}</span>
                </p>
                <p>
                  <span className="text-sec">Last known agent allowance: </span>
                  <span className="font-semibold tabular-nums">{formatOusdMicros(data.account.allowance)}</span>
                </p>
                <p className="font-mono-cloak text-[11px] text-sec [overflow-wrap:anywhere]">
                  {data.account.wallet || "Wallet unverified"}
                </p>
              </SubtlePanel>
              <p className="text-[12px] text-sec">This wallet can be shared by several Visa agents.</p>
              {connected && (
                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    className="cloak-btn-secondary"
                    disabled={busy !== null}
                    onClick={() => void runAction("refresh")}
                  >
                    Refresh
                  </button>
                  <OutsideLink href={VISA_WALLET_URL} label="Add or withdraw OUSD in Visa" />
                </div>
              )}
            </div>
          ) : (
            <div className="space-y-2 text-[12px] text-sec">
              <p>
                Visa manages OUSD on Tempo. Balance and spending allowance are unavailable without a verified connection.
              </p>
              <button type="button" className="cloak-btn-secondary" onClick={() => setPage("overview")}>
                Review setup
              </button>
            </div>
          )}
        </SectionCard>
      )}

      {page === "activity" && (
        <div className="space-y-4">
          {pendingProposals.length > 0 && (
            <SectionCard
              title="Agent Proposals"
              subtitle="Staged via cloak_visa_propose_submission under ApprovalBindingV3 (0 OUSD fee limit)."
            >
              <VirtualList
                items={pendingProposals}
                itemKey={(p) => p.id}
                rowHeight={94}
                filterPlaceholder="Filter agent proposals"
                matchesFilter={(p, q) =>
                  p.taskTitle.toLowerCase().includes(q) ||
                  p.taskId.toLowerCase().includes(q) ||
                  p.proposedBy.toLowerCase().includes(q)
                }
                renderItem={(prop) => (
                  <div className="space-y-1.5 text-[12px]">
                    <p className="font-semibold [overflow-wrap:anywhere]">{prop.taskTitle}</p>
                    <p className="[overflow-wrap:anywhere]">{prop.exactEffect}</p>
                    <p className="text-[11.5px] text-sec [overflow-wrap:anywhere]">
                      Proposed by {prop.proposedBy} · rev {prop.draftRevision} · epoch {prop.policyEpoch} · 0 OUSD max
                    </p>
                    {prop.rationale && (
                      <p className="text-[11.5px] text-sec [overflow-wrap:anywhere]">{prop.rationale}</p>
                    )}
                    <div className="flex flex-wrap items-center gap-2 pt-0.5">
                      <button
                        type="button"
                        className="cloak-btn-primary py-1 text-[11.5px]"
                        onClick={() => openProposalInDraft(prop)}
                      >
                        Review in Draft
                      </button>
                      <button
                        type="button"
                        className="cloak-btn-secondary py-1 text-[11.5px] text-err"
                        disabled={busy !== null}
                        onClick={() => void runAction("dismiss_proposal", { proposalId: prop.id })}
                      >
                        Dismiss
                      </button>
                    </div>
                  </div>
                )}
              />
            </SectionCard>
          )}

          <SectionCard title="Submissions" subtitle="Free bounty submissions tracked for this project.">
            <VirtualList
              items={data?.submissions ?? []}
              itemKey={(s) => s.id}
              rowHeight={86}
              filterPlaceholder="Filter submissions by title or task ID"
              matchesFilter={(s, q) =>
                s.title.toLowerCase().includes(q) || s.task.toLowerCase().includes(q)
              }
              emptyText="No Visa submissions recorded for this project yet."
              emptyMatchText="No matching submissions."
              renderItem={(record) => (
                <div className="space-y-1 text-[12px]">
                  <p className="font-semibold [overflow-wrap:anywhere]">{record.title}</p>
                  <p className="font-mono-cloak text-[11px] text-sec [overflow-wrap:anywhere]">{record.task}</p>
                  <p>{submissionOutcomeLabel(record.outcome)}</p>
                  <p className="text-[11px] text-sec tabular-nums">{formatUnixStamp(record.updated)}</p>
                  <div className="flex flex-wrap items-center gap-2 pt-0.5">
                    {connected && (record.outcome === "unknown" || record.outcome === "waiting") && (
                      <button
                        type="button"
                        className="cloak-btn-secondary py-1 text-[11.5px]"
                        disabled={busy !== null}
                        onClick={() => void runAction("check", { operation: record.id })}
                      >
                        Check status
                      </button>
                    )}
                    {record.outcome !== "declined" && data?.workspace.drafts[record.task] && (
                      <button
                        type="button"
                        className="cloak-btn-secondary py-1 text-[11.5px]"
                        onClick={() => {
                          setSelected(data.workspace.drafts[record.task].task);
                          setPage("tasks");
                        }}
                      >
                        Review draft
                      </button>
                    )}
                  </div>
                </div>
              )}
            />
          </SectionCard>

          <SectionCard title="Local activity" subtitle="Sealed audit events recorded on this device.">
            <VirtualList
              items={data?.activity ?? []}
              itemKey={(e, idx) => `${e.time}-${idx}`}
              rowHeight={48}
              filterPlaceholder="Filter local activity"
              matchesFilter={(e, q) => e.title.toLowerCase().includes(q)}
              emptyText="Saved drafts and Visa events for this project will appear here."
              emptyMatchText="No matching activity."
              renderItem={(event) => (
                <div className="flex flex-wrap items-center justify-between gap-2 text-[12px]">
                  <span className="[overflow-wrap:anywhere]">{event.title}</span>
                  <span className="text-[11px] text-sec tabular-nums">{formatUnixStamp(event.time)}</span>
                </div>
              )}
            />
          </SectionCard>
        </div>
      )}

      <Modal
        open={Boolean(handoff)}
        title={handoff?.agent ? "Review submission in Visa" : "Connect Cloak to Visa"}
        subtitle="Opens app.visacli.sh in your default browser."
        onClose={() => setHandoff(null)}
      >
        <div className="space-y-3 pt-2 text-[12.5px]">
          <p>Check the agent details and decline any request for payment. Return to Cloak afterward to continue.</p>
          <div className="flex flex-wrap justify-end gap-2">
            <button type="button" className="cloak-btn-secondary" onClick={() => setHandoff(null)}>
              Cancel
            </button>
            <button type="button" className="cloak-btn-primary" onClick={() => void handleOpenHandoff()}>
              Open Visa
            </button>
          </div>
        </div>
      </Modal>

      <Modal
        open={Boolean(confirmSubmit)}
        title="Publish draft with a 0 OUSD fee limit?"
        subtitle="Requires OS owner confirmation before sending."
        onClose={() => setConfirmSubmit(null)}
      >
        <div className="space-y-3 pt-2 text-[12.5px]">
          <p>
            Visa and Taskmarket will receive this exact draft. Submissions may become public. Cloak enforces a 0 OUSD
            fee ceiling and revalidates live security posture before dispatch.
          </p>
          <div className="flex flex-wrap justify-end gap-2">
            <button type="button" className="cloak-btn-secondary" onClick={() => setConfirmSubmit(null)}>
              Cancel
            </button>
            <button
              type="button"
              className="cloak-btn-primary"
              onClick={() => {
                const op = confirmSubmit?.operation ?? null;
                setConfirmSubmit(null);
                if (!selected) return;
                void runAction("submit", {
                  task: selected,
                  text: selectedText,
                  revision: selectedRevision,
                  operation: op,
                  proposalId: activeProposalId,
                  expectedPolicyEpoch: data?.policyEpoch ?? null,
                });
              }}
            >
              Approve submission
            </button>
          </div>
        </div>
      </Modal>

      <Modal
        open={confirmDisconnect}
        title="Disconnect Visa on this device?"
        subtitle="Local drafts and unresolved records remain preserved."
        onClose={() => setConfirmDisconnect(false)}
      >
        <div className="space-y-3 pt-2 text-[12.5px]">
          <p>Disconnecting won’t revoke access in Visa or cancel a pending action.</p>
          <div className="flex flex-wrap justify-end gap-2">
            <button type="button" className="cloak-btn-secondary" onClick={() => setConfirmDisconnect(false)}>
              Cancel
            </button>
            <button
              type="button"
              className="cloak-btn-primary"
              onClick={() => {
                setConfirmDisconnect(false);
                setDisclosureAck(false);
                void runAction("disconnect");
              }}
            >
              Disconnect
            </button>
          </div>
        </div>
      </Modal>

      <Modal
        open={confirmClearFiles}
        title="Remove saved file copies from this draft?"
        onClose={() => setConfirmClearFiles(false)}
      >
        <div className="space-y-3 pt-2 text-[12.5px]">
          <p>This removes the staged copies from the local draft. Your original files stay untouched.</p>
          <div className="flex flex-wrap justify-end gap-2">
            <button type="button" className="cloak-btn-secondary" onClick={() => setConfirmClearFiles(false)}>
              Cancel
            </button>
            <button
              type="button"
              className="cloak-btn-primary"
              onClick={() => {
                setConfirmClearFiles(false);
                if (!selected) return;
                void runAction("clear_files", {
                  task: selected,
                  text: "",
                  revision: selectedRevision,
                });
              }}
            >
              Remove copies
            </button>
          </div>
        </div>
      </Modal>
    </div>
  );
}
