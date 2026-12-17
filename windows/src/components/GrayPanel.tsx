import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { CheckCircle2, RefreshCw, XCircle } from "lucide-react";
import {
  type AppStateSnapshot,
  type EvaluatedProviderModeDto,
  type GrayCatalogSnapshotDto,
  type GrayKeyStatusDto,
  type GrayMatchedRouteDto,
  type GrayProbeResultDto,
  type GrayStatusSnapshotDto,
  type GrayValidationReportDto,
  type ProviderCredentialsStatusDto,
} from "../types/cloak";
import { errText } from "../lib/format";
import { cloakIpc } from "../lib/ipc";
import { OutsideLink } from "./Feedback";
import { ProviderPrivacyModes } from "./PrivacyFactMatrix";
import { IntegrationLogo } from "./ProviderLogos";
import { CopyButton, ProviderApiKeyForm, SubtlePanel, ToggleRow } from "./primitives";

interface GrayPanelProps {
  mode: "cloud" | "work";
  state: AppStateSnapshot;
  creds?: ProviderCredentialsStatusDto | null;
  torRunning: boolean;
  isVisible: boolean;
  modes?: EvaluatedProviderModeDto[];
  onCredentialsUpdated?: (next: ProviderCredentialsStatusDto) => void;
  onOpenCloud?: () => void;
  onAnnounce: (msg: string) => void;
}

const KEYS_URL = "https://gray.ai/app/keys";
const CREDITS_URL = "https://gray.ai/app/credits/add";
const PROVIDE_URL = "https://gray.ai/app/provide/setup";
const STANDARD_URL = "https://gray.ai/docs/api-provider-standard";
const DOCS_URL = "https://gray.ai/docs";

const ROUTING_MODES: ReadonlyArray<readonly [string, string]> = [
  ["standard", "Standard (balanced)"],
  ["interactive", "Interactive (low TTFT)"],
  ["autonomous", "Autonomous (coding agents)"],
  ["flex", "Flex (lowest cost)"],
];

const PROTOCOLS: ReadonlyArray<readonly [string, string]> = [
  ["open_ai_chat", "OpenAI Chat"],
  ["open_ai_responses", "OpenAI Responses"],
  ["anthropic_messages", "Anthropic Messages"],
  ["gemini", "Gemini"],
  ["aws_bedrock", "AWS Bedrock"],
  ["open_ai_videos", "OpenAI Videos v2.5"],
  ["embeddings", "Embeddings"],
  ["rerank", "Rerank"],
];

const AUTH_HEADERS: ReadonlyArray<readonly [string, string]> = [
  ["authorization", "Authorization: Bearer"],
  ["x-api-key", "x-api-key"],
  ["x-goog-api-key", "x-goog-api-key"],
];

function maxSupplierMicro(buyer: number): number {
  if (!Number.isFinite(buyer) || buyer <= 0) return 0;
  return Number((BigInt(Math.trunc(buyer)) * 100n) / 105n);
}

function fmtMicro(micro: number | undefined): string {
  if (typeof micro !== "number" || !Number.isFinite(micro) || micro < 0) return "—";
  const whole = Math.trunc(micro / 1_000_000);
  const frac = Math.trunc(micro % 1_000_000);
  if (frac === 0) return `$${whole}.00`;
  if (frac % 10_000 === 0) return `$${whole}.${String(frac / 10_000).padStart(2, "0")}`;
  return `$${whole}.${String(frac).padStart(6, "0").replace(/0+$/, "")}`;
}

function isValidHex64(raw: string): boolean {
  return /^[0-9a-fA-F]{64}$/.test(raw.trim());
}

