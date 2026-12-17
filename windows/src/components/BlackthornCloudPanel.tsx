import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { CheckCircle2, RefreshCw, ShieldCheck, Terminal, XCircle } from "lucide-react";
import {
  formatMicroUsd,
  formatRelativeTime,
  type AppStateSnapshot,
  type BlackthornAttestationBundleDto,
  type BlackthornBridgeProbeDto,
  type BlackthornStatusSnapshotDto,
  type EvaluatedProviderModeDto,
  type ProviderCredentialsStatusDto,
} from "../types/cloak";
import { errText, formatInt, shortMiddle } from "../lib/format";
import { cloakIpc } from "../lib/ipc";
import { Disclosure } from "./Controls";
import { OutsideLink } from "./Feedback";
import { ProviderPrivacyModes } from "./PrivacyFactMatrix";
import { CloudProviderLogo } from "./ProviderLogos";
import {
  CopyButton,
  KvList,
  ProviderApiKeyForm,
  StatusNote,
  SubtlePanel,
  ToggleRow,
} from "./primitives";

interface BlackthornCloudPanelProps {
  state: AppStateSnapshot;
  creds: ProviderCredentialsStatusDto | null;
  torRunning: boolean;
  isVisible: boolean;
  modes: EvaluatedProviderModeDto[];
  onCredentialsUpdated: (next: ProviderCredentialsStatusDto) => void;
  onStateUpdated: (next: AppStateSnapshot) => void;
  onAnnounce: (msg: string) => void;
}

const PORTAL_URL = "https://www.arcium.com/blackthorn/portal";
const DOCS_URL = "https://docs.arcium.com/blackthorn";
const TRANSPARENCY_URL = "https://github.com/arcium-hq/blackthorn-transparency";
const DEFAULT_MODEL = "qwen4-35b-a3b-bllm";

const MAX_DAILY_CAP_MICRO_USD = 1_000_000_000_000; // $1,000,000.00 local cap ceiling

function parseStrictPort(raw: string): number | null {
  const trimmed = raw.trim();
  if (!/^\d+$/.test(trimmed)) return null;
  const n = Number(trimmed);
  return Number.isSafeInteger(n) && n >= 1024 && n <= 65535 ? n : null;
}

function parseStrictUsdToMicro(raw: string): number | null {
  const trimmed = raw.trim();
  if (!/^\d+(?:\.\d{1,6})?$/.test(trimmed)) return null;
  const [wholeStr, fracStr = ""] = trimmed.split(".");
  const micro = BigInt(wholeStr) * 1_000_000n + BigInt(fracStr.padEnd(6, "0"));
  if (micro < 0n || micro > BigInt(MAX_DAILY_CAP_MICRO_USD)) return null;
  return Number(micro);
}

