import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Shield, Vault } from "lucide-react";
import { Disclosure, Modal } from "../components/Controls";
import { OutsideLink } from "../components/Feedback";
import {
  AlertBanner,
  ConfirmActionBar,
  CopyButton,
  ItemRow,
  RefreshButton,
  SectionCard,
  StatusNote,
  SubtlePanel,
} from "../components/primitives";
import { VirtualList } from "../components/VirtualList";
import { errText, formatInt } from "../lib/format";
import { usePolling } from "../lib/hooks";
import { cloakIpc } from "../lib/ipc";
import type { SecurityProfile } from "../types/cloak";
import {
  binaryStateLabel,
  createRevisionGuard,
  filterGnosisVpnDestinations,
  gnosisVpnStatusHeadline,
  shortMiddleAddress,
  type GnosisVpnActionOutcomeDto,
  type GnosisVpnApprovalBindingDto,
  type GnosisVpnApprovalReviewDto,
  type GnosisVpnDestinationDto,
  type GnosisVpnTeardownOutcomeDto,
  type GnosisVpnWorkspaceSnapshotDto,
} from "../lib/gnosisVpn";

const gnosisVpnIpc = {
  status: (): Promise<GnosisVpnWorkspaceSnapshotDto> =>
    cloakIpc.gnosisVpnAction<GnosisVpnWorkspaceSnapshotDto>("status", {}),
  pinBinary: (role: string, binaryPath: string, expectedSha256: string, releaseTag?: string | null) =>
    cloakIpc.gnosisVpnAction("pin_binary", {
      role,
      binaryPath,
      expectedSha256,
      releaseTag: releaseTag ?? null,
    }),
  unpinBinary: (role: string) => cloakIpc.gnosisVpnAction("unpin_binary", { role }),
  prepareApproval: (params: {
    action: string;
    destinationId?: string | null;
    keepAlive?: string | null;
    approvingPrincipalId: string;
    approvingDeviceId: string;
    ttlSeconds?: number;
  }): Promise<GnosisVpnApprovalReviewDto> =>
    cloakIpc.gnosisVpnAction<GnosisVpnApprovalReviewDto>("prepare_approval", params),
  executeAction: (params: {
    action: string;
    destinationId?: string | null;
    keepAlive?: string | null;
    expectedRevision?: number | null;
    approvalBinding?: GnosisVpnApprovalBindingDto | null;
    sourceProposalId?: string | null;
  }): Promise<GnosisVpnActionOutcomeDto> =>
    cloakIpc.gnosisVpnAction<GnosisVpnActionOutcomeDto>("execute_action", params),
  teardownForPosture: (reason: string): Promise<GnosisVpnTeardownOutcomeDto> =>
    cloakIpc.gnosisVpnAction<GnosisVpnTeardownOutcomeDto>("teardown_for_posture", { reason }),
  resolveProposal: (proposalId: string, status: "approved" | "dismissed") =>
    cloakIpc.gnosisVpnAction("resolve_proposal", { proposalId, status }),
};

interface PendingApprovalState {
  review: GnosisVpnApprovalReviewDto;
  action: string;
  destinationId: string | null;
  sourceProposalId: string | null;
  expectedRevision: number;
}

export interface GnosisVpnViewProps {
  isVisible: boolean;
  securityProfile: SecurityProfile;
  offlineSessionEnforced: boolean;
  onOpenSafeVault: () => void;
  onOpenGeneral: () => void;
  onAnnounce: (msg: string) => void;
}