export function GrayPanel({
  mode,
  state,
  creds,
  torRunning,
  isVisible,
  modes = [],
  onCredentialsUpdated,
  onOpenCloud,
  onAnnounce,
}: GrayPanelProps) {
  const [snap, setSnap] = useState<GrayStatusSnapshotDto | null>(null);
  const [catalog, setCatalog] = useState<GrayCatalogSnapshotDto | null>(null);
  const [keyStatus, setKeyStatus] = useState<GrayKeyStatusDto | null>(null);
  const [pinDraft, setPinDraft] = useState("");
  const [modelQuery, setModelQuery] = useState("");
  const [marketQuery, setMarketQuery] = useState("");
  const [supplyTab, setSupplyTab] = useState<"direct" | "byoc">("direct");
  const [baseUrl, setBaseUrl] = useState("");
  const [protocol, setProtocol] = useState("open_ai_chat");
  const [authHeader, setAuthHeader] = useState("authorization");
  const [customPath, setCustomPath] = useState("");
  const [bedrockArn, setBedrockArn] = useState("");
  const [probeKey, setProbeKey] = useState("");
  const [validation, setValidation] = useState<GrayValidationReportDto | null>(null);
  const [probe, setProbe] = useState<GrayProbeResultDto | null>(null);
  const [selfRef, setSelfRef] = useState("");
  const [matchedRoutes, setMatchedRoutes] = useState<GrayMatchedRouteDto[]>([]);
  const [busyOp, setBusyOp] = useState<string | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);

  const genRef = useRef({ status: 0, save: 0, balance: 0, catalog: 0, probe: 0, routes: 0 });
  const invalidateAll = useCallback((clearSensitive: boolean) => {
    const g = genRef.current;
    g.status += 1;
    g.save += 1;
    g.balance += 1;
    g.catalog += 1;
    g.probe += 1;
    g.routes += 1;
    setBusyOp(null);
    setProbe(null);
    setErrorMsg(null);
    if (clearSensitive) {
      setKeyStatus(null);
      setProbeKey("");
      setMatchedRoutes([]);
    }
  }, []);

  const profile = state.securityProfile;
  const offline = Boolean(state.offlineSessionEnforced);
  const networkAllowed = profile === "privateCloud" && !offline;
  const cfg = snap?.config;
  const viaTor = Boolean(cfg?.viaTor);
  const torBlocked = viaTor && !torRunning;
  const hasKey = Boolean(creds?.configuredProviders?.includes("gray")) || Boolean(snap?.hasApiKey);
  const isWin = state.platform === "windows";

  const loadStatus = useCallback(async (syncPin = false) => {
    const gen = ++genRef.current.status;
    try {
      const next = (await cloakIpc.grayAction("status", {})) as GrayStatusSnapshotDto;
      if (gen !== genRef.current.status) return;
      setSnap(next);
      setCatalog(next.catalog);
      if (syncPin) setPinDraft(next.config.pinRef ?? "");
      setErrorMsg(null);
    } catch (err) {
      if (gen === genRef.current.status) setErrorMsg(errText(err));
    }
  }, []);

  useEffect(() => {
    if (!isVisible) {
      invalidateAll(true);
      return;
    }
    if (!networkAllowed) invalidateAll(true);
    void loadStatus(true);
  }, [isVisible, mode, profile, offline, torRunning, networkAllowed, loadStatus, invalidateAll]);

  useEffect(() => () => invalidateAll(true), [invalidateAll]);

  const savePatch = async (patch: Record<string, unknown>, note: string, syncPin = false) => {
    const gen = ++genRef.current.save;
    setBusyOp("save");
    setErrorMsg(null);
    try {
      const next = (await cloakIpc.grayAction("save_config", patch)) as GrayStatusSnapshotDto;
      if (gen !== genRef.current.save) return;
      setSnap(next);
      if (syncPin) setPinDraft(next.config.pinRef ?? "");
      onAnnounce(note);
    } catch (err) {
      if (gen === genRef.current.save) setErrorMsg(errText(err));
    } finally {
      if (gen === genRef.current.save) setBusyOp(null);
    }
  };

  const handleSaveKey = async (nextKey: string | null) => {
    const gen = ++genRef.current.save;
    setBusyOp("key");
    setErrorMsg(null);
    try {
      const updated = await cloakIpc.setProviderApiKey("gray", nextKey);
      if (gen !== genRef.current.save) return;
      onCredentialsUpdated?.(updated);
      if (!nextKey) setKeyStatus(null);
      onAnnounce(nextKey ? "Saved MegaETH Gray.ai API key" : "Cleared MegaETH Gray.ai API key");
      await loadStatus();
    } catch (err) {
      if (gen === genRef.current.save) setErrorMsg(errText(err));
    } finally {
      if (gen === genRef.current.save) setBusyOp(null);
    }
  };

  const handleCheckBalance = async () => {
    const gen = ++genRef.current.balance;
    setBusyOp("balance");
    setErrorMsg(null);
    try {
      const res = (await cloakIpc.grayAction("check_balance", { viaTor })) as GrayKeyStatusDto;
      if (gen !== genRef.current.balance) return;
      setKeyStatus(res);
      onAnnounce(`Checked /v1/key (${res.name}): ${fmtMicro(res.balanceMicroUsd)} gCREDIT`);
    } catch (err) {
      if (gen === genRef.current.balance) setErrorMsg(errText(err));
    } finally {
      if (gen === genRef.current.balance) setBusyOp(null);
    }
  };

  const handleRefreshCatalog = async () => {
    const gen = ++genRef.current.catalog;
    setBusyOp("catalog");
    setErrorMsg(null);
    try {
      const res = (await cloakIpc.grayAction("refresh_catalog", { viaTor })) as GrayCatalogSnapshotDto;
      if (gen !== genRef.current.catalog) return;
      setCatalog(res);
      onAnnounce(`Loaded ${res.models.length} Gray.ai models`);
    } catch (err) {
      if (gen === genRef.current.catalog) setErrorMsg(errText(err));
    } finally {
      if (gen === genRef.current.catalog) setBusyOp(null);
    }
  };

  const handleValidate = async (live: boolean) => {
    const gen = ++genRef.current.probe;
    setBusyOp(live ? "probe" : "validate");
    setErrorMsg(null);
    const trimmedKey = probeKey.trim();
    const payload: Record<string, unknown> = {
      baseUrl,
      protocol,
      authHeader,
      customModelPath: customPath.trim() || undefined,
      bedrockProfileArn: bedrockArn.trim() || undefined,
    };
    if (live) {
      payload.viaTor = viaTor;
      if (trimmedKey) payload.apiKey = trimmedKey;
    } else if (trimmedKey) {
      payload.keyByteLen = new TextEncoder().encode(trimmedKey).length;
      payload.keyHasControlChars = /[\u0000-\u001f\u007f]/.test(trimmedKey);
      payload.keyStartsWithBedrockShortTerm = trimmedKey.startsWith("bedrock-api-key-");
    }
    try {
      if (live) {
        const res = (await cloakIpc.grayAction("probe_endpoint", payload)) as GrayProbeResultDto;
        if (gen !== genRef.current.probe) return;
        setProbe(res);
        onAnnounce(res.summary);
      } else {
        const res = (await cloakIpc.grayAction("validate_v29", payload)) as GrayValidationReportDto;
        if (gen !== genRef.current.probe) return;
        setValidation(res);
        setProbe(null);
        onAnnounce(res.readyToConnect ? "Standard v2.9 checks passed" : `${res.blockingIssues.length} blocking check(s)`);
      }
    } catch (err) {
      if (gen === genRef.current.probe) setErrorMsg(errText(err));
    } finally {
      if (gen === genRef.current.probe) setBusyOp(null);
    }
  };

  const handleFindRoutes = async () => {
    const gen = ++genRef.current.routes;
    setBusyOp("routes");
    setErrorMsg(null);
    try {
      const res = (await cloakIpc.grayAction("find_routes", { refHex: selfRef })) as {
        cached: boolean;
        routes: GrayMatchedRouteDto[];
      };
      if (gen !== genRef.current.routes) return;
      setMatchedRoutes(res.routes);
      onAnnounce(res.cached ? `Found ${res.routes.length} route(s)` : "Refresh catalog first");
    } catch (err) {
      if (gen === genRef.current.routes) setErrorMsg(errText(err));
    } finally {
      if (gen === genRef.current.routes) setBusyOp(null);
    }
  };

  const models = catalog?.models ?? [];
  const filteredModels = useMemo(() => {
    const q = modelQuery.trim().toLowerCase();
    if (!q) return models;
    return models.filter(
      (m) =>
        m.id.toLowerCase().includes(q)
        || m.displayName.toLowerCase().includes(q)
        || m.protocols.some((p) => p.toLowerCase().includes(q)),
    );
  }, [models, modelQuery]);

  const filteredMarket = useMemo(() => {
    const q = marketQuery.trim().toLowerCase();
    const priced = models.filter((m) => typeof m.pricing.inputMicrousdPerMillion === "number");
    if (!q) return priced;
    return priced.filter((m) => m.id.toLowerCase().includes(q) || m.displayName.toLowerCase().includes(q));
  }, [models, marketQuery]);

  const selectedModel = cfg?.selectedModel || snap?.defaultModel || "deepseek/deepseek-v4.1-flash";
  const disclosures = snap?.disclosures;

  return (
    <section className="cloak-card p-5 space-y-4 select-text">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="flex min-w-0 flex-1 items-start gap-2.5">
          <span className="mt-0.5 inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-[8px] border border-hairline bg-subtle">
            <IntegrationLogo id="gray" />
          </span>
          <div className="min-w-0 flex-1">
            <h2 className="text-[15px] font-semibold tracking-tight break-words">
              {mode === "cloud" ? "MegaETH Gray.ai" : "MegaETH Gray.ai · Provide"}
            </h2>
            <p className="text-[12px] text-muted break-words">
              Intel TDX gateway · serving hosts see plaintext · receipts verifiable via gray-lane-verify
            </p>
          </div>
        </div>
        <div className="flex flex-wrap items-center gap-2 shrink-0 text-[12px]">
          {mode === "cloud" ? (
            <>
              <span className={hasKey ? "text-ok font-medium" : "text-muted"}>{hasKey ? "Key saved" : "No key"}</span>
              <OutsideLink href={DOCS_URL} label="Docs" />
              <OutsideLink href={KEYS_URL} label="Keys" />
              <OutsideLink href={CREDITS_URL} label="Credits" />
            </>
          ) : (
            <>
              {onOpenCloud && (
                <button type="button" className="cloak-btn-secondary py-1 text-[11.5px]" onClick={onOpenCloud}>
                  Cloud Settings
                </button>
              )}
              <OutsideLink href={PROVIDE_URL} label="Provide Setup" />
              <OutsideLink href={STANDARD_URL} label="Standard v2.9" />
            </>
          )}
        </div>
      </div>

      {!networkAllowed && (
        <SubtlePanel className="p-3 text-[12px] text-warn">
          {offline
            ? "Offline Session is active — Gray.ai network requests are paused."
            : "MegaETH Gray.ai requires Cloud allowed in Settings -> General."}
        </SubtlePanel>
      )}
      {torBlocked && (
        <SubtlePanel className="p-3 text-[12px] text-warn">
          Tor routing is enabled for MegaETH Gray.ai and Tor is stopped. Start Tor or disable Tor routing.
        </SubtlePanel>
      )}
      {errorMsg && <SubtlePanel className="p-3 text-[12px] text-warn break-words">{errorMsg}</SubtlePanel>}

      {mode === "cloud" && (
        <>
          {modes.length > 0 && <ProviderPrivacyModes modes={modes} />}

          <div className="space-y-2.5 border-t border-hairline pt-3.5">
            <ProviderApiKeyForm
              id="gray-api-key-input"
              label="Gray.ai API key (gray_key_…)"
              hasKey={hasKey}
              onSave={(k) => handleSaveKey(k)}
              onClear={() => handleSaveKey(null)}
            />
            <p className="text-[11.5px] text-muted">
              Stored in your OS keyring ({isWin ? "Windows DPAPI" : "Secret Service"}). 1 gCREDIT = $1.00 USD on MegaETH chain 4326.
            </p>
            <div className="flex flex-wrap items-center gap-3 text-[12px]">
              <button
                type="button"
                className="cloak-btn-secondary inline-flex items-center gap-1.5"
                disabled={!networkAllowed || torBlocked || busyOp !== null}
                onClick={() => void handleCheckBalance()}
              >
                <RefreshCw className={`h-3.5 w-3.5 ${busyOp === "balance" ? "animate-spin" : ""}`} />
                Check Balance (GET /v1/key)
              </button>
              {keyStatus && (
                <span className="text-sec">
                  {keyStatus.name} · Balance: <strong>{fmtMicro(keyStatus.balanceMicroUsd)}</strong> gCREDIT
                </span>
              )}
            </div>
          </div>

          <div className="space-y-2.5 border-t border-hairline pt-3.5">
            <ToggleRow
              title="Route Gray.ai through Tor"
              description="Independent of Private Funds' mandatory Tor policy. Blocks requests while Tor is stopped."
              checked={viaTor}
              disabled={busyOp !== null}
              onChange={(next) => {
                invalidateAll(false);
                void savePatch({ viaTor: next }, next ? "Gray.ai routing via Tor" : "Gray.ai using direct HTTPS");
              }}
            />
            <div className="flex flex-wrap items-center justify-between gap-2 text-[12.5px]">
              <label htmlFor="gray-routing-mode" className="font-medium">x-gray-routing mode</label>
              <select
                id="gray-routing-mode"
                className="cloak-input max-w-xs"
                value={cfg?.routingMode ?? "standard"}
                disabled={busyOp !== null}
                onChange={(e) => void savePatch({ routingMode: e.target.value }, `Saved routing mode: ${e.target.value}`)}
              >
                {ROUTING_MODES.map(([id, label]) => (
                  <option key={id} value={id}>{label}</option>
                ))}
              </select>
            </div>
            <ToggleRow
              title="Trusted hosts only"
              description="Pin TLS-verified official vendors and verified AWS Bedrock endpoints."
              checked={cfg?.trustedHosts ?? true}
              disabled={busyOp !== null}
              onChange={(next) => void savePatch({ trustedHosts: next }, next ? "Trusted hosts enabled" : "Open market enabled")}
            />
            <ToggleRow
              title="Exclude relay changes"
              description="Send relay_changes: exclude in x-gray-routing."
              checked={Boolean(cfg?.excludeRelayChanges)}
              disabled={busyOp !== null}
              onChange={(next) => void savePatch({ excludeRelayChanges: next }, "Updated relay-change routing")}
            />
            <div className="flex flex-wrap items-center gap-2">
              <input
                type="text"
                value={pinDraft}
                onChange={(e) => setPinDraft(e.target.value)}
                placeholder="Optional 64-hex route pin (provider_ref / supplier_ref)"
                className="cloak-input flex-1 min-w-[200px] font-mono-cloak text-[11.5px]"
              />
              <button
                type="button"
                className="cloak-btn-secondary"
                disabled={busyOp !== null}
                onClick={() => {
                  const trimmed = pinDraft.trim();
                  if (trimmed && !isValidHex64(trimmed)) {
                    setErrorMsg("Route pin must be empty or exactly 64 hex characters.");
                    return;
                  }
                  void savePatch({ pinRef: trimmed }, trimmed ? "Saved 64-hex Gray route pin" : "Cleared route pin", true);
                }}
              >
                Save Pin
              </button>
            </div>
          </div>

          {(catalog?.incidents.length ?? 0) > 0 && (
            <SubtlePanel className="p-3 space-y-1 text-[12px]">
              <p className="font-medium">Active Incidents ({catalog?.incidents.length})</p>
              {catalog?.incidents.map((inc) => (
                <p key={inc.id} className="text-sec">{inc.title} — {inc.status}</p>
              ))}
            </SubtlePanel>
          )}

          <div className="space-y-2.5 border-t border-hairline pt-3.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="text-[12.5px]">
                <span className="font-medium">Catalog &amp; Models</span>
                <span className="ml-2 text-muted font-mono-cloak text-[11.5px]">{selectedModel}</span>
              </div>
              <button
                type="button"
                className="cloak-btn-secondary inline-flex items-center gap-1.5"
                disabled={!networkAllowed || torBlocked || busyOp !== null}
                onClick={() => void handleRefreshCatalog()}
              >
                <RefreshCw className={`h-3.5 w-3.5 ${busyOp === "catalog" ? "animate-spin" : ""}`} />
                Refresh Catalog
              </button>
            </div>
            {models.length > 0 ? (
              <>
                <input
                  type="search"
                  value={modelQuery}
                  onChange={(e) => setModelQuery(e.target.value)}
                  placeholder="Filter models or protocols…"
                  className="cloak-input w-full text-[12px]"
                />
                <div className="max-h-56 overflow-y-auto divide-y divide-hairline rounded-[8px] border border-hairline">
                  {filteredModels.map((m) => (
                    <button
                      key={m.id}
                      type="button"
                      className="w-full px-3 py-2 text-left hover:bg-hover flex items-center justify-between gap-2 text-[12px]"
                      onClick={() => void savePatch({ selectedModel: m.id }, `Selected ${m.id}`)}
                    >
                      <div className="min-w-0">
                        <div className="font-mono-cloak truncate">{m.id}</div>
                        <div className="text-[11px] text-muted">
                          {m.providerCount} host(s) · {fmtMicro(m.pricing.inputMicrousdPerMillion)} in /{" "}
                          {fmtMicro(m.pricing.outputMicrousdPerMillion)} out / 1M
                        </div>
                      </div>
                      {m.id === selectedModel && <CheckCircle2 className="h-4 w-4 shrink-0 text-ok" />}
                    </button>
                  ))}
                </div>
              </>
            ) : (
              <p className="text-[12px] text-muted">Press Refresh Catalog to load live models from gray.ai.</p>
            )}
          </div>

          {snap?.routePlan && (
            <div className="space-y-2 border-t border-hairline pt-3.5">
              <p className="text-[12.5px] font-medium">Cloak Incognito &amp; Receipt Verification</p>
              <SnippetRow
                label={`Cloak Incognito (127.0.0.1:${snap.doorPort}/v1)`}
                value={snap.routePlan.envSnippet}
                onAnnounce={onAnnounce}
              />
              <SnippetRow label="Active x-gray-routing" value={snap.routePlan.routingHeaderJson} onAnnounce={onAnnounce} />
              <SnippetRow label="Verify x-receipt-id" value={snap.routePlan.laneVerifySnippet} onAnnounce={onAnnounce} />
              <p className="text-[11px] text-muted">
                {snap.mcpToolCount} local-only MCP tools available (cloak_gray_*). Remote leases are blocked.
              </p>
            </div>
          )}
        </>
      )}

      {mode === "work" && (
        <>
          <SubtlePanel className="p-3 space-y-1.5 text-[12px]">
            <p className="text-ink">
              {disclosures?.providerEconomicsNote
                ?? "Direct API providers keep 100% of their set price (Gray adds 5% to buyers). "
                  + "Earnings accrue in gCREDIT on MegaETH; withdrawals are not open yet (no ROI claims)."}
            </p>
            <p className="text-sec">
              {disclosures?.providerHoldbackAndChecksNote
                ?? "Holdback: 25% for 14d (new) -> 10% for 7d (30d clean) on Direct API, or 5% for 7d "
                  + "on BYOC CVM. Automated check spend caps at max($10/day, 1% of 24h earnings)."}
            </p>
          </SubtlePanel>

          <div className="flex flex-wrap gap-2">
            <button
              type="button"
              className={supplyTab === "direct" ? "cloak-btn-primary" : "cloak-btn-secondary"}
              onClick={() => setSupplyTab("direct")}
            >
              Direct API (Standard v2.9)
            </button>
            <button
              type="button"
              className={supplyTab === "byoc" ? "cloak-btn-primary" : "cloak-btn-secondary"}
              onClick={() => setSupplyTab("byoc")}
            >
              BYOC Enclave
            </button>
          </div>

          {supplyTab === "byoc" ? (
            <SubtlePanel className="p-3.5 space-y-2 text-[12px] text-sec">
              <p>
                BYOC runs inside a Gray-managed confidential VM image with a lower 5% / 7-day holdback.
                Complete onboarding and attestation in Gray Console → Provide Setup.
              </p>
              <OutsideLink href={PROVIDE_URL} label="Open Provide Setup" />
            </SubtlePanel>
          ) : (
            <div className="space-y-2.5 border-t border-hairline pt-3.5">
              <p className="text-[12.5px] font-medium">Standard v2.9 Pre-Flight Validator</p>
              <input
                type="text"
                value={baseUrl}
                onChange={(e) => setBaseUrl(e.target.value)}
                placeholder="https://api.yourdomain.com/v1 or AWS Bedrock ARN"
                className="cloak-input w-full font-mono-cloak text-[12px]"
              />
              <div className="grid grid-cols-1 sm:grid-cols-2 gap-2">
                <select className="cloak-input text-[12px]" value={protocol} onChange={(e) => setProtocol(e.target.value)}>
                  {PROTOCOLS.map(([id, label]) => <option key={id} value={id}>{label}</option>)}
                </select>
                <select className="cloak-input text-[12px]" value={authHeader} onChange={(e) => setAuthHeader(e.target.value)}>
                  {AUTH_HEADERS.map(([id, label]) => <option key={id} value={id}>{label}</option>)}
                </select>
              </div>
              <input
                type="text"
                value={customPath}
                onChange={(e) => setCustomPath(e.target.value)}
                placeholder="Optional custom model path"
                className="cloak-input w-full font-mono-cloak text-[12px]"
              />
              {protocol === "aws_bedrock" && (
                <input
                  type="text"
                  value={bedrockArn}
                  onChange={(e) => setBedrockArn(e.target.value)}
                  placeholder="AWS Bedrock inference profile ARN"
                  className="cloak-input w-full font-mono-cloak text-[12px]"
                />
              )}
              <input
                type="password"
                value={probeKey}
                onChange={(e) => setProbeKey(e.target.value)}
                placeholder="Optional endpoint key (live probe only, never stored)"
                className="cloak-input w-full font-mono-cloak text-[12px]"
              />
              <div className="flex flex-wrap gap-2">
                <button type="button" className="cloak-btn-secondary" disabled={busyOp !== null} onClick={() => void handleValidate(false)}>
                  Validate Offline
                </button>
                <button
                  type="button"
                  className="cloak-btn-primary"
                  disabled={!networkAllowed || torBlocked || busyOp !== null}
                  onClick={() => void handleValidate(true)}
                >
                  {busyOp === "probe" ? "Probing…" : "Live TLS Probe"}
                </button>
              </div>
              {validation && (
                <SubtlePanel className="p-3 space-y-1.5 text-[11.5px]">
                  <p className={`font-medium ${validation.readyToConnect ? "text-ok" : "text-warn"}`}>
                    {validation.readyToConnect ? "Ready to connect" : "Blocking issues detected"}
                  </p>
                  {validation.checks.map((c, idx) => (
                    <div key={`${c.clause}-${idx}`} className="flex items-start gap-1.5">
                      {c.passed ? (
                        <CheckCircle2 className="h-3.5 w-3.5 shrink-0 text-ok mt-0.5" />
                      ) : (
                        <XCircle className="h-3.5 w-3.5 shrink-0 text-warn mt-0.5" />
                      )}
                      <span className="text-sec">[{c.clause}] {c.message}</span>
                    </div>
                  ))}
                </SubtlePanel>
              )}
              {probe && (
                <SubtlePanel className="p-3 text-[11.5px] text-sec">
                  <p className="font-medium text-ink">{probe.summary}</p>
                  <p>HTTP {probe.httpStatus} · {probe.latencyMs} ms · {probe.urlProbed}</p>
                </SubtlePanel>
              )}
            </div>
          )}

          <div className="space-y-2 border-t border-hairline pt-3.5">
            <p className="text-[12.5px] font-medium">Your Live Routes (Self-Lookup)</p>
            <div className="flex flex-wrap gap-2">
              <input
                type="text"
                value={selfRef}
                onChange={(e) => setSelfRef(e.target.value)}
                placeholder="64-hex provider_ref or supplier_ref"
                className="cloak-input flex-1 min-w-[200px] font-mono-cloak text-[11.5px]"
              />
              <button type="button" className="cloak-btn-secondary" disabled={busyOp !== null} onClick={() => void handleFindRoutes()}>
                Find Routes
              </button>
            </div>
            {matchedRoutes.map((r) => (
              <SubtlePanel key={`${r.modelId}-${r.providerRef}`} className="p-2.5 text-[11.5px]">
                <p className="font-mono-cloak">{r.modelId} ({r.protocol})</p>
                <p className="text-muted">{r.verificationStatus} · {r.supplierLabel}</p>
              </SubtlePanel>
            ))}
          </div>

          <div className="space-y-2 border-t border-hairline pt-3.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <p className="text-[12.5px] font-medium">Market Opportunity (Max supplier = buyer / 1.05)</p>
              <button
                type="button"
                className="cloak-btn-secondary inline-flex items-center gap-1.5"
                disabled={!networkAllowed || torBlocked || busyOp !== null}
                onClick={() => void handleRefreshCatalog()}
              >
                <RefreshCw className={`h-3.5 w-3.5 ${busyOp === "catalog" ? "animate-spin" : ""}`} />
                Refresh Market
              </button>
            </div>
            {models.length > 0 ? (
              <>
                <input
                  type="search"
                  value={marketQuery}
                  onChange={(e) => setMarketQuery(e.target.value)}
                  placeholder="Filter market models…"
                  className="cloak-input w-full text-[12px]"
                />
                <div className="max-h-60 overflow-y-auto divide-y divide-hairline rounded-[8px] border border-hairline text-[11.5px]">
                  {filteredMarket.map((m) => {
                    const bIn = m.pricing.inputMicrousdPerMillion ?? 0;
                    const bOut = m.pricing.outputMicrousdPerMillion ?? 0;
                    return (
                      <div key={m.id} className="px-3 py-2">
                        <div className="font-mono-cloak truncate">{m.id}</div>
                        <div className="text-muted">
                          {m.providerCount} host(s) · Buyer {fmtMicro(bIn)}/{fmtMicro(bOut)} · Max supplier{" "}
                          {fmtMicro(maxSupplierMicro(bIn))}/{fmtMicro(maxSupplierMicro(bOut))} / 1M
                        </div>
                      </div>
                    );
                  })}
                </div>
              </>
            ) : (
              <p className="text-[12px] text-muted">Refresh to inspect buyer rates and max supplier prices.</p>
            )}
          </div>
        </>
      )}
    </section>
  );
}

function SnippetRow({
  label,
  value,
  onAnnounce,
}: {
  label: string;
  value: string;
  onAnnounce: (m: string) => void;
}) {
  return (
    <SubtlePanel className="p-2.5 space-y-1">
      <div className="flex items-center justify-between gap-2 text-[11.5px]">
        <span className="font-medium text-sec">{label}</span>
        <CopyButton value={value} size="sm" onAnnounce={onAnnounce} announceMsg={`Copied ${label}`} />
      </div>
      <pre className="overflow-x-auto whitespace-pre-wrap break-all font-mono-cloak text-[11px] text-ink">{value}</pre>
    </SubtlePanel>
  );
}