export function BlackthornCloudPanel({
  state,
  creds,
  torRunning,
  isVisible,
  modes,
  onCredentialsUpdated,
  onStateUpdated,
  onAnnounce,
}: BlackthornCloudPanelProps) {
  const [snap, setSnap] = useState<BlackthornStatusSnapshotDto | null>(null);
  const [probe, setProbe] = useState<BlackthornBridgeProbeDto | null>(null);
  const [portDraft, setPortDraft] = useState("8000");
  const [dailyCapDraft, setDailyCapDraft] = useState("10.00");
  const [receiptQuery, setReceiptQuery] = useState("");
  const [confirmClear, setConfirmClear] = useState(false);
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const [checksOpen, setChecksOpen] = useState(false);
  const [busyOp, setBusyOp] = useState<string | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const statusGenRef = useRef(0);
  const verifyGenRef = useRef(0);
  const probeGenRef = useRef(0);
  const saveGenRef = useRef(0);
  const draftsDirtyRef = useRef(false);

  const profile = state.securityProfile;
  const offline = Boolean(state.offlineSessionEnforced);
  const networkAllowed = profile === "privateCloud" && !offline;
  const hasKey = Boolean(creds?.configuredProviders?.includes("blackthorn")) || Boolean(snap?.hasApiKey);
  const cfg = snap?.state.config;
  const att: BlackthornAttestationBundleDto | null = snap?.state.lastAttestation ?? null;
  const doorPort = snap?.doorPort ?? state.doorPort ?? 8742;
  const bridgePort = cfg?.bridgePort ?? 8000;
  const selectedModel = cfg?.selectedModelId ?? state.chatModels.blackthorn ?? DEFAULT_MODEL;
  const viaTorAtt = Boolean(cfg?.viaTorAttestation);
  const torBlocked = viaTorAtt && !torRunning;

  const invalidatePending = useCallback((clearTransient: boolean) => {
    statusGenRef.current += 1;
    verifyGenRef.current += 1;
    probeGenRef.current += 1;
    saveGenRef.current += 1;
    setBusyOp(null);
    if (clearTransient) {
      setProbe(null);
      setErrorMsg(null);
      setConfirmClear(false);
    }
  }, []);

  const loadStatus = useCallback(async (forceDraftSync = false) => {
    const gen = ++statusGenRef.current;
    try {
      const next = (await cloakIpc.blackthornAction("status", {})) as BlackthornStatusSnapshotDto;
      if (gen !== statusGenRef.current) return;
      setSnap(next);
      if (forceDraftSync || !draftsDirtyRef.current) {
        setPortDraft(String(next.state.config.bridgePort));
        setDailyCapDraft((next.state.config.dailySpendCapMicroUsd / 1_000_000).toFixed(2));
        draftsDirtyRef.current = false;
      }
    } catch (err) {
      if (gen === statusGenRef.current) setErrorMsg(errText(err));
    }
  }, []);

  useEffect(() => {
    if (!isVisible) {
      invalidatePending(true);
      return;
    }
    if (!networkAllowed) {
      invalidatePending(true);
    }
    void loadStatus();
  }, [isVisible, loadStatus, invalidatePending, profile, offline, hasKey, torRunning, networkAllowed]);

  useEffect(() => {
    return () => {
      statusGenRef.current += 1;
      verifyGenRef.current += 1;
      probeGenRef.current += 1;
      saveGenRef.current += 1;
    };
  }, []);

  const handleSaveKey = async (nextKey: string | null) => {
    const gen = ++saveGenRef.current;
    setBusyOp("key");
    setErrorMsg(null);
    try {
      const updated = await cloakIpc.setProviderApiKey("blackthorn", nextKey);
      if (gen !== saveGenRef.current) return;
      onCredentialsUpdated(updated);
      onAnnounce(nextKey ? "Saved Arcium Blackthorn API key" : "Cleared Arcium Blackthorn API key");
      await loadStatus();
    } catch (err) {
      if (gen === saveGenRef.current) setErrorMsg(errText(err));
    } finally {
      if (gen === saveGenRef.current) setBusyOp(null);
    }
  };

  const handleVerifyLive = async () => {
    const gen = ++verifyGenRef.current;
    setBusyOp("verify");
    setErrorMsg(null);
    try {
      const res = (await cloakIpc.blackthornAction("verify_live", {
        viaTor: viaTorAtt,
        includeCliVerify: true,
      })) as { attestation: BlackthornAttestationBundleDto };
      if (gen !== verifyGenRef.current) return;
      onAnnounce(res.attestation.summary);
      await loadStatus();
    } catch (err) {
      if (gen === verifyGenRef.current) setErrorMsg(errText(err));
    } finally {
      if (gen === verifyGenRef.current) setBusyOp(null);
    }
  };

  const handleProbeBridge = async () => {
    const gen = ++probeGenRef.current;
    setBusyOp("probe");
    setErrorMsg(null);
    try {
      const res = (await cloakIpc.blackthornAction("probe_bridge", {
        bridgePort,
      })) as { probe: BlackthornBridgeProbeDto };
      if (gen !== probeGenRef.current) return;
      setProbe(res.probe);
      onAnnounce(res.probe.detail);
      await loadStatus();
    } catch (err) {
      if (gen === probeGenRef.current) setErrorMsg(errText(err));
    } finally {
      if (gen === probeGenRef.current) setBusyOp(null);
    }
  };

  const handleSavePatch = async (
    patch: Record<string, unknown>,
    message: string,
    syncDrafts = false,
  ) => {
    const gen = ++saveGenRef.current;
    setBusyOp("save");
    setErrorMsg(null);
    try {
      await cloakIpc.blackthornAction("save_config", patch);
      if (gen !== saveGenRef.current) return;
      if (typeof patch.selectedModelId === "string") {
        const nextState = await cloakIpc.setChatModel("blackthorn", patch.selectedModelId);
        if (gen !== saveGenRef.current) return;
        onStateUpdated(nextState);
      }
      onAnnounce(message);
      await loadStatus(syncDrafts);
    } catch (err) {
      if (gen === saveGenRef.current) setErrorMsg(errText(err));
    } finally {
      if (gen === saveGenRef.current) setBusyOp(null);
    }
  };

  const handleSavePortAndCap = async () => {
    const parsedPort = parseStrictPort(portDraft);
    if (parsedPort === null) {
      setErrorMsg("Bridge port must be a whole number between 1024 and 65535.");
      return;
    }
    const microCap = parseStrictUsdToMicro(dailyCapDraft);
    if (microCap === null) {
      setErrorMsg("Daily cap must be 0 (unlimited) or a USD amount up to 1,000,000 (max 6 decimals).");
      return;
    }
    await handleSavePatch(
      {
        bridgePort: parsedPort,
        dailySpendCapMicroUsd: microCap,
      },
      "Saved Blackthorn bridge port and local daily spend cap",
      true,
    );
  };

  const handleClearReceipts = async () => {
    const gen = ++saveGenRef.current;
    setBusyOp("clear");
    setErrorMsg(null);
    try {
      await cloakIpc.blackthornAction("clear_receipts", {});
      if (gen !== saveGenRef.current) return;
      setConfirmClear(false);
      onAnnounce("Cleared Blackthorn receipt list (daily spend total preserved)");
      await loadStatus();
    } catch (err) {
      if (gen === saveGenRef.current) setErrorMsg(errText(err));
    } finally {
      if (gen === saveGenRef.current) setBusyOp(null);
    }
  };

  const modelOptions = useMemo(() => {
    const liveIds = snap?.state.lastBridgeModels ?? [];
    const known = snap?.knownModels ?? [];
    const out: Array<{
      id: string;
      label: string;
      detail: string;
    }> = [];
    const seen = new Set<string>();
    for (const id of liveIds) {
      if (seen.has(id)) continue;
      seen.add(id);
      const match = known.find((k) => k.id === id);
      out.push({
        id,
        label: match ? `${match.displayName} (Live)` : `${id} (Live)`,
        detail: match ? `${formatInt(match.contextTokens)} ctx · Text-only` : "Live on local bridge",
      });
    }
    for (const k of known) {
      if (seen.has(k.id)) continue;
      seen.add(k.id);
      out.push({
        id: k.id,
        label: k.displayName,
        detail: `${formatInt(k.contextTokens)} ctx · weights ${k.weightsSha256.slice(0, 10)}…`,
      });
    }
    if (!seen.has(selectedModel)) {
      out.unshift({ id: selectedModel, label: selectedModel, detail: "Selected model" });
    }
    return out;
  }, [snap, selectedModel]);

  const receipts = snap?.state.receipts ?? [];
  const filteredReceipts = useMemo(() => {
    const q = receiptQuery.trim().toLowerCase();
    if (!q) return receipts;
    return receipts.filter(
      (r) =>
        r.model.toLowerCase().includes(q)
        || (r.policySha256 ?? "").toLowerCase().includes(q)
        || r.gpuHardware.toLowerCase().includes(q),
    );
  }, [receipts, receiptQuery]);

  const isWin = state.platform === "windows";
  const installCmd =
    'v=$(curl -fsS https://bin.arcium.com/download/blackthorn/latest) && curl -fsSLo blackthorn '
    + '"https://bin.arcium.com/download/blackthorn/blackthorn_$(uname -m | sed s/arm64/aarch64/)_'
    + '$(uname -s | tr A-Z a-z | sed s/darwin/macos/)_$v" && chmod +x blackthorn';
  const serveCmd = bridgePort === 8000 ? "blackthorn serve" : `blackthorn serve --port ${bridgePort}`;
  const incogCmd = `export OPENAI_BASE_URL=http://127.0.0.1:${doorPort}/v1`;

  return (
    <section className="cloak-card p-5 space-y-4 select-text">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="flex min-w-0 flex-1 items-start gap-2.5">
          <span className="mt-0.5 inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-[8px] border border-hairline bg-subtle text-ink">
            <CloudProviderLogo id="blackthorn" />
          </span>
          <div className="min-w-0 flex-1">
            <h2 className="text-[15px] font-semibold tracking-tight break-words">
              Arcium Blackthorn
            </h2>
            <p className="text-[12px] text-muted break-words">
              GPU-only NVIDIA Confidential Computing + 3-party MPC · No CPU TEE
            </p>
          </div>
        </div>
        <div className="flex flex-wrap items-center gap-2 shrink-0 text-[12px]">
          <span className={hasKey ? "text-ok font-medium" : "text-muted"}>
            {hasKey ? "Key saved" : "No key saved"}
          </span>
          <OutsideLink href={DOCS_URL} label="Docs" name="Open Arcium Blackthorn documentation" />
          <OutsideLink href={PORTAL_URL} label="Portal" name="Open Arcium Blackthorn portal" />
        </div>
      </div>

      <p className="text-[12.5px] leading-relaxed text-sec">
        Removes the CPU enclave and cloud operator from the trust chain. Your prompts are sealed on
        this device with AES-256-GCM to NVIDIA H100/B300 GPU protected memory while 3 Arcium MPC
        parties hold SPDM channel key shares.
      </p>

      {!networkAllowed && (
        <SubtlePanel className="p-3 text-[12px] text-warn">
          {offline
            ? "Offline Session is active — Blackthorn attestation and inference requests are blocked."
            : "Arcium Blackthorn requires Allowed connections set to Cloud allowed in Settings -> General."}
        </SubtlePanel>
      )}

      <div className="space-y-2.5 border-t border-hairline pt-3.5">
        <ProviderApiKeyForm
          id="blackthorn-api-key-input"
          label="Blackthorn portal API key"
          hasKey={hasKey}
          onSave={(k) => handleSaveKey(k)}
          onClear={() => handleSaveKey(null)}
        />
        <p className="text-[11.5px] text-muted">
          Stored in your OS keyring ({isWin ? "Windows DPAPI" : "Secret Service"}). Create keys and
          top up credits in the Arcium Blackthorn portal (HTTP 402 when exhausted).
        </p>
      </div>

      <div className="space-y-3 border-t border-hairline pt-3.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="min-w-0">
            <label htmlFor="blackthorn-model-select" className="text-[12.5px] font-medium block">
              Model
            </label>
            <p className="text-[11.5px] text-sec">
              Text-only sealed models · 262,144-token context · GPU prefix caching
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <select
              id="blackthorn-model-select"
              value={selectedModel}
              disabled={!networkAllowed || busyOp !== null}
              onChange={(e) =>
                void handleSavePatch(
                  { selectedModelId: e.target.value },
                  `Selected Blackthorn model ${e.target.value}`,
                )
              }
              className="cloak-input min-w-[210px] max-w-full"
            >
              {modelOptions.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.label}
                </option>
              ))}
            </select>
            <button
              type="button"
              disabled={!networkAllowed || busyOp !== null}
              onClick={() => void handleProbeBridge()}
              className="cloak-btn-secondary inline-flex items-center gap-1.5"
            >
              <RefreshCw
                aria-hidden="true"
                className={`h-3.5 w-3.5 ${busyOp === "probe" ? "animate-spin" : ""}`}
              />
              {busyOp === "probe" ? "Checking…" : "Test Bridge"}
            </button>
          </div>
        </div>
        {probe && (
          <p className={`text-[12px] ${probe.reachable ? "text-ok" : "text-warn"}`}>
            {probe.detail}
          </p>
        )}
      </div>

      <div className="space-y-3 border-t border-hairline pt-3.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="min-w-0">
            <p className="text-[12.5px] font-medium">GPU-Only MPC &amp; CC Attestation Inspector</p>
            <p className="text-[11.5px] text-sec">
              Cross-checks live <code className="font-mono-cloak">bt-api.arcium.com/v1/attestation/policy</code>{" "}
              against pinned-HTTPS <code className="font-mono-cloak">statement.json</code> and the 3-party
              Ed25519 roster. Run <code className="font-mono-cloak">blackthorn verify</code> for full
              11-step cryptographic checks.
            </p>
          </div>
          <div className="flex items-center gap-2">
            <OutsideLink
              href={TRANSPARENCY_URL}
              label="Transparency Repo"
              name="Open Arcium Blackthorn transparency repository"
            />
            <button
              type="button"
              disabled={!networkAllowed || torBlocked || busyOp !== null}
              onClick={() => void handleVerifyLive()}
              className="cloak-btn-primary inline-flex items-center gap-1.5"
            >
              <ShieldCheck aria-hidden="true" className="h-3.5 w-3.5" />
              {busyOp === "verify" ? "Checking…" : "Check Policy"}
            </button>
          </div>
        </div>

        <StatusNote error={errorMsg} />

        {att ? (
          <SubtlePanel className="p-3.5 space-y-2.5 text-[12px]">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className={`font-semibold ${att.verified ? "text-ok" : "text-warn"}`}>
                {att.summary}
              </span>
              <span className="text-[11px] text-muted tabular-nums">
                Checked {formatRelativeTime(att.verifiedAt)}
              </span>
            </div>
            <KvList
              className="space-y-1 text-[11.5px]"
              rows={[
                { label: "CPU TEE in trust chain", value: "None (GPU CC + 3-party MPC only)" },
                { label: "Gateway policy SHA-256", value: shortMiddle(att.policy.policySha256, 12, 8), mono: true },
                { label: "GPU root SHA-384", value: shortMiddle(att.policy.gpuRootSha384, 12, 8), mono: true },
                {
                  label: "Pinned engine writes",
                  value: `${att.policy.pinnedProgramWrites} program · ${att.policy.pinnedLaunchWrites} launch`,
                },
                {
                  label: "Model weights digest",
                  value: att.policy.modelWeightsSha256
                    ? shortMiddle(att.policy.modelWeightsSha256, 12, 8)
                    : "Unavailable",
                  mono: Boolean(att.policy.modelWeightsSha256),
                },
                {
                  label: "MPC party roster",
                  value: `${att.mpcPartyCount}/3 pinned Ed25519 keys (${att.mpcRosterMatchesPinned ? "matched" : "mismatch"})`,
                },
                {
                  label: "Rekor bundle (unverified)",
                  value: !att.transparencyLogged
                    ? "Statement mismatch"
                    : att.rekorLogIndex != null
                      ? `#${att.rekorLogIndex} (metadata only)`
                      : "Not fetched (run blackthorn verify)",
                  mono: att.transparencyLogged && att.rekorLogIndex != null,
                },
              ]}
            />
            <Disclosure
              title={`Verification checks (${att.checks.length + att.cliChecks.length})`}
              open={checksOpen}
              onToggle={() => setChecksOpen((v) => !v)}
            >
              <ul className="space-y-1.5 text-[11.5px]">
                {[...att.checks, ...att.cliChecks].map((c, idx) => (
                  <li key={`${c.name}-${idx}`} className="flex items-start gap-2">
                    {c.ok ? (
                      <CheckCircle2 aria-hidden="true" className="mt-0.5 h-3.5 w-3.5 shrink-0 text-ok" />
                    ) : (
                      <XCircle aria-hidden="true" className="mt-0.5 h-3.5 w-3.5 shrink-0 text-err" />
                    )}
                    <div className="min-w-0 flex-1">
                      <span className="font-medium text-ink">{c.name}:</span>{" "}
                      <span className="text-sec break-words">{c.detail}</span>
                    </div>
                  </li>
                ))}
              </ul>
            </Disclosure>
          </SubtlePanel>
        ) : (
          <SubtlePanel className="p-3 text-[12px] text-sec">
            Not checked yet. Click Check Policy to cross-check the live NVIDIA GPU CC policy against
            statement.json without spending credits.
          </SubtlePanel>
        )}
      </div>

      <div className="space-y-2.5 border-t border-hairline pt-3.5">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-1.5 text-[12.5px] font-medium">
            <Terminal aria-hidden="true" className="h-3.5 w-3.5 text-muted" />
            <span>Local Sealing Bridge &amp; Coding Agents</span>
          </div>
          <span className="text-[11.5px] text-muted">
            {snap?.cli.installed
              ? `CLI detected${snap.cli.version ? ` (${snap.cli.version})` : ""}`
              : isWin
                ? "Windows: run CLI in WSL2"
                : "CLI not detected on PATH"}
          </span>
        </div>
        <p className="text-[11.5px] text-sec">
          {snap?.cli.platformNote
            ?? "Run blackthorn serve locally so prompts are sealed before leaving your machine. Coding agents connect via Cloak Incognito."}
        </p>
        <div className="rounded-[10px] border border-hairline bg-[#0F111A] text-[#E6E8F0] p-3 space-y-2 font-mono-cloak text-[11.5px]">
          <div className="flex items-center justify-between gap-2">
            <span className="text-[#8E95AB]"># 1. Install Arcium Blackthorn CLI (macOS / Linux / WSL2)</span>
            <CopyButton value={installCmd} label="Copy" ariaLabel="Copy Blackthorn install command" onAnnounce={onAnnounce} size="xs" />
          </div>
          <code className="block break-all text-[#D6DCED]">$ {installCmd}</code>
          <div className="flex items-center justify-between gap-2 pt-1 border-t border-white/10">
            <span className="text-[#8E95AB]"># 2. Authenticate and start local GPU-CC sealing bridge</span>
            <CopyButton
              value={`blackthorn login && ${serveCmd}`}
              label="Copy"
              ariaLabel="Copy Blackthorn serve command"
              onAnnounce={onAnnounce}
              size="xs"
            />
          </div>
          <code className="block break-all text-[#D6DCED]">$ blackthorn login &amp;&amp; {serveCmd}</code>
          <div className="flex items-center justify-between gap-2 pt-1 border-t border-white/10">
            <span className="text-[#8E95AB]"># 3. Route coding agents through Cloak Incognito (Privacy Shield + Spend Guard)</span>
            <CopyButton value={incogCmd} label="Copy" ariaLabel="Copy Cloak Incognito export command" onAnnounce={onAnnounce} size="xs" />
          </div>
          <code className="block break-all text-[#8CE9B5]">$ {incogCmd}</code>
        </div>
      </div>

      <Disclosure
        title="Bridge Port, Spend Caps & Receipts"
        open={advancedOpen}
        onToggle={() => setAdvancedOpen((v) => !v)}
      >
        <div className="space-y-3">
          <ToggleRow
            title="Route policy checks over Tor"
            description="Routes remote policy and statement.json checks through Tor (loopback inference always stays local)."
            disabled={!networkAllowed || busyOp !== null}
            checked={viaTorAtt}
            onChange={(next) =>
              void handleSavePatch({ viaTorAttestation: next }, `Blackthorn policy Tor ${next ? "enabled" : "disabled"}`)
            }
          />
          <ToggleRow
            title="Require policy digest check (readiness)"
            description="Flags readiness when live GPU-CC policy digest and statement.json cross-check have not passed."
            disabled={!networkAllowed || busyOp !== null}
            checked={Boolean(cfg?.requireVerifiedAttestation ?? true)}
            onChange={(next) =>
              void handleSavePatch(
                { requireVerifiedAttestation: next },
                `Blackthorn policy check requirement ${next ? "enabled" : "disabled"}`,
              )
            }
          />
          <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
            <div>
              <label htmlFor="blackthorn-port-input" className="text-[11.5px] text-sec block mb-1">
                Local bridge port (127.0.0.1)
              </label>
              <input
                id="blackthorn-port-input"
                type="text"
                value={portDraft}
                onChange={(e) => {
                  draftsDirtyRef.current = true;
                  setPortDraft(e.target.value);
                }}
                className="cloak-input w-full font-mono-cloak"
              />
            </div>
            <div>
              <label htmlFor="blackthorn-cap-input" className="text-[11.5px] text-sec block mb-1">
                Daily local cap (USD, readiness; 0 = off)
              </label>
              <input
                id="blackthorn-cap-input"
                type="text"
                value={dailyCapDraft}
                onChange={(e) => {
                  draftsDirtyRef.current = true;
                  setDailyCapDraft(e.target.value);
                }}
                className="cloak-input w-full font-mono-cloak"
              />
            </div>
          </div>
          <div className="flex flex-wrap items-center justify-between gap-2 text-[11.5px] text-sec">
            <span className="tabular-nums">
              Today: {formatMicroUsd(snap?.spend.settledTodayMicroUsd ?? 0)} · GPU cached tokens:{" "}
              {formatInt(snap?.spend.totalCachedTokens ?? 0)}
            </span>
            <button
              type="button"
              disabled={busyOp !== null}
              onClick={() => void handleSavePortAndCap()}
              className="cloak-btn-secondary"
            >
              Save Limits
            </button>
          </div>

          <div className="space-y-2 border-t border-hairline pt-2.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-[12px] font-medium">
                Recent GPU-CC Receipts ({receipts.length})
              </span>
              {receipts.length > 0 && !confirmClear && (
                <button
                  type="button"
                  disabled={busyOp !== null}
                  onClick={() => setConfirmClear(true)}
                  className="cloak-btn-secondary text-[11px]"
                >
                  Clear list…
                </button>
              )}
              {confirmClear && (
                <div className="flex items-center gap-1.5">
                  <button
                    type="button"
                    disabled={busyOp !== null}
                    onClick={() => setConfirmClear(false)}
                    className="cloak-btn-secondary text-[11px]"
                  >
                    Cancel
                  </button>
                  <button
                    type="button"
                    disabled={busyOp !== null}
                    onClick={() => void handleClearReceipts()}
                    className="cloak-btn-primary text-[11px]"
                  >
                    Confirm Clear
                  </button>
                </div>
              )}
            </div>
            {receipts.length > 5 && (
              <input
                type="search"
                value={receiptQuery}
                onChange={(e) => setReceiptQuery(e.target.value)}
                placeholder="Filter receipts by model, GPU, or policy hash…"
                className="cloak-input w-full text-[12px]"
              />
            )}
            {filteredReceipts.length === 0 ? (
              <p className="text-[11.5px] text-muted">No Blackthorn receipts recorded yet.</p>
            ) : (
              <div className="max-h-56 overflow-y-auto divide-y divide-hairline rounded-[8px] border border-hairline">
                {filteredReceipts.map((r) => (
                  <div key={r.id} className="px-3 py-2 text-[11.5px] flex items-center justify-between gap-2">
                    <div className="min-w-0 flex-1">
                      <p className="font-medium truncate">{r.model}</p>
                      <p className="text-muted font-mono-cloak text-[11px] truncate">
                        {r.gpuHardware} · {r.mpcPartyCount}-MPC · cached {formatInt(r.cachedPromptTokens)} tok
                      </p>
                    </div>
                    <div className="text-right shrink-0 tabular-nums">
                      <p>{formatMicroUsd(r.estimatedMicroUsd)}</p>
                      <p className="text-[10.5px] text-muted">{formatRelativeTime(r.timestamp)}</p>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>
      </Disclosure>

      <ProviderPrivacyModes modes={modes} />
    </section>
  );
}
