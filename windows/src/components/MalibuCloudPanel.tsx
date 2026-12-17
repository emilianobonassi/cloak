import { useEffect, useMemo, useState } from "react";
import { CheckCircle2, Cpu, ShieldCheck } from "lucide-react";
import type {
  AppSettingsPatch,
  AppStateSnapshot,
  MalibuAgentRoutePlanDto,
  MalibuPoolSnapshotDto,
} from "../types/cloak";
import { errText, formatInt } from "../lib/format";
import { useGuardedAsync } from "../lib/hooks";
import { cloakIpc, plural } from "../lib/ipc";
import { CopySnippet, StatusPill } from "./Controls";
import { OutsideLink } from "./Feedback";
import { RefreshButton, StatusNote, SubtlePanel, ToggleRow } from "./primitives";

const MALIBU_DEFAULT_MODEL = "glm-5.3-flash-uncensored";
const MALIBU_GITHUB_KEY_URL = "https://api.malibu.tech/auth/github/start";
const MALIBU_HOST_URL = "https://malibu.tech/host";

export function MalibuCloudPanel({
  state,
  hasKey,
  torRunning,
  onStateUpdated,
  onPatchSettings,
  onAnnounce,
}: {
  state: AppStateSnapshot;
  hasKey: boolean;
  torRunning: boolean;
  onStateUpdated: (next: AppStateSnapshot) => void;
  onPatchSettings: (patch: AppSettingsPatch, msg?: string) => void;
  onAnnounce: (msg: string) => void;
}) {
  const [pool, setPool] = useState<MalibuPoolSnapshotDto | null>(null);
  const [plan, setPlan] = useState<MalibuAgentRoutePlanDto | null>(null);
  const [query, setQuery] = useState("");

  const profile = state.securityProfile;
  const offline = Boolean(state.offlineSessionEnforced);
  const torBlocked = state.firewallSnapshot.tokenTor && !torRunning;
  const canQuery = profile === "privateCloud" && !offline && !torBlocked;
  const activeModel = state.chatModels.malibu?.trim() || MALIBU_DEFAULT_MODEL;
  const isDefaultAgentRoute = state.defaultRoute === "malibu";

  const poolAct = useGuardedAsync(async (isCurrent) => {
    const snap = await cloakIpc.getMalibuPoolSnapshot();
    if (isCurrent()) setPool(snap);
  });

  const planAct = useGuardedAsync(async (isCurrent, model: string) => {
    const next = await cloakIpc.getMalibuAgentRoutePlan(model);
    if (isCurrent()) setPlan(next);
  });

  useEffect(() => {
    if (!canQuery) {
      poolAct.invalidate();
      poolAct.clearError();
      setPool(null);
      return;
    }
    void poolAct.run();
  }, [canQuery, poolAct.clearError, poolAct.invalidate, poolAct.run]);

  useEffect(() => {
    void planAct.run(activeModel);
  }, [activeModel, profile, offline, state.firewallSnapshot.tokenTor, torRunning, hasKey, planAct.run]);

  const filteredModels = useMemo(() => {
    const list = pool?.models ?? [];
    const q = query.trim().toLowerCase();
    if (!q) return list;
    return list.filter((m) => (
      m.id.toLowerCase().includes(q)
      || (m.statusId?.toLowerCase().includes(q) ?? false)
      || m.aliases.some((a) => a.toLowerCase().includes(q))
    ));
  }, [pool, query]);

  const malibuReceipts = useMemo(
    () => state.spendSnapshot.recentReceipts.filter((r) => (r.provider ?? "").toLowerCase().includes("malibu")),
    [state.spendSnapshot.recentReceipts],
  );

  const selectModelAct = useGuardedAsync(async (isCurrent, modelId: string) => {
    try {
      const next = await cloakIpc.setChatModel("malibu", modelId);
      if (!isCurrent()) return;
      onStateUpdated(next);
      onAnnounce(`Malibu default model set to ${modelId}`);
    } catch (err) {
      if (isCurrent()) onAnnounce(errText(err));
    }
  });

  const routeAgentsAct = useGuardedAsync(async (isCurrent) => {
    try {
      const withModel = await cloakIpc.setChatModel("malibu", activeModel);
      if (!isCurrent()) return;
      const next = await cloakIpc.setDefaultRoute("malibu");
      if (!isCurrent()) return;
      onStateUpdated(next ?? withModel);
      onAnnounce(`Cloak Incognito (${state.doorPort}) now routes coding agents via Malibu (${activeModel})`);
    } catch (err) {
      if (isCurrent()) onAnnounce(errText(err));
    }
  });

  const platformNote = state.platform === "macos"
    ? "Cloud Client runs on macOS, Windows, and Linux. Use Work → Malibu on Apple Silicon to host MLX compute."
    : "Cloud Client works natively on Windows and Linux. Hosting MLX compute on Malibu requires macOS on Apple Silicon.";

  return (
    <div className="space-y-3 border-t border-hairline pt-3">
      <SubtlePanel className="p-3 space-y-2 text-[12px]">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-1.5">
            <Cpu aria-hidden="true" className="h-3.5 w-3.5 text-sec" />
            <span className="font-semibold text-ink">Cloud Client vs MLX Hosting</span>
            <StatusPill tone="green">Client Ready</StatusPill>
            <StatusPill tone="neutral">MLX Host: macOS Apple Silicon</StatusPill>
          </div>
          <div className="flex flex-wrap items-center gap-1.5">
            <OutsideLink
              href={MALIBU_GITHUB_KEY_URL}
              label="Get Free Key (GitHub)"
              name="Sign in with GitHub for a Malibu API key"
            />
            <OutsideLink href={MALIBU_HOST_URL} label="malibu.tech/host" name="Open Malibu host portal" />
          </div>
        </div>
        <p className="text-sec">{platformNote}</p>
      </SubtlePanel>

      <SubtlePanel className="p-3 space-y-2.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-[12.5px] font-semibold">Live Apple Silicon Pool</span>
            {pool && (
              <StatusPill tone={pool.degraded ? "amber" : "green"}>
                {pool.degraded ? `${pool.status} (degraded)` : `${pool.pool.ready}/${pool.pool.totalProviders} ready`}
              </StatusPill>
            )}
            {pool?.rateLimitRetryAfterSecs != null && (
              <StatusPill tone="amber">429 backoff ({pool.rateLimitRetryAfterSecs}s)</StatusPill>
            )}
          </div>
          <RefreshButton
            busy={poolAct.busy}
            disabled={!canQuery}
            label="Refresh Pool"
            busyLabel="Refreshing…"
            onClick={() => void poolAct.run()}
            className="cloak-btn-secondary py-1 text-[11.5px]"
          />
        </div>

        <StatusNote error={poolAct.error} />
        {pool && pool.warnings.length > 0 && (
          <p className="text-[11.5px] text-warn">{pool.warnings.join(" · ")}</p>
        )}

        {pool ? (
          <div className="space-y-2">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap gap-3 text-[11.5px] text-sec tabular-nums">
                <span>Hosts: <strong className="text-ink">{pool.pool.ready}/{pool.pool.totalProviders}</strong></span>
                <span>Busy: <strong className="text-ink">{pool.pool.busy}</strong></span>
                <span>Models: <strong className="text-ink">{pool.models.length}</strong></span>
              </div>
              {pool.models.length > 4 && (
                <input
                  type="search"
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                  placeholder="Filter models…"
                  aria-label="Filter Malibu models"
                  className="cloak-input h-7 py-0 text-[11.5px] w-48 max-w-full"
                />
              )}
            </div>

            {filteredModels.length === 0 ? (
              <p className="text-[12px] text-muted">No models match this filter.</p>
            ) : (
              <ul className="space-y-1.5 max-h-72 overflow-y-auto pr-0.5">
                {filteredModels.map((m) => {
                  const selected = m.id === activeModel;
                  return (
                    <li
                      key={m.id}
                      className="rounded-[7px] border border-hairline bg-card px-2.5 py-2 space-y-1"
                    >
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div className="min-w-0 flex-1">
                          <div className="flex flex-wrap items-center gap-1.5">
                            <code
                              className="font-mono-cloak text-[12px] font-semibold break-all"
                              title={m.statusId ?? m.id}
                            >
                              {m.id}
                            </code>
                            {m.tools && <StatusPill tone="neutral">Tools</StatusPill>}
                            {m.reasoning && <StatusPill tone="neutral">Reasoning</StatusPill>}
                          </div>
                        </div>
                        <div className="flex items-center gap-1.5 shrink-0">
                          <StatusPill tone={m.available ? "green" : "amber"}>
                            {m.available ? `${m.slotsFree}/${m.totalSlots} slots` : "Unavailable"}
                          </StatusPill>
                          <button
                            type="button"
                            disabled={selected || selectModelAct.busy}
                            onClick={() => void selectModelAct.run(m.id)}
                            className={selected ? "cloak-btn-secondary py-0.5 text-[11px]" : "cloak-btn-primary py-0.5 text-[11px]"}
                          >
                            {selected ? "Active" : "Use"}
                          </button>
                        </div>
                      </div>
                      <div className="flex flex-wrap gap-x-3 gap-y-0.5 text-[11px] text-sec tabular-nums">
                        <span>Hosts: {m.readyProviderCount}/{m.providerCount}</span>
                        {m.maxContextTokens != null && <span>Ctx: {formatInt(m.maxContextTokens)}</span>}
                        {m.ttftP50Ms != null && <span>TTFT p50: {Math.round(m.ttftP50Ms)} ms</span>}
                        {m.decodeTokPerSP50 != null && <span>{m.decodeTokPerSP50.toFixed(1)} tok/s</span>}
                        {m.uptime24hPct != null && <span>24h uptime: {m.uptime24hPct.toFixed(1)}%</span>}
                        {m.cacheHitRatePct != null && <span>Cache hit: {m.cacheHitRatePct.toFixed(0)}%</span>}
                      </div>
                    </li>
                  );
                })}
              </ul>
            )}

            <div className="rounded-[7px] border border-hairline bg-card p-2.5 space-y-1 text-[11.5px] text-sec">
              <p><strong className="text-ink">Weights:</strong> {pool.disclosures.weightHashStatus}</p>
              <p><strong className="text-ink">Compute:</strong> {pool.disclosures.computeIntegrityStatus}</p>
              <p><strong className="text-ink">Plaintext:</strong> {pool.disclosures.plaintextBoundaryStatus}</p>
            </div>
          </div>
        ) : (
          <p className="text-[12px] text-sec">
            {canQuery
              ? (poolAct.busy
                ? "Loading live Malibu pool telemetry…"
                : "Refresh to inspect live Apple Silicon pool capacity and 24h latency stats.")
              : "Live pool telemetry is paused until Cloud allowed is active and Tor (if enabled) is running."}
          </p>
        )}
      </SubtlePanel>

      <SubtlePanel className="p-3 space-y-2.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-1.5">
            <ShieldCheck aria-hidden="true" className="h-3.5 w-3.5 text-ok" />
            <span className="text-[12.5px] font-semibold">Route Coding Agents via Malibu</span>
            {isDefaultAgentRoute && (
              <StatusPill tone="green" icon={<CheckCircle2 aria-hidden="true" className="h-3 w-3" />}>
                Active Default Route
              </StatusPill>
            )}
          </div>
          <button
            type="button"
            disabled={routeAgentsAct.busy || !canQuery || !hasKey}
            onClick={() => void routeAgentsAct.run()}
            className="cloak-btn-primary text-[11.5px]"
          >
            {routeAgentsAct.busy ? "Updating…" : isDefaultAgentRoute ? "Sync Model to Agents" : "Route Agents via Malibu"}
          </button>
        </div>
        <p className="text-[11.5px] text-sec">
          Sends coding-agent requests through Cloak Incognito (
          <code className="font-mono-cloak">127.0.0.1:{state.doorPort}</code>
          ) with Privacy Shield active so secrets are blocked before prompts reach Malibu hosts and your{" "}
          <code className="font-mono-cloak">mp_…</code> key stays in Cloak&apos;s keyring.
        </p>
        {plan && (
          <CopySnippet value={plan.envSnippet} label="Cloak Incognito Malibu agent environment" onCopied={onAnnounce} />
        )}
        <div className="flex flex-wrap items-center justify-between gap-2 text-[11.5px] text-sec border-t border-hairline pt-2">
          <span>Active model: <code className="font-mono-cloak text-ink">{activeModel}</code></span>
          <span>
            Recent Malibu receipts:{" "}
            <strong className="text-ink tabular-nums">{plural(malibuReceipts.length, "turn", "turns")}</strong>
          </span>
        </div>
      </SubtlePanel>

      <ToggleRow
        title="Send Cloak attribution headers (optional)"
        description="Off by default. Sends HTTP-Referer and X-Title to api.malibu.tech only when Cloud allowed is active."
        checked={Boolean(state.malibuAttribution)}
        disabled={profile !== "privateCloud"}
        bordered
        onChange={(malibuAttribution) => onPatchSettings(
          { malibuAttribution },
          malibuAttribution ? "Malibu attribution enabled" : "Malibu attribution disabled",
        )}
      />
    </div>
  );
}