export function GnosisVpnView({
  isVisible,
  securityProfile,
  offlineSessionEnforced,
  onOpenSafeVault,
  onOpenGeneral,
  onAnnounce,
}: GnosisVpnViewProps) {
  const guardRef = useRef(createRevisionGuard());
  const principalIdRef = useRef<string>(
    typeof crypto !== "undefined" && "randomUUID" in crypto
      ? crypto.randomUUID()
      : "00000000-0000-4000-8000-000000000001",
  );
  const [snap, setSnap] = useState<GnosisVpnWorkspaceSnapshotDto | null>(null);
  const [busy, setBusy] = useState(false);
  const [actionBusy, setActionBusy] = useState<string | null>(null);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [noticeMsg, setNoticeMsg] = useState<string | null>(null);
  const [searchQuery, setSearchQuery] = useState("");
  const [readyOnly, setReadyOnly] = useState(false);
  const [pinShaInput, setPinShaInput] = useState("");
  const [binariesOpen, setBinariesOpen] = useState(false);
  const [compareOpen, setCompareOpen] = useState(true);
  const [pendingApproval, setPendingApproval] = useState<PendingApprovalState | null>(null);

  const refreshStatus = useCallback(async (expectedToken?: number) => {
    const token = expectedToken ?? guardRef.current.currentGeneration();
    setBusy(true);
    try {
      const next = await gnosisVpnIpc.status();
      if (!guardRef.current.accept(token, next.revision)) {
        return;
      }
      setSnap(next);
      setErrorMsg(null);
      if (!next.verification.ctlVerified) {
        setBinariesOpen(true);
      }
    } catch (err) {
      if (guardRef.current.isCurrent(token)) {
        setErrorMsg(errText(err));
      }
    } finally {
      if (guardRef.current.isCurrent(token)) {
        setBusy(false);
      }
    }
  }, []);

  useEffect(() => {
    const token = guardRef.current.invalidate();
    if (!isVisible) {
      setPendingApproval(null);
      return;
    }
    void refreshStatus(token);
  }, [isVisible, refreshStatus]);

  useEffect(() => {
    const token = guardRef.current.invalidate();
    setPendingApproval(null);
    if (offlineSessionEnforced || securityProfile !== "privateCloud") {
      const reason = offlineSessionEnforced
        ? "offline_session_enforced"
        : securityProfile === "localOnly"
          ? "local_only_profile"
          : "anon_only_profile";
      setSnap(null);
      void gnosisVpnIpc
        .teardownForPosture(reason)
        .then((res) => {
          if (guardRef.current.isCurrent(token) && res.disconnected) {
            setNoticeMsg(res.note);
            onAnnounce(res.note);
          }
          if (isVisible && guardRef.current.isCurrent(token)) {
            void refreshStatus(token);
          }
        })
        .catch((err) => {
          if (guardRef.current.isCurrent(token)) {
            setErrorMsg(errText(err));
          }
        });
    } else if (isVisible) {
      void refreshStatus(token);
    }
  }, [securityProfile, offlineSessionEnforced, isVisible, onAnnounce, refreshStatus]);

  usePolling(isVisible && actionBusy === null, 8000, () => {
    void refreshStatus();
  });

  const filteredDestinations = useMemo(
    () => filterGnosisVpnDestinations(snap?.daemon.destinations ?? [], searchQuery, readyOnly),
    [snap?.daemon.destinations, searchQuery, readyOnly],
  );

  const pendingProposals = useMemo(
    () => (snap?.proposals ?? []).filter((p) => p.status === "pendingOwnerApproval"),
    [snap?.proposals],
  );

  const beginApproval = async (
    action: string,
    destinationId: string | null = null,
    sourceProposalId: string | null = null,
  ) => {
    const token = guardRef.current.currentGeneration();
    setActionBusy(`prepare:${action}`);
    setErrorMsg(null);
    try {
      const review = await gnosisVpnIpc.prepareApproval({
        action,
        destinationId,
        keepAlive: "15m",
        approvingPrincipalId: principalIdRef.current,
        approvingDeviceId: "desktop-local-owner",
        ttlSeconds: 300,
      });
      if (!guardRef.current.isCurrent(token)) {
        return;
      }
      setPendingApproval({
        review,
        action,
        destinationId,
        sourceProposalId,
        expectedRevision: snap?.revision ?? 0,
      });
    } catch (err) {
      if (guardRef.current.isCurrent(token)) {
        setErrorMsg(errText(err));
      }
    } finally {
      if (guardRef.current.isCurrent(token)) {
        setActionBusy(null);
      }
    }
  };

  const confirmApproval = async () => {
    if (!pendingApproval) {
      return;
    }
    const token = guardRef.current.currentGeneration();
    setActionBusy(`exec:${pendingApproval.action}`);
    setErrorMsg(null);
    try {
      const out = await gnosisVpnIpc.executeAction({
        action: pendingApproval.action,
        destinationId: pendingApproval.destinationId,
        keepAlive: pendingApproval.review.keepAlive,
        expectedRevision: pendingApproval.expectedRevision,
        approvalBinding: pendingApproval.review.binding,
        sourceProposalId: pendingApproval.sourceProposalId,
      });
      if (!guardRef.current.accept(token, out.revision)) {
        return;
      }
      setPendingApproval(null);
      setSnap(out.snapshot);
      setNoticeMsg(out.message);
      onAnnounce(out.message);
    } catch (err) {
      if (guardRef.current.isCurrent(token)) {
        setErrorMsg(errText(err));
      }
    } finally {
      if (guardRef.current.isCurrent(token)) {
        setActionBusy(null);
      }
    }
  };

  const runDirectAction = async (
    action: string,
    destinationId: string | null = null,
    sourceProposalId: string | null = null,
  ) => {
    const token = guardRef.current.currentGeneration();
    setActionBusy(`exec:${action}`);
    setErrorMsg(null);
    try {
      const out = await gnosisVpnIpc.executeAction({
        action,
        destinationId,
        expectedRevision: snap?.revision ?? null,
        approvalBinding: null,
        sourceProposalId,
      });
      if (!guardRef.current.accept(token, out.revision)) {
        return;
      }
      setSnap(out.snapshot);
      setNoticeMsg(out.message);
      onAnnounce(out.message);
    } catch (err) {
      if (guardRef.current.isCurrent(token)) {
        setErrorMsg(errText(err));
      }
    } finally {
      if (guardRef.current.isCurrent(token)) {
        setActionBusy(null);
      }
    }
  };

  const handlePinCtl = async (path: string) => {
    const token = guardRef.current.currentGeneration();
    setActionBusy("pin:ctl");
    setErrorMsg(null);
    try {
      await gnosisVpnIpc.pinBinary(
        "ctl",
        path,
        pinShaInput.trim(),
        snap?.verification.installGuide.latestReleaseVersion ?? null,
      );
      if (!guardRef.current.isCurrent(token)) {
        return;
      }
      setPinShaInput("");
      setNoticeMsg("Pinned verified gnosis_vpn-ctl SHA-256 digest.");
      onAnnounce("Pinned gnosis_vpn-ctl SHA-256");
      await refreshStatus(token);
    } catch (err) {
      if (guardRef.current.isCurrent(token)) {
        setErrorMsg(errText(err));
      }
    } finally {
      if (guardRef.current.isCurrent(token)) {
        setActionBusy(null);
      }
    }
  };

  const handleUnpinCtl = async () => {
    const token = guardRef.current.currentGeneration();
    setActionBusy("unpin:ctl");
    setErrorMsg(null);
    try {
      await gnosisVpnIpc.unpinBinary("ctl");
      if (!guardRef.current.isCurrent(token)) {
        return;
      }
      setNoticeMsg("Removed gnosis_vpn-ctl SHA-256 pin.");
      await refreshStatus(token);
    } catch (err) {
      if (guardRef.current.isCurrent(token)) {
        setErrorMsg(errText(err));
      }
    } finally {
      if (guardRef.current.isCurrent(token)) {
        setActionBusy(null);
      }
    }
  };

  const handleDismissProposal = async (proposalId: string) => {
    const token = guardRef.current.currentGeneration();
    setActionBusy(`dismiss:${proposalId}`);
    try {
      await gnosisVpnIpc.resolveProposal(proposalId, "dismissed");
      if (guardRef.current.isCurrent(token)) {
        setNoticeMsg("Dismissed Gnosis VPN proposal.");
        await refreshStatus(token);
      }
    } catch (err) {
      if (guardRef.current.isCurrent(token)) {
        setErrorMsg(errText(err));
      }
    } finally {
      if (guardRef.current.isCurrent(token)) {
        setActionBusy(null);
      }
    }
  };

  const phase = snap?.daemon.connection.phase ?? "disconnected";
  const isTunnelUp = phase === "connected" || phase === "connecting" || phase === "reconnecting";
  const bestReadyExit = snap?.daemon.destinations.find((d) => d.readyToConnect) ?? null;
  const ctlBinary = snap?.verification.binaries.find((b) => b.role === "ctl") ?? null;
  const dotClass =
    snap?.daemon.reachability === "inUseByOtherUser"
      ? "bg-warn"
      : phase === "connected"
        ? snap?.daemon.connection.stalled
          ? "bg-warn"
          : "bg-ok"
        : phase === "connecting" || phase === "reconnecting"
          ? "bg-warn"
          : "bg-muted";

  const renderDestinationRow = (dest: GnosisVpnDestinationDto) => {
    const meta = [
      `${dest.hops}-hop`,
      dest.healthState.replace(/_/g, " "),
      dest.percentOfBest != null ? `${dest.percentOfBest}% path` : null,
      dest.quickProbeRttMs != null ? `${dest.quickProbeRttMs} ms` : null,
      dest.slotsAvailable != null && dest.slotsTotal != null
        ? `${dest.slotsAvailable}/${dest.slotsTotal} slots`
        : null,
    ]
      .filter(Boolean)
      .join(" · ");

    return (
      <div className="flex flex-wrap items-center justify-between gap-2 px-3 py-2.5 select-text">
        <div className="min-w-0 flex-1 space-y-0.5">
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-[13px] font-medium text-ink [overflow-wrap:anywhere]">
              {dest.displayName}
            </span>
            {dest.country && <span className="text-[11.5px] text-sec">{dest.country}</span>}
            {dest.isActive && <span className="text-[11.5px] font-medium text-ok">Active</span>}
          </div>
          <p className="text-[11.5px] tabular-nums text-sec [overflow-wrap:anywhere]">{meta}</p>
        </div>
        <div className="flex shrink-0 flex-wrap items-center gap-1.5">
          <button
            type="button"
            className="cloak-btn-secondary text-[12px]"
            disabled={!snap?.posture.connectAllowed || actionBusy !== null}
            onClick={() => void runDirectAction("quickProbe", dest.id)}
          >
            Probe
          </button>
          <button
            type="button"
            className="cloak-btn-primary text-[12px]"
            disabled={!snap?.posture.connectAllowed || !dest.readyToConnect || actionBusy !== null}
            onClick={() => void beginApproval("connect", dest.id)}
          >
            {dest.isActive ? "Reconnect" : "Connect"}
          </button>
        </div>
      </div>
    );
  };

  return (
    <div className="space-y-4 select-text">
      <SectionCard
        title={snap ? gnosisVpnStatusHeadline(snap) : "Checking Gnosis VPN…"}
        subtitle={
          snap?.daemon.message ||
          "Machine-wide HOPR incentivized mixnet VPN — separate from Cloak's app-scoped Tor."
        }
        icon={<span aria-hidden="true" className={`inline-block h-2.5 w-2.5 rounded-full ${dotClass}`} />}
        actions={
          <div className="flex flex-wrap items-center gap-2">
            {isTunnelUp && (
              <button
                type="button"
                className="cloak-btn-danger"
                disabled={!snap?.posture.disconnectAllowed || actionBusy !== null}
                onClick={() => void runDirectAction("disconnect")}
              >
                {actionBusy === "exec:disconnect" ? "Disconnecting…" : "Disconnect"}
              </button>
            )}
            {!isTunnelUp && snap?.daemon.reachability === "workerOffline" && (
              <button
                type="button"
                className="cloak-btn-primary"
                disabled={!snap.posture.connectAllowed || actionBusy !== null}
                onClick={() => void beginApproval("startWorker")}
              >
                {actionBusy === "prepare:startWorker" ? "Preparing…" : "Start Worker"}
              </button>
            )}
            {!isTunnelUp && snap?.daemon.reachability === "ready" && bestReadyExit && (
              <button
                type="button"
                className="cloak-btn-primary"
                disabled={!snap.posture.connectAllowed || actionBusy !== null}
                onClick={() => void beginApproval("connect", bestReadyExit.id)}
              >
                Connect {bestReadyExit.displayName}
              </button>
            )}
            <RefreshButton busy={busy} disabled={actionBusy !== null} onClick={() => void refreshStatus()} />
          </div>
        }
      >
        {phase === "connected" && snap && (
          <div className="grid gap-2 sm:grid-cols-3 text-[12px]">
            <SubtlePanel>
              <p className="text-sec">Active exit</p>
              <p className="font-mono-cloak font-medium text-ink">
                {snap.daemon.connection.destinationId ?? "—"}
              </p>
            </SubtlePanel>
            <SubtlePanel>
              <p className="text-sec">Tunnel round-trip</p>
              <p className="tabular-nums font-medium text-ink">
                {snap.daemon.connection.tunnelPingRttMs != null
                  ? `${snap.daemon.connection.tunnelPingRttMs} ms`
                  : "Measuring…"}
              </p>
            </SubtlePanel>
            <SubtlePanel>
              <p className="text-sec">HOPR PIX settlement</p>
              <p className="font-medium text-ink capitalize">
                {snap.daemon.connection.pixPhase ?? "Free allowance"}
              </p>
            </SubtlePanel>
          </div>
        )}
      </SectionCard>

      {snap && !snap.posture.connectAllowed && snap.posture.reason && (
        <AlertBanner
          tone={snap.posture.code === "in_use_by_other_user" || snap.posture.requiresTeardown ? "warn" : "info"}
          title={
            snap.posture.code === "in_use_by_other_user"
              ? "Active for another local user"
              : snap.posture.code === "blocked_offline"
                ? "Paused by Offline Session"
                : snap.posture.code === "blocked_local_only"
                  ? "Off under Local only"
                  : snap.posture.code === "blocked_anon_only"
                    ? "Separate from Anon only (Tor)"
                    : "Setup required before connecting"
          }
          actions={
            ["blocked_offline", "blocked_local_only", "blocked_anon_only"].includes(snap.posture.code) ? (
              <button type="button" className="cloak-btn-secondary" onClick={onOpenGeneral}>
                Connection Settings
              </button>
            ) : undefined
          }
        >
          <p className="text-sec">{snap.posture.reason}</p>
        </AlertBanner>
      )}

      <StatusNote notice={noticeMsg} error={errorMsg} />

      {pendingProposals.length > 0 && (
        <SectionCard
          title="Agent Proposals (Owner Approval Required)"
          subtitle="Agents can inspect exits or draft destination changes, never modify system routing directly."
        >
          <div className="space-y-2">
            {pendingProposals.map((prop) => (
              <ItemRow
                key={prop.proposalId}
                primary={
                  prop.action === "disconnect"
                    ? "Disconnect Gnosis VPN"
                    : `Connect to ${prop.destinationId ?? "exit"}`
                }
                secondary={`${prop.proposedBy} · ${prop.rationale}`}
                actions={
                  <>
                    <button
                      type="button"
                      className="cloak-btn-secondary text-[12px]"
                      disabled={actionBusy !== null}
                      onClick={() => void handleDismissProposal(prop.proposalId)}
                    >
                      Dismiss
                    </button>
                    <button
                      type="button"
                      className="cloak-btn-primary text-[12px]"
                      disabled={actionBusy !== null}
                      onClick={() => {
                        if (prop.action === "disconnect") {
                          void runDirectAction("disconnect", null, prop.proposalId);
                        } else {
                          void beginApproval("connect", prop.destinationId ?? null, prop.proposalId);
                        }
                      }}
                    >
                      Review…
                    </button>
                  </>
                }
              />
            ))}
          </div>
        </SectionCard>
      )}

      <SectionCard
        title={
          snap?.daemon.destinations.length
            ? `HOPR Exit Nodes (${formatInt(filteredDestinations.length)} of ${formatInt(snap.daemon.destinations.length)})`
            : "HOPR Exit Nodes"
        }
        subtitle="Multi-hop exits discovered on the HOPR mixnet with live path score and slot availability."
      >
        {(snap?.daemon.destinations.length ?? 0) > 5 && (
          <div className="flex flex-wrap items-center gap-2">
            <input
              type="search"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              placeholder="Filter exits by city, country, or ID…"
              className="cloak-input min-w-0 flex-1 text-[12px]"
            />
            <label className="flex shrink-0 items-center gap-1.5 text-[12px] text-sec cursor-pointer">
              <input
                type="checkbox"
                checked={readyOnly}
                onChange={(e) => setReadyOnly(e.target.checked)}
              />
              <span>Ready only</span>
            </label>
          </div>
        )}
        <VirtualList
          items={filteredDestinations}
          rowHeight={64}
          maxHeight={320}
          itemKey={(d) => d.id}
          emptyText={
            (snap?.daemon.destinations.length ?? 0) === 0
              ? "No HOPR exit nodes reported yet. Verify gnosis_vpn-ctl and start your worker."
              : searchQuery.trim()
                ? `No exit nodes match "${searchQuery.trim()}".`
                : "No ready exit nodes match the current filter."
          }
          renderItem={(dest) => renderDestinationRow(dest)}
        />
      </SectionCard>

      <SectionCard
        title="Gnosis Chain Safe & HOPR Funding"
        icon={<Vault aria-hidden="true" className="h-4 w-4" />}
        subtitle={
          snap?.daemon.funding.summary ??
          "Inspect Gnosis Chain (chainId 100) Safe wxHOPR and node xDai readiness."
        }
        actions={
          <button type="button" className="cloak-btn-secondary" onClick={onOpenSafeVault}>
            Open Safe Vault
          </button>
        }
      >
        <div className="space-y-2 text-[12.5px]">
          <ItemRow
            primary="Network"
            secondary={`${snap?.daemon.funding.chainName ?? "Gnosis Chain"} (Chain ${snap?.daemon.funding.chainId ?? 100})`}
          />
          {snap?.daemon.funding.safeAddress && (
            <ItemRow
              mono
              primary={shortMiddleAddress(snap.daemon.funding.safeAddress)}
              secondary="Gnosis Safe address"
              actions={
                <CopyButton
                  value={snap.daemon.funding.safeAddress}
                  label="Copy"
                  size="sm"
                  ariaLabel="Copy Gnosis Safe address"
                  onAnnounce={onAnnounce}
                  announceMsg="Copied Gnosis Safe address"
                />
              }
            />
          )}
          {snap?.daemon.funding.nodeAddress && (
            <ItemRow
              mono
              primary={shortMiddleAddress(snap.daemon.funding.nodeAddress)}
              secondary="HOPR node gas address"
              actions={
                <CopyButton
                  value={snap.daemon.funding.nodeAddress}
                  label="Copy"
                  size="sm"
                  ariaLabel="Copy HOPR node address"
                  onAnnounce={onAnnounce}
                  announceMsg="Copied HOPR node address"
                />
              }
            />
          )}
          {(snap?.daemon.funding.nodeXdaiDisplay || snap?.daemon.funding.safeWxhoprDisplay) && (
            <div className="grid gap-2 sm:grid-cols-3 text-[12px]">
              <SubtlePanel>
                <p className="text-sec">Node gas</p>
                <p className="tabular-nums font-medium">
                  {snap?.daemon.funding.nodeXdaiDisplay ?? "—"}
                </p>
              </SubtlePanel>
              <SubtlePanel>
                <p className="text-sec">Safe balance</p>
                <p className="tabular-nums font-medium">
                  {snap?.daemon.funding.safeWxhoprDisplay ?? "—"}
                </p>
              </SubtlePanel>
              <SubtlePanel>
                <p className="text-sec">PIX pool / Channels</p>
                <p className="tabular-nums font-medium">
                  {snap?.daemon.funding.pixPoolWxhoprDisplay ?? "—"} ·{" "}
                  {snap?.daemon.funding.channelsOutCount ?? 0} ch
                </p>
              </SubtlePanel>
            </div>
          )}
          <p className="text-[11.5px] text-sec">
            Cloak never spends Safe funds automatically. Review and sign Gnosis Safe v1.4.1
            funding transactions manually inside Private Funds.
          </p>
        </div>
      </SectionCard>

      <Disclosure
        title="Verified Binaries & Install Guide"
        subtitle={
          snap?.verification.ctlVerified ? "gnosis_vpn-ctl SHA-256 pinned" : "Verification required"
        }
        open={binariesOpen || !snap?.verification.ctlVerified}
        onToggle={() => setBinariesOpen((v) => !v)}
      >
        <div className="space-y-3">
          {(snap?.verification.binaries ?? []).map((bin) => (
            <ItemRow
              key={bin.role}
              mono
              primary={bin.binaryName}
              secondary={
                <div className="space-y-0.5">
                  <p>{bin.privilegeSummary}</p>
                  {bin.resolvedPath && <p className="font-mono-cloak text-[11px]">{bin.resolvedPath}</p>}
                  {bin.observedSha256 && (
                    <p className="font-mono-cloak text-[11px]">
                      SHA-256: {shortMiddleAddress(bin.observedSha256, 14, 10)}
                    </p>
                  )}
                </div>
              }
              actions={
                <span
                  className={`text-[11.5px] font-medium ${bin.state === "hashMismatch" ? "text-err" : "text-sec"}`}
                >
                  {binaryStateLabel(bin.state)}
                </span>
              }
            />
          ))}

          {ctlBinary?.resolvedPath && ctlBinary.state !== "notInstalled" && (
            <SubtlePanel className="space-y-2">
              <label htmlFor="gvpn-pin-sha" className="block text-[12px] font-medium text-ink">
                Confirm verified gnosis_vpn-ctl SHA-256 digest
              </label>
              <div className="flex flex-wrap gap-2">
                <input
                  id="gvpn-pin-sha"
                  type="text"
                  value={pinShaInput}
                  onChange={(e) => setPinShaInput(e.target.value)}
                  placeholder="Paste 64-character SHA-256 hex digest"
                  className="cloak-input font-mono-cloak min-w-0 flex-1 text-[12px]"
                />
                <button
                  type="button"
                  className="cloak-btn-primary text-[12px]"
                  disabled={pinShaInput.trim().length < 64 || actionBusy !== null}
                  onClick={() => void handlePinCtl(ctlBinary.resolvedPath!)}
                >
                  Pin SHA-256
                </button>
                {ctlBinary.pinnedSha256 && (
                  <button
                    type="button"
                    className="cloak-btn-secondary text-[12px]"
                    disabled={actionBusy !== null}
                    onClick={() => void handleUnpinCtl()}
                  >
                    Remove Pin
                  </button>
                )}
              </div>
            </SubtlePanel>
          )}

          {snap && (
            <div className="space-y-2">
              <p className="text-[12px] text-sec">{snap.verification.installGuide.summary}</p>
              <div
                className={[
                  "rounded-[10px] border border-hairline bg-[#0e1017] p-3",
                  "text-[11.5px] font-mono-cloak text-[#e6e9f2] space-y-2.5",
                ].join(" ")}
              >
                {snap.verification.installGuide.steps.map((step) => (
                  <div key={step.label} className="space-y-1">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <span className="text-[#9aa3ba]"># {step.label}</span>
                      <CopyButton
                        value={step.command}
                        label="Copy"
                        size="sm"
                        ariaLabel={`Copy command for ${step.label}`}
                        onAnnounce={onAnnounce}
                        announceMsg="Copied verification command"
                      />
                    </div>
                    <pre className="whitespace-pre-wrap break-all text-[#f4f6fb]">
                      <span className="text-[#5eead4]">$</span> {step.command}
                    </pre>
                  </div>
                ))}
              </div>
              <div className="flex flex-wrap items-center gap-4 text-[12px]">
                <OutsideLink
                  href={snap.verification.installGuide.genesisUrl}
                  label="Gnosis VPN Genesis"
                />
                <OutsideLink
                  href={snap.verification.installGuide.releasesUrl}
                  label={`Official Releases v${snap.verification.installGuide.latestReleaseVersion}`}
                />
              </div>
            </div>
          )}
        </div>
      </Disclosure>

      <Disclosure
        title="Cloak Tor vs. Gnosis VPN (HOPR Mixnet)"
        subtitle="Why Cloak keeps app-scoped Tor and machine-wide HOPR tunnels separate"
        open={compareOpen}
        onToggle={() => setCompareOpen((v) => !v)}
      >
        <div className="space-y-2.5">
          {snap?.boundaryNotice && <p className="text-[12px] text-sec">{snap.boundaryNotice}</p>}
          <div className="divide-y divide-hairline rounded-[8px] border border-hairline bg-card">
            {(snap?.torVsMixnet ?? []).map((row) => (
              <div key={row.dimension} className="grid gap-1.5 p-3 sm:grid-cols-3 text-[12px]">
                <p className="font-medium text-ink">{row.dimension}</p>
                <p className="text-sec">
                  <span className="font-medium text-ink">Tor: </span>
                  {row.cloakTor}
                </p>
                <p className="text-sec">
                  <span className="font-medium text-ink">Gnosis VPN: </span>
                  {row.gnosisVpnHopr}
                </p>
              </div>
            ))}
          </div>
        </div>
      </Disclosure>

      {pendingApproval && (
        <Modal
          open
          onClose={() => !actionBusy && setPendingApproval(null)}
          title="Confirm Gnosis VPN Action"
          subtitle="Bound to Cloak's live security posture and policy epoch."
          maxWidth="max-w-md"
        >
          <div className="space-y-4 select-text">
            <p className="text-[13px] text-ink">{pendingApproval.review.summary}</p>
            <SubtlePanel className="space-y-1.5 text-[12px]">
              <div className="flex justify-between gap-2">
                <span className="text-sec">Operation</span>
                <span className="font-mono-cloak">{pendingApproval.review.binding.operationKind}</span>
              </div>
              <div className="flex justify-between gap-2">
                <span className="text-sec">Destination</span>
                <span className="font-mono-cloak">{pendingApproval.review.binding.destination}</span>
              </div>
              <div className="flex justify-between gap-2">
                <span className="text-sec">Policy epoch</span>
                <span className="tabular-nums">{pendingApproval.review.binding.policyEpoch}</span>
              </div>
              <div className="flex justify-between gap-2">
                <span className="text-sec">Approval digest</span>
                <span className="font-mono-cloak">
                  {shortMiddleAddress(pendingApproval.review.bindingSha256, 16, 8)}
                </span>
              </div>
            </SubtlePanel>
            <div className="flex items-start gap-2 text-[12px] text-sec">
              <Shield aria-hidden="true" className="mt-0.5 h-4 w-4 shrink-0" />
              <p>{pendingApproval.review.privilegeNotice}</p>
            </div>
            <ConfirmActionBar
              confirmLabel="Approve & Execute"
              busyLabel="Running…"
              busy={actionBusy !== null}
              onCancel={() => setPendingApproval(null)}
              onConfirm={() => void confirmApproval()}
            />
          </div>
        </Modal>
      )}
    </div>
  );
}
