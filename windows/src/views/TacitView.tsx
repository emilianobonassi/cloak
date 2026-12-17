import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Activity,
  Cpu,
  FileSearch,
  FolderOpen,
  Play,
  RefreshCw,
  ShieldAlert,
  ShieldCheck,
  Sparkles,
  Square,
  Trash2,
} from "lucide-react";
import { Disclosure, SegmentedControl, StatusPill } from "../components/Controls";
import { IntegrationLogo } from "../components/ProviderLogos";
import {
  AlertBanner,
  CopyButton,
  MetricStrip,
  SectionCard,
  SubtlePanel,
  TechnicalErrorBanner,
} from "../components/primitives";
import { cloakIpc, pickLocalFile } from "../lib/ipc";
import { errText, formatInt } from "../lib/format";
import {
  OP_KIND_LABELS,
  TACIT_ASSETS,
  VANITY_SCHEMES,
  computePqAuditBlockers,
  computeProverBlockers,
  filterRecoveredNotes,
  isNetworkBlockedForTacit,
  isNonZeroAddressHex,
  isNonZeroBytes32Hex,
  isValidSha256Hex,
  normalizeSha256Hex,
  shortHex,
  type PqCoverageReportDto,
  type StarfishArchiveReportDto,
  type StarfishJournalViewDto,
  type StarfishLiveSnapshotDto,
  type StarfishOpKind,
  type StarfishOpPhase,
  type TacitAsset,
  type TacitHostStatusDto,
  type TacitRegistrySnapshotDto,
  type VanityBatchResultDto,
  type VanitySchemeKind,
} from "../lib/tacit";
import type { SecurityProfile } from "../types/cloak";

type TacitTab = "starfish" | "swarm" | "pqJournal";

const TAB_OPTIONS: Array<{ value: TacitTab; label: string }> = [
  { value: "starfish", label: "STARFISH V2 & Recovery" },
  { value: "swarm", label: "Swarm & Vanity" },
  { value: "pqJournal", label: "PQ Backup & Journal" },
];

const OP_KIND_OPTIONS: StarfishOpKind[] = [
  "starfishDeposit",
  "starfishPrivateSend",
  "starfishExit",
  "starfishSuccessorMigration",
  "erc8810BackupRegister",
  "proverLocalLaunch",
  "proverPoolMiningLaunch",
];

function phaseTone(phase: StarfishOpPhase): "green" | "amber" | "red" | "neutral" {
  if (phase === "confirmed" || phase === "executed") {
    return "green";
  }
  if (phase === "stalePosture" || phase === "failed") {
    return "red";
  }
  if (phase === "awaitingExecution" || phase === "submitted" || phase === "staged") {
    return "amber";
  }
  return "neutral";
}

function BlockerList({ title, items }: { title: string; items: string[] }) {
  if (items.length === 0) {
    return null;
  }
  return (
    <SubtlePanel className="space-y-1 text-[11.5px] text-sec">
      <p className="font-semibold text-ink">{title}</p>
      <ul className="list-disc space-y-0.5 ps-4">
        {items.map((item) => (
          <li key={item} className="break-words">{item}</li>
        ))}
      </ul>
    </SubtlePanel>
  );
}

export function TacitView({
  securityProfile,
  offlineSessionEnforced,
  torRunning,
  onStartTor,
  onOpenGeneral,
  onAnnounce,
}: {
  securityProfile: SecurityProfile;
  offlineSessionEnforced: boolean;
  torRunning: boolean;
  onStartTor?: () => void;
  onOpenGeneral: () => void;
  onAnnounce: (msg: string) => void;
}) {
  const [tab, setTab] = useState<TacitTab>("starfish");
  const [registry, setRegistry] = useState<TacitRegistrySnapshotDto | null>(null);
  const [host, setHost] = useState<TacitHostStatusDto | null>(null);
  const [liveSnap, setLiveSnap] = useState<StarfishLiveSnapshotDto | null>(null);
  const [liveBusy, setLiveBusy] = useState(false);
  const [liveError, setLiveError] = useState<string | null>(null);

  const [archiveText, setArchiveText] = useState("");
  const [archiveReport, setArchiveReport] = useState<StarfishArchiveReportDto | null>(null);
  const [archiveBusy, setArchiveBusy] = useState(false);
  const [archiveError, setArchiveError] = useState<string | null>(null);
  const [noteFilter, setNoteFilter] = useState("");
  const [contractsOpen, setContractsOpen] = useState(false);

  const [proverPath, setProverPath] = useState("");
  const [proverSha, setProverSha] = useState("");
  const [poolMiningOptIn, setPoolMiningOptIn] = useState(false);
  const [payoutAddress, setPayoutAddress] = useState("");
  const [proverHealth, setProverHealth] = useState<string | null>(null);
  const [proverBusy, setProverBusy] = useState(false);
  const [proverError, setProverError] = useState<string | null>(null);

  const [vanityScheme, setVanityScheme] = useState<VanitySchemeKind>("tacit_create3");
  const [vanityDeployer, setVanityDeployer] = useState("");
  const [vanityCodeHash, setVanityCodeHash] = useState("");
  const [vanityRunning, setVanityRunning] = useState(false);
  const [vanityTotal, setVanityTotal] = useState(0);
  const [vanityBest, setVanityBest] = useState<VanityBatchResultDto | null>(null);
  const [vanityError, setVanityError] = useState<string | null>(null);

  const [pqAddress, setPqAddress] = useState("");
  const [pqBusy, setPqBusy] = useState(false);
  const [pqReport, setPqReport] = useState<PqCoverageReportDto | null>(null);
  const [pqError, setPqError] = useState<string | null>(null);

  const [stageKind, setStageKind] = useState<StarfishOpKind>("starfishExit");
  const [stageAsset, setStageAsset] = useState<TacitAsset>("ETH");
  const [stageAmount, setStageAmount] = useState("");
  const [stageDest, setStageDest] = useState("");
  const [stageMemo, setStageMemo] = useState("");
  const [opTxDrafts, setOpTxDrafts] = useState<Record<string, string>>({});
  const [journalBusy, setJournalBusy] = useState(false);
  const [journalError, setJournalError] = useState<string | null>(null);

  const mountedRef = useRef(true);
  const hostSeqRef = useRef(0);
  const archiveSeqRef = useRef(0);
  const proverSeqRef = useRef(0);
  const journalSeqRef = useRef(0);
  const liveSeqRef = useRef(0);
  const liveReqIdRef = useRef<string | null>(null);
  const pqSeqRef = useRef(0);
  const pqReqIdRef = useRef<string | null>(null);
  const vanityStopRef = useRef(false);

  const effectiveProfile = offlineSessionEnforced ? "localOnly" : securityProfile;
  const networkBlocked = isNetworkBlockedForTacit(effectiveProfile, offlineSessionEnforced);
  const clearnetAllowed = !networkBlocked && effectiveProfile === "privateCloud";
  const effectiveTorRunning = torRunning || Boolean(host?.torRunning);

  const journalView: StarfishJournalViewDto | null = host?.journalView ?? null;
  const activeSnap = liveSnap ?? journalView?.journal.lastLiveSnapshot ?? null;
  const recoveredNotes = journalView?.journal.notes ?? [];
  const filteredNotes = useMemo(
    () => filterRecoveredNotes(recoveredNotes, noteFilter),
    [recoveredNotes, noteFilter],
  );
  const operations = journalView?.journal.operations ?? [];
  const matchingProverOp = useMemo(() => {
    if (!isValidSha256Hex(proverSha)) {
      return null;
    }
    const wantSha = normalizeSha256Hex(proverSha);
    const wantKind: StarfishOpKind = poolMiningOptIn
      ? "proverPoolMiningLaunch"
      : "proverLocalLaunch";
    const wantDest = poolMiningOptIn ? payoutAddress.trim().toLowerCase() : "tacit-local-prover";
    return (
      operations.find(
        (op) =>
          op.kind === wantKind &&
          (op.phase === "staged" || op.phase === "awaitingExecution") &&
          !op.needsReconcileOnReopen &&
          (op.binarySha256 ?? "").toLowerCase() === wantSha &&
          op.destination.toLowerCase() === wantDest,
      ) ?? null
    );
  }, [operations, poolMiningOptIn, payoutAddress, proverSha]);

  const refreshHost = useCallback(async () => {
    const seq = hostSeqRef.current + 1;
    hostSeqRef.current = seq;
    try {
      const next = await cloakIpc.tacitAction<TacitHostStatusDto>("host_status");
      if (mountedRef.current && hostSeqRef.current === seq) {
        setHost(next);
      }
    } catch {
      // Non-fatal in browser preview outside Tauri.
    }
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    void cloakIpc
      .tacitAction<TacitRegistrySnapshotDto>("registry")
      .then((reg) => {
        if (mountedRef.current) {
          setRegistry(reg);
        }
      })
      .catch(() => {});
    void refreshHost();
    return () => {
      mountedRef.current = false;
      vanityStopRef.current = true;
      if (liveReqIdRef.current) {
        void cloakIpc.tacitAction("cancel", { requestId: liveReqIdRef.current }).catch(() => {});
      }
      if (pqReqIdRef.current) {
        void cloakIpc.tacitAction("cancel", { requestId: pqReqIdRef.current }).catch(() => {});
      }
    };
  }, [refreshHost]);

  useEffect(() => {
    void refreshHost();
    if (!networkBlocked) {
      setLiveError(null);
      setPqError(null);
      setProverError(null);
    }
  }, [effectiveProfile, offlineSessionEnforced, torRunning, networkBlocked, refreshHost]);

  const handleFetchLive = async () => {
    const seq = liveSeqRef.current + 1;
    liveSeqRef.current = seq;
    const requestId = `win-starfish-live-${Date.now()}-${seq}`;
    liveReqIdRef.current = requestId;
    setLiveBusy(true);
    setLiveError(null);
    try {
      const res = await cloakIpc.tacitAction<{
        snapshot: StarfishLiveSnapshotDto;
        journalView: StarfishJournalViewDto;
      }>("live_status", { requestId });
      if (!mountedRef.current || liveSeqRef.current !== seq) {
        return;
      }
      setLiveSnap(res.snapshot);
      setHost((prev) => (prev ? { ...prev, journalView: res.journalView } : prev));
      onAnnounce(`STARFISH V2 block #${formatInt(res.snapshot.height)} synced over Tor`);
    } catch (err) {
      if (mountedRef.current && liveSeqRef.current === seq) {
        setLiveError(errText(err));
      }
    } finally {
      if (mountedRef.current && liveSeqRef.current === seq) {
        setLiveBusy(false);
        liveReqIdRef.current = null;
      }
    }
  };

  const handleCancelLive = () => {
    liveSeqRef.current += 1;
    if (liveReqIdRef.current) {
      void cloakIpc.tacitAction("cancel", { requestId: liveReqIdRef.current }).catch(() => {});
      liveReqIdRef.current = null;
    }
    setLiveBusy(false);
  };

  const handleVerifyArchiveText = async () => {
    if (!archiveText.trim()) {
      return;
    }
    const seq = archiveSeqRef.current + 1;
    archiveSeqRef.current = seq;
    setArchiveBusy(true);
    setArchiveError(null);
    try {
      const res = await cloakIpc.tacitAction<{
        report: StarfishArchiveReportDto;
        newlyAdded: number;
        view: StarfishJournalViewDto;
      }>("journal_ingest_archive", { rawJson: archiveText });
      if (!mountedRef.current || archiveSeqRef.current !== seq) {
        return;
      }
      setArchiveReport(res.report);
      setHost((prev) => (prev ? { ...prev, journalView: res.view } : prev));
      onAnnounce(`Verified archive (${res.newlyAdded} new bookmark(s) saved offline)`);
    } catch (err) {
      if (mountedRef.current && archiveSeqRef.current === seq) {
        setArchiveError(errText(err));
      }
    } finally {
      if (mountedRef.current && archiveSeqRef.current === seq) {
        setArchiveBusy(false);
      }
    }
  };

  const handlePickArchiveFile = async () => {
    const picked = await pickLocalFile("Open public STARFISH V2 archive (.json)", ["json"]);
    if (!picked || !mountedRef.current) {
      return;
    }
    const seq = archiveSeqRef.current + 1;
    archiveSeqRef.current = seq;
    setArchiveBusy(true);
    setArchiveError(null);
    try {
      const res = await cloakIpc.tacitAction<{
        report: StarfishArchiveReportDto;
        newlyAdded: number;
        journalView: StarfishJournalViewDto;
      }>("verify_archive_file", { path: picked, saveToJournal: true });
      if (!mountedRef.current || archiveSeqRef.current !== seq) {
        return;
      }
      setArchiveReport(res.report);
      setHost((prev) => (prev ? { ...prev, journalView: res.journalView } : prev));
      onAnnounce(`Verified file (${res.newlyAdded} new bookmark(s) saved offline)`);
    } catch (err) {
      if (mountedRef.current && archiveSeqRef.current === seq) {
        setArchiveError(errText(err));
      }
    } finally {
      if (mountedRef.current && archiveSeqRef.current === seq) {
        setArchiveBusy(false);
      }
    }
  };

  const handleRemoveNote = async (bookmark: string) => {
    const seq = archiveSeqRef.current + 1;
    archiveSeqRef.current = seq;
    try {
      const view = await cloakIpc.tacitAction<StarfishJournalViewDto>("journal_remove_note", {
        bookmark,
      });
      if (mountedRef.current && archiveSeqRef.current === seq) {
        setHost((prev) => (prev ? { ...prev, journalView: view } : prev));
      }
    } catch (err) {
      if (mountedRef.current && archiveSeqRef.current === seq) {
        setArchiveError(errText(err));
      }
    }
  };

  const handlePickProver = async () => {
    const picked = await pickLocalFile("Select local tacit-prover binary");
    if (picked && mountedRef.current) {
      setProverPath(picked);
      setProverError(null);
    }
  };

  const handleProbeProver = async () => {
    const seq = proverSeqRef.current + 1;
    proverSeqRef.current = seq;
    setProverBusy(true);
    setProverError(null);
    try {
      const res = await cloakIpc.tacitAction<{ healthy: boolean; summary: string }>(
        "prover_health",
      );
      if (mountedRef.current && proverSeqRef.current === seq) {
        setProverHealth(res.healthy ? `Healthy · ${res.summary}` : `Unhealthy · ${res.summary}`);
      }
    } catch (err) {
      if (mountedRef.current && proverSeqRef.current === seq) {
        setProverHealth(null);
        setProverError(errText(err));
      }
    } finally {
      if (mountedRef.current && proverSeqRef.current === seq) {
        setProverBusy(false);
      }
    }
  };

  const handleStartProver = async () => {
    const seq = proverSeqRef.current + 1;
    proverSeqRef.current = seq;
    setProverBusy(true);
    setProverError(null);
    try {
      const status = await cloakIpc.tacitAction<TacitHostStatusDto["proverStatus"]>(
        "prover_start",
        {
          binaryPath: proverPath.trim(),
          expectedSha256: normalizeSha256Hex(proverSha),
          poolMiningOptIn,
          payoutAddress: poolMiningOptIn ? payoutAddress.trim() : null,
          approvalOpId: matchingProverOp?.opId ?? null,
        },
      );
      if (mountedRef.current && proverSeqRef.current === seq) {
        setHost((prev) => (prev ? { ...prev, proverStatus: status } : prev));
        onAnnounce("Started managed tacit-prover");
        void refreshHost();
      }
    } catch (err) {
      if (mountedRef.current && proverSeqRef.current === seq) {
        setProverError(errText(err));
      }
    } finally {
      if (mountedRef.current && proverSeqRef.current === seq) {
        setProverBusy(false);
      }
    }
  };

  const handleStopProver = async () => {
    const seq = proverSeqRef.current + 1;
    proverSeqRef.current = seq;
    setProverBusy(true);
    setProverError(null);
    try {
      const status = await cloakIpc.tacitAction<TacitHostStatusDto["proverStatus"]>("prover_stop");
      if (mountedRef.current && proverSeqRef.current === seq) {
        setHost((prev) => (prev ? { ...prev, proverStatus: status } : prev));
        onAnnounce("Stopped tacit-prover");
      }
    } catch (err) {
      if (mountedRef.current && proverSeqRef.current === seq) {
        setProverError(errText(err));
      }
    } finally {
      if (mountedRef.current && proverSeqRef.current === seq) {
        setProverBusy(false);
      }
    }
  };

  const handleStartVanity = async () => {
    const schemeMeta = VANITY_SCHEMES.find((s) => s.id === vanityScheme);
    if (vanityDeployer.trim() && !isNonZeroAddressHex(vanityDeployer)) {
      setVanityError("Enter a valid non-zero 42-character 0x deployer address.");
      return;
    }
    if (schemeMeta?.needsDeployer && !vanityDeployer.trim()) {
      setVanityError("Enter your deployer wallet address for Direct Ethereum Deployer mode.");
      return;
    }
    if (schemeMeta?.needsCodeHash && !isNonZeroBytes32Hex(vanityCodeHash)) {
      setVanityError("Enter a non-zero 32-byte contract code hash (0x followed by 64 hex chars).");
      return;
    }
    setVanityError(null);
    setVanityRunning(true);
    vanityStopRef.current = false;
    let nextNonce = vanityBest?.nextNonce ?? Math.floor(Math.random() * 1_000_000_000);
    let total = vanityTotal;
    let best = vanityBest;

    try {
      while (!vanityStopRef.current && mountedRef.current) {
        const res = await cloakIpc.tacitAction<VanityBatchResultDto>("mine_vanity_batch", {
          scheme: vanityScheme,
          deployer: vanityDeployer.trim() || null,
          initCodeHash: schemeMeta?.needsCodeHash ? vanityCodeHash.trim() : null,
          chainId: 1,
          startNonce: nextNonce,
          iterations: 50_000,
        });
        if (!mountedRef.current) {
          break;
        }
        nextNonce = res.nextNonce;
        total += res.iterationsRun;
        if (
          !best ||
          res.leadingZeroBits > best.leadingZeroBits ||
          (res.leadingZeroBits === best.leadingZeroBits &&
            res.totalZeroBytes > best.totalZeroBytes)
        ) {
          best = res;
        }
        setVanityTotal(total);
        setVanityBest(best);
      }
    } catch (err) {
      if (mountedRef.current) {
        setVanityError(errText(err));
      }
    } finally {
      if (mountedRef.current) {
        setVanityRunning(false);
      }
    }
  };

  const handleCheckPq = async () => {
    const seq = pqSeqRef.current + 1;
    pqSeqRef.current = seq;
    const requestId = `win-pq-check-${Date.now()}-${seq}`;
    pqReqIdRef.current = requestId;
    setPqBusy(true);
    setPqError(null);
    try {
      const report = await cloakIpc.tacitAction<PqCoverageReportDto>("pq_coverage", {
        account: pqAddress.trim(),
        requestId,
      });
      if (mountedRef.current && pqSeqRef.current === seq) {
        setPqReport(report);
        onAnnounce(`Checked post-quantum backup across ${report.totalChains} chains over Tor`);
      }
    } catch (err) {
      if (mountedRef.current && pqSeqRef.current === seq) {
        setPqError(errText(err));
      }
    } finally {
      if (mountedRef.current && pqSeqRef.current === seq) {
        setPqBusy(false);
        pqReqIdRef.current = null;
      }
    }
  };

  const handleStageOp = async () => {
    const seq = journalSeqRef.current + 1;
    journalSeqRef.current = seq;
    setJournalBusy(true);
    setJournalError(null);
    const isProverOp = stageKind === "proverLocalLaunch" || stageKind === "proverPoolMiningLaunch";
    try {
      const res = await cloakIpc.tacitAction<{ view: StarfishJournalViewDto }>(
        "journal_stage_op",
        {
          kind: stageKind,
          asset: stageAsset,
          amountHuman: stageAmount.trim(),
          destination: stageDest.trim(),
          memo: stageMemo.trim(),
          binarySha256: isProverOp && proverSha.trim() ? normalizeSha256Hex(proverSha) : null,
        },
      );
      if (mountedRef.current && journalSeqRef.current === seq) {
        setHost((prev) => (prev ? { ...prev, journalView: res.view } : prev));
        setStageAmount("");
        setStageMemo("");
        onAnnounce(`Staged ${OP_KIND_LABELS[stageKind]} bound to live PolicyEpoch`);
      }
    } catch (err) {
      if (mountedRef.current && journalSeqRef.current === seq) {
        setJournalError(errText(err));
      }
    } finally {
      if (mountedRef.current && journalSeqRef.current === seq) {
        setJournalBusy(false);
      }
    }
  };

  const handleRevalidateOp = async (opId: string) => {
    const seq = journalSeqRef.current + 1;
    journalSeqRef.current = seq;
    setJournalBusy(true);
    setJournalError(null);
    try {
      const res = await cloakIpc.tacitAction<{ view: StarfishJournalViewDto }>(
        "journal_revalidate_op",
        { opId },
      );
      if (mountedRef.current && journalSeqRef.current === seq) {
        setHost((prev) => (prev ? { ...prev, journalView: res.view } : prev));
        onAnnounce("Approval posture verified against live PolicyEpoch");
      }
    } catch (err) {
      if (mountedRef.current && journalSeqRef.current === seq) {
        setJournalError(errText(err));
        void refreshHost();
      }
    } finally {
      if (mountedRef.current && journalSeqRef.current === seq) {
        setJournalBusy(false);
      }
    }
  };

  const handleResolveOp = async (
    opId: string,
    targetPhase: StarfishOpPhase,
    txHash?: string,
  ) => {
    const seq = journalSeqRef.current + 1;
    journalSeqRef.current = seq;
    setJournalBusy(true);
    setJournalError(null);
    try {
      const res = await cloakIpc.tacitAction<{ view: StarfishJournalViewDto }>(
        "journal_resolve_op",
        { opId, targetPhase, txHash: txHash?.trim() || null },
      );
      if (mountedRef.current && journalSeqRef.current === seq) {
        setHost((prev) => (prev ? { ...prev, journalView: res.view } : prev));
      }
    } catch (err) {
      if (mountedRef.current && journalSeqRef.current === seq) {
        setJournalError(errText(err));
      }
    } finally {
      if (mountedRef.current && journalSeqRef.current === seq) {
        setJournalBusy(false);
      }
    }
  };

  const handleReconcile = async () => {
    const seq = journalSeqRef.current + 1;
    journalSeqRef.current = seq;
    setJournalBusy(true);
    setJournalError(null);
    try {
      const res = await cloakIpc.tacitAction<{
        view: StarfishJournalViewDto;
        reconciledCount: number;
      }>("journal_reconcile");
      if (mountedRef.current && journalSeqRef.current === seq) {
        setHost((prev) => (prev ? { ...prev, journalView: res.view } : prev));
        onAnnounce(`Checked ${res.reconciledCount} operation(s) against live posture`);
      }
    } catch (err) {
      if (mountedRef.current && journalSeqRef.current === seq) {
        setJournalError(errText(err));
      }
    } finally {
      if (mountedRef.current && journalSeqRef.current === seq) {
        setJournalBusy(false);
      }
    }
  };

  const proverBlockers = computeProverBlockers({
    binaryPath: proverPath,
    expectedSha256: proverSha,
    networkBlocked,
    clearnetAllowed,
    poolMiningOptIn,
    payoutAddress,
    hasApprovalOp: Boolean(matchingProverOp),
  });
  const pqBlockers = computePqAuditBlockers({
    networkBlocked,
    torRunning: effectiveTorRunning,
    address: pqAddress,
  });
  const selectedScheme = VANITY_SCHEMES.find((s) => s.id === vanityScheme) ?? VANITY_SCHEMES[0];

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex min-w-0 items-center gap-2.5">
          <IntegrationLogo id="tacit" className="h-6 w-6 shrink-0" />
          <div className="min-w-0">
            <h2 className="text-[16px] font-semibold tracking-tight text-ink">
              Tacit · STARFISH V2
            </h2>
            <p className="text-[12px] text-sec">
              Post-quantum hash + curve privacy pool over Tor, offline note recovery, and managed proving.
            </p>
          </div>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <StatusPill tone={networkBlocked ? "red" : effectiveTorRunning ? "green" : "amber"}>
            {networkBlocked
              ? "Offline Locked"
              : effectiveTorRunning
                ? "Tor Active"
                : "Tor Stopped"}
          </StatusPill>
          {journalView?.livePolicyEpoch != null && (
            <StatusPill tone="neutral">Epoch #{journalView.livePolicyEpoch}</StatusPill>
          )}
        </div>
      </div>

      <SegmentedControl ariaLabel="Tacit sections" value={tab} onChange={setTab} options={TAB_OPTIONS} />

      {networkBlocked && (
        <AlertBanner
          tone="warn"
          title="Network reads are paused in Local only / Offline mode"
          actions={
            <button type="button" className="cloak-btn-secondary" onClick={onOpenGeneral}>
              Security Settings
            </button>
          }
        >
          <p className="text-sec">
            Offline archive verification and gas-saving vanity address mining still work locally.
          </p>
        </AlertBanner>
      )}

      {!networkBlocked && !effectiveTorRunning && (
        <AlertBanner
          tone="info"
          title="Start Tor for live STARFISH V2 & post-quantum backup reads"
          actions={
            onStartTor && (
              <button type="button" className="cloak-btn-primary" onClick={onStartTor}>
                Start Tor
              </button>
            )
          }
        >
          <p className="text-sec">
            Cloak never sends Ethereum RPC queries over clearnet for Tacit or ERC-8810 checks.
          </p>
        </AlertBanner>
      )}

      {tab === "starfish" && (
        <div className="space-y-4">
          <SectionCard
            title="Live STARFISH V2 Pool Status"
            subtitle="Reads TacitBlocksV2 and TacitSeatsV2 directly over Cloak's isolated Tor transport."
            icon={<Activity aria-hidden="true" className="h-4 w-4 text-sec" />}
            actions={
              <div className="flex flex-wrap items-center gap-2">
                {liveBusy ? (
                  <button type="button" className="cloak-btn-secondary" onClick={handleCancelLive}>
                    Cancel
                  </button>
                ) : (
                  <button
                    type="button"
                    className="cloak-btn-primary inline-flex items-center gap-1.5"
                    disabled={networkBlocked || !effectiveTorRunning}
                    onClick={() => void handleFetchLive()}
                  >
                    <RefreshCw aria-hidden="true" className="h-3.5 w-3.5" />
                    Fetch Live via Tor
                  </button>
                )}
              </div>
            }
          >
            <TechnicalErrorBanner error={liveError} />

            {journalView?.recoveryAdvisory && (
              <AlertBanner
                tone={
                  journalView.recoveryAdvisory.severity === "critical"
                    ? "err"
                    : journalView.recoveryAdvisory.severity === "warn"
                      ? "warn"
                      : "ok"
                }
                title={journalView.recoveryAdvisory.headline}
              >
                <p className="text-sec">{journalView.recoveryAdvisory.nextStep}</p>
              </AlertBanner>
            )}

            {activeSnap ? (
              <div className="space-y-3">
                <MetricStrip
                  items={[
                    { label: "Block Height", value: `#${formatInt(activeSnap.height)}`, mono: true },
                    {
                      label: "Pending Queue",
                      value: formatInt(activeSnap.pendingQueue),
                      tone: activeSnap.backlogged ? "warn" : "ok",
                    },
                    {
                      label: "Proof Verifiers",
                      value: `${activeSnap.zirenActive ? "Ziren" : "Off"} + ${activeSnap.sp1Active ? "SP1" : "Off"}`,
                      tone: activeSnap.zirenActive && activeSnap.sp1Active ? "ok" : "warn",
                    },
                    {
                      label: "Staked Seats",
                      value: `${formatInt(activeSnap.stakedSeats)} / ${formatInt(activeSnap.totalDrawSeats)}`,
                      sub: activeSnap.houseRetired ? "House retired" : activeSnap.currentLeader,
                    },
                  ]}
                />

                <div className="grid gap-2.5 sm:grid-cols-2">
                  {activeSnap.pools.map((pool) => (
                    <SubtlePanel key={pool.symbol} className="space-y-1.5">
                      <div className="flex flex-wrap items-baseline justify-between gap-2">
                        <span className="text-[13px] font-semibold text-ink">{pool.symbol}</span>
                        <span className="font-mono-cloak text-[12px] text-sec">
                          {pool.poolFormatted} / {pool.capFormatted}
                        </span>
                      </div>
                      <div className="flex flex-wrap items-center justify-between gap-2 text-[11.5px]">
                        <span className="text-sec">Share {pool.sharePriceFormatted}</span>
                        <span className={pool.yieldFormatted.startsWith("+") ? "text-ok font-medium" : "text-sec"}>
                          Yield {pool.yieldFormatted}
                        </span>
                      </div>
                      {pool.utilizationBps != null && (
                        <div className="h-1.5 w-full overflow-hidden rounded-full bg-hairline">
                          <div
                            className={`h-full rounded-full ${pool.utilizationBps >= 9500 ? "bg-amber-500" : "bg-blue-500"}`}
                            style={{ width: `${Math.min(100, pool.utilizationBps / 100)}%` }}
                          />
                        </div>
                      )}
                    </SubtlePanel>
                  ))}
                </div>
              </div>
            ) : (
              <p className="text-[12px] text-sec">
                Click Fetch Live via Tor to inspect ETH, TAC, DAI, and wstETH caps, compounding share yield, and active proof legs.
              </p>
            )}
          </SectionCard>

          <SectionCard
            title="Offline Archive Verifier & Recovered Bookmark Vault"
            subtitle={
              "Verifies public STARFISH V2 migration archives offline "
              + "(SHA-256 commitments + state chain) and joins bookmarks with live pool yield."
            }
            icon={<FileSearch aria-hidden="true" className="h-4 w-4 text-sec" />}
            badge={<StatusPill tone="neutral">{recoveredNotes.length} saved</StatusPill>}
            actions={
              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  className="cloak-btn-secondary inline-flex items-center gap-1.5"
                  disabled={archiveBusy}
                  onClick={() => void handlePickArchiveFile()}
                >
                  <FolderOpen aria-hidden="true" className="h-3.5 w-3.5" />
                  Open JSON File…
                </button>
                <button
                  type="button"
                  className="cloak-btn-primary"
                  disabled={archiveBusy || !archiveText.trim()}
                  onClick={() => void handleVerifyArchiveText()}
                >
                  {archiveBusy ? "Verifying…" : "Verify & Save"}
                </button>
              </div>
            }
          >
            <textarea
              value={archiveText}
              onChange={(e) => setArchiveText(e.target.value)}
              rows={3}
              placeholder="Paste public STARFISH archive JSON (up to 1 MiB) or use Open JSON File…"
              className="cloak-input font-mono-cloak w-full text-[11.5px]"
            />
            <TechnicalErrorBanner error={archiveError} />
            {archiveReport && (
              <p className="text-[12px] text-ok">
                Verified {archiveReport.example ? "example" : "mainnet"} archive ·{" "}
                {formatInt(archiveReport.blockCount)} block(s) ·{" "}
                {formatInt(archiveReport.moves.length)} move(s). (ZK proof legs are not verified
                offline.)
              </p>
            )}

            {recoveredNotes.length > 0 && (
              <div className="space-y-2">
                <input
                  type="search"
                  value={noteFilter}
                  onChange={(e) => setNoteFilter(e.target.value)}
                  placeholder="Filter saved bookmarks by hash, destination, or asset…"
                  className="cloak-input w-full text-[12px]"
                />
                <div className="max-h-[340px] space-y-2 overflow-y-auto pe-1">
                  {filteredNotes.length === 0 ? (
                    <p className="text-[12px] text-sec">No saved bookmarks match “{noteFilter}”.</p>
                  ) : (
                    filteredNotes.map((note) => {
                      const vals = journalView?.valuationsByBookmark[note.bookmark] ?? [];
                      return (
                        <SubtlePanel key={note.bookmark} className="space-y-1.5">
                          <div className="flex flex-wrap items-center justify-between gap-2">
                            <span className="text-[12px] font-semibold text-ink tabular-nums">
                              Block #{formatInt(note.block)} · Move #{formatInt(note.position)}
                            </span>
                            <div className="flex flex-wrap items-center gap-1.5">
                              <CopyButton value={note.bookmark} label="Copy bookmark" />
                              <button
                                type="button"
                                className="cloak-btn-secondary px-2 py-0.5 text-[11px]"
                                aria-label={`Remove bookmark ${shortHex(note.bookmark)}`}
                                onClick={() => void handleRemoveNote(note.bookmark)}
                              >
                                <Trash2 aria-hidden="true" className="h-3 w-3" />
                              </button>
                            </div>
                          </div>
                          <p className="font-mono-cloak text-[11px] text-sec break-all">
                            Dest: {note.destination}
                          </p>
                          {vals.length > 0 ? (
                            <div className="flex flex-wrap gap-2 text-[11.5px]">
                              {vals.map((v) => (
                                <span
                                  key={`${note.bookmark}-${v.asset}`}
                                  className="rounded bg-card px-2 py-0.5 font-mono-cloak text-ink border border-hairline"
                                >
                                  Est. {v.estimatedAssetFormatted} ({v.liveYieldFormatted})
                                </span>
                              ))}
                            </div>
                          ) : (
                            <p className="font-mono-cloak text-[11px] text-sec">
                              {Object.entries(note.totals)
                                .map(([k, v]) => `${k}: ${v} units`)
                                .join(" · ")}
                            </p>
                          )}
                        </SubtlePanel>
                      );
                    })
                  )}
                </div>
              </div>
            )}
          </SectionCard>

          {registry && (
            <SectionCard title="Pinned Mainnet Contracts & Quantum Status">
              <p className="text-[12px] text-sec">{registry.quantumStatusNotice}</p>
              <Disclosure
                title={`Pinned mainnet contracts (${registry.contracts.length})`}
                open={contractsOpen}
                onToggle={() => setContractsOpen((v) => !v)}
              >
                <div className="max-h-[260px] space-y-1.5 overflow-y-auto pt-2 pe-1">
                  {registry.contracts.map((c) => (
                    <div
                      key={c.address}
                      className={
                        "flex flex-wrap items-center justify-between gap-2 rounded-[6px] "
                        + "border border-hairline px-2.5 py-1.5 text-[11.5px]"
                      }
                    >
                      <div className="min-w-0">
                        <span className="font-medium text-ink">{c.label}</span>
                        <span className="ms-2 text-sec">{c.note}</span>
                      </div>
                      <div className="flex items-center gap-1.5">
                        <span className="font-mono-cloak text-sec">{shortHex(c.address, 8, 6)}</span>
                        <CopyButton value={c.address} label="Copy" />
                      </div>
                    </div>
                  ))}
                </div>
              </Disclosure>
            </SectionCard>
          )}
        </div>
      )}

      {tab === "swarm" && (
        <div className="space-y-4">
          <SectionCard
            title="Managed Local tacit-prover Supervisor"
            subtitle={host?.proverStatus.sandboxSummary ?? "Managed local proving (All modes only)."}
            icon={<Cpu aria-hidden="true" className="h-4 w-4 text-sec" />}
            badge={
              <StatusPill tone={host?.proverStatus.running ? "green" : "neutral"}>
                {host?.proverStatus.running ? `Running (PID ${host.proverStatus.pid})` : "Stopped"}
              </StatusPill>
            }
          >
            <div className="flex flex-wrap gap-2">
              <input
                type="text"
                value={proverPath}
                onChange={(e) => {
                  setProverPath(e.target.value);
                  setProverError(null);
                }}
                placeholder="Path to verified tacit-prover binary…"
                className="cloak-input font-mono-cloak min-w-[200px] flex-1 text-[12px]"
              />
              <button type="button" className="cloak-btn-secondary" onClick={() => void handlePickProver()}>
                Browse…
              </button>
            </div>

            <input
              type="text"
              value={proverSha}
              onChange={(e) => setProverSha(e.target.value)}
              placeholder="Required expected SHA-256 checksum (64 hex chars)"
              className="cloak-input font-mono-cloak w-full text-[12px]"
            />

            <label className="flex items-start gap-2 text-[12px] text-ink cursor-pointer">
              <input
                type="checkbox"
                className="mt-0.5"
                checked={poolMiningOptIn}
                disabled={Boolean(host?.proverStatus.running) || !clearnetAllowed}
                onChange={(e) => {
                  setPoolMiningOptIn(e.target.checked);
                  setProverError(null);
                }}
              />
              <span>
                Connect to remote proof-mining pool (requires All modes + staged approval; leave unchecked for local proving)
              </span>
            </label>

            {poolMiningOptIn && clearnetAllowed && (
              <input
                type="text"
                value={payoutAddress}
                onChange={(e) => setPayoutAddress(e.target.value)}
                placeholder="Ethereum payout address (0x…)"
                className="cloak-input font-mono-cloak w-full text-[12px]"
              />
            )}

            <div className="flex flex-wrap items-center gap-2">
              {host?.proverStatus.running ? (
                <button
                  type="button"
                  className="cloak-btn-secondary inline-flex items-center gap-1.5"
                  disabled={proverBusy}
                  onClick={() => void handleStopProver()}
                >
                  <Square aria-hidden="true" className="h-3.5 w-3.5" />
                  Stop Prover
                </button>
              ) : (
                <button
                  type="button"
                  className="cloak-btn-primary inline-flex items-center gap-1.5"
                  disabled={proverBusy || proverBlockers.length > 0}
                  onClick={() => void handleStartProver()}
                >
                  <Play aria-hidden="true" className="h-3.5 w-3.5" />
                  Start Managed Prover
                </button>
              )}
              <button
                type="button"
                className="cloak-btn-secondary"
                disabled={proverBusy || networkBlocked}
                onClick={() => void handleProbeProver()}
              >
                Check Local Health
              </button>
              {!networkBlocked && !clearnetAllowed && (
                <button
                  type="button"
                  className="cloak-btn-secondary"
                  onClick={onOpenGeneral}
                >
                  Security Settings
                </button>
              )}
            </div>

            {!host?.proverStatus.running && (
              <BlockerList title="To start managed prover:" items={proverBlockers} />
            )}
            {proverHealth && <p className="text-[12px] text-sec">{proverHealth}</p>}
            <TechnicalErrorBanner error={proverError} />

            {host && host.proverStatus.logs.length > 0 && (
              <div
                className={
                  "max-h-44 overflow-y-auto rounded-[8px] border border-hairline "
                  + "bg-subtle p-2.5 font-mono-cloak text-[11px] text-sec space-y-0.5"
                }
              >
                {host.proverStatus.logs.map((line, idx) => (
                  <div key={`${idx}-${line.slice(0, 16)}`} className="break-all">
                    {line}
                  </div>
                ))}
              </div>
            )}
          </SectionCard>

          <SectionCard
            title="Gas-Saving Vanity Address Finder"
            subtitle="Finds leading-zero contract addresses offline to reduce Ethereum calldata gas."
            icon={<Sparkles aria-hidden="true" className="h-4 w-4 text-sec" />}
          >
            <div className="space-y-2">
              <div className="flex flex-wrap gap-1.5">
                {VANITY_SCHEMES.map((s) => (
                  <button
                    key={s.id}
                    type="button"
                    disabled={vanityRunning}
                    onClick={() => {
                      setVanityScheme(s.id);
                      setVanityError(null);
                    }}
                    className={vanityScheme === s.id ? "cloak-btn-primary" : "cloak-btn-secondary"}
                  >
                    {s.label}
                  </button>
                ))}
              </div>
              <p className="text-[12px] text-sec">{selectedScheme.plainSummary}</p>
            </div>

            <input
              type="text"
              value={vanityDeployer}
              disabled={vanityRunning}
              onChange={(e) => setVanityDeployer(e.target.value)}
              placeholder={
                selectedScheme.needsDeployer
                  ? "Deployer wallet address (required 0x…)"
                  : "Deployer wallet address (optional; defaults to Tacit)"
              }
              className="cloak-input font-mono-cloak w-full text-[12px]"
            />

            {selectedScheme.needsCodeHash && (
              <input
                type="text"
                value={vanityCodeHash}
                disabled={vanityRunning}
                onChange={(e) => setVanityCodeHash(e.target.value)}
                placeholder="Contract code hash (32-byte hex: 0x + 64 hex chars)"
                className="cloak-input font-mono-cloak w-full text-[12px]"
              />
            )}

            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-2">
                {vanityRunning ? (
                  <button
                    type="button"
                    className="cloak-btn-secondary"
                    onClick={() => {
                      vanityStopRef.current = true;
                    }}
                  >
                    Stop
                  </button>
                ) : (
                  <button
                    type="button"
                    className="cloak-btn-primary"
                    onClick={() => void handleStartVanity()}
                  >
                    {vanityBest ? "Mine More" : "Start Finder"}
                  </button>
                )}
                {!vanityRunning && vanityBest && (
                  <button
                    type="button"
                    className="cloak-btn-secondary"
                    onClick={() => {
                      setVanityBest(null);
                      setVanityTotal(0);
                    }}
                  >
                    Clear
                  </button>
                )}
              </div>
              {vanityTotal > 0 && (
                <span className="font-mono-cloak text-[11.5px] text-sec">
                  {formatInt(vanityTotal)} addresses checked
                </span>
              )}
            </div>

            <TechnicalErrorBanner error={vanityError} />

            {vanityBest && (
              <SubtlePanel className="space-y-1.5 text-[12px]">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="font-semibold text-ink">Best Predicted Address</span>
                  <span className="text-ok font-medium">
                    {vanityBest.leadingZeroBits} leading zero bits · saves ~{vanityBest.calldataGasSaved} gas
                  </span>
                </div>
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="font-mono-cloak text-ink break-all">{vanityBest.predictedAddress}</span>
                  <CopyButton value={vanityBest.predictedAddress} label="Copy address" />
                </div>
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="font-mono-cloak text-[11px] text-sec break-all">
                    Salt: {vanityBest.salt}
                  </span>
                  <CopyButton value={vanityBest.salt} label="Copy salt" />
                </div>
              </SubtlePanel>
            )}
          </SectionCard>
        </div>
      )}

      {tab === "pqJournal" && (
        <div className="space-y-4">
          <SectionCard
            title="Post-Quantum Wallet Backup Check (ERC-8810)"
            subtitle={
              "Checks whether an Ethereum address has registered an on-chain ML-DSA-44 backup "
              + "across Ethereum, Base, Arbitrum, and OP over Tor."
            }
            icon={<ShieldCheck aria-hidden="true" className="h-4 w-4 text-sec" />}
          >
            <div className="flex flex-wrap gap-2">
              <input
                type="text"
                value={pqAddress}
                onChange={(e) => setPqAddress(e.target.value)}
                placeholder="Paste any 0x Ethereum wallet address…"
                className="cloak-input font-mono-cloak min-w-[200px] flex-1 text-[12px]"
              />
              <button
                type="button"
                className="cloak-btn-primary"
                disabled={pqBusy || pqBlockers.length > 0}
                onClick={() => void handleCheckPq()}
              >
                {pqBusy ? "Checking…" : "Check 4 Chains"}
              </button>
            </div>

            <BlockerList title="To run 4-chain backup check:" items={pqBlockers} />
            <TechnicalErrorBanner error={pqError} />

            {pqReport && (
              <div className="space-y-2.5">
                <div className="flex flex-wrap items-center gap-2">
                  <StatusPill
                    tone={
                      pqReport.protectedCount === pqReport.totalChains
                        ? "green"
                        : pqReport.protectedCount > 0
                          ? "amber"
                          : "neutral"
                    }
                  >
                    {pqReport.protectedCount} / {pqReport.totalChains} Chains Protected
                  </StatusPill>
                  {pqReport.contestedCount > 0 && (
                    <StatusPill tone="red">{pqReport.contestedCount} Contested</StatusPill>
                  )}
                </div>
                <div className="grid gap-2 sm:grid-cols-2">
                  {pqReport.chains.map((chain) => (
                    <SubtlePanel key={chain.chainId} className="space-y-1">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <span className="text-[12.5px] font-semibold text-ink">
                          {chain.chainName} ({chain.accountKind})
                        </span>
                        <StatusPill
                          tone={
                            chain.status === "protected"
                              ? "green"
                              : chain.status === "contested"
                                ? "red"
                                : chain.status === "error"
                                  ? "amber"
                                  : "neutral"
                          }
                        >
                          {chain.status === "protected"
                            ? "Protected"
                            : chain.status === "contested"
                              ? "Contested"
                              : chain.status === "error"
                                ? "RPC Error"
                                : "No Backup"}
                        </StatusPill>
                      </div>
                      {chain.error ? (
                        <p className="text-[11.5px] text-warn break-words">{chain.error}</p>
                      ) : chain.registered ? (
                        <p className="font-mono-cloak text-[11px] text-sec break-all">
                          {chain.algorithm} · {chain.permanent ? "Permanent" : "Rotatable (7d seal)"} · nonce {formatInt(chain.nonce)}
                          {!chain.keyAuthorized ? " · key not authorized" : ""}
                        </p>
                      ) : (
                        <p className="text-[11.5px] text-sec">
                          No post-quantum recovery backup registered yet on {chain.chainName}.
                        </p>
                      )}
                    </SubtlePanel>
                  ))}
                </div>
              </div>
            )}
          </SectionCard>

          <SectionCard
            title="Pre-Broadcast Operation Journal & Interruption Recovery"
            subtitle={
              "Every staged action binds to your live security PolicyEpoch (ApprovalBindingV3) "
              + "and survives app restarts for safe reconciliation."
            }
            icon={<ShieldAlert aria-hidden="true" className="h-4 w-4 text-sec" />}
            actions={
              <button
                type="button"
                className="cloak-btn-secondary"
                disabled={journalBusy}
                onClick={() => void handleReconcile()}
              >
                Reconcile Posture
              </button>
            }
          >
            {journalView && journalView.needsReconcileCount > 0 && (
              <AlertBanner
                tone="warn"
                title={`${journalView.needsReconcileCount} interrupted operation(s) need reconciliation`}
              >
                <p className="text-sec">
                  Verify on-chain status before retrying. Record a confirmed 0x transaction hash or cancel safely.
                </p>
              </AlertBanner>
            )}

            <div className="grid gap-2 sm:grid-cols-2">
              <select
                aria-label="Operation type"
                value={stageKind}
                onChange={(e) => setStageKind(e.target.value as StarfishOpKind)}
                className="cloak-input text-[12px]"
              >
                {OP_KIND_OPTIONS.map((k) => (
                  <option key={k} value={k}>
                    {OP_KIND_LABELS[k]}
                  </option>
                ))}
              </select>
              <select
                aria-label="Asset"
                value={stageAsset}
                onChange={(e) => setStageAsset(e.target.value as TacitAsset)}
                className="cloak-input text-[12px]"
              >
                {TACIT_ASSETS.map((a) => (
                  <option key={a} value={a}>
                    {a}
                  </option>
                ))}
              </select>
              <input
                type="text"
                value={stageAmount}
                onChange={(e) => setStageAmount(e.target.value)}
                placeholder="Amount (e.g. 0.50)"
                className="cloak-input font-mono-cloak text-[12px]"
              />
              <input
                type="text"
                value={stageDest}
                onChange={(e) => setStageDest(e.target.value)}
                placeholder="Destination 0x address (required for exit/backup/pool)"
                className="cloak-input font-mono-cloak text-[12px]"
              />
            </div>
            {(stageKind === "proverLocalLaunch" || stageKind === "proverPoolMiningLaunch") && (
              <input
                type="text"
                value={proverSha}
                onChange={(e) => setProverSha(e.target.value)}
                placeholder="Required tacit-prover SHA-256 checksum (64 hex chars)"
                className="cloak-input font-mono-cloak w-full text-[12px]"
              />
            )}
            <div className="flex flex-wrap gap-2">
              <input
                type="text"
                value={stageMemo}
                onChange={(e) => setStageMemo(e.target.value)}
                placeholder="Optional note (max 120 chars)"
                className="cloak-input min-w-[200px] flex-1 text-[12px]"
              />
              <button
                type="button"
                className="cloak-btn-primary"
                disabled={journalBusy || networkBlocked}
                onClick={() => void handleStageOp()}
              >
                Stage Pre-Broadcast Plan
              </button>
            </div>

            <TechnicalErrorBanner error={journalError} />

            {operations.length > 0 && (
              <div className="max-h-[360px] space-y-2 overflow-y-auto pe-1">
                {operations.map((op) => (
                  <SubtlePanel key={op.opId} className="space-y-1.5">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <span className="text-[12.5px] font-semibold text-ink">
                        {OP_KIND_LABELS[op.kind]} · {op.amountHuman || "0"} {op.asset}
                      </span>
                      <div className="flex flex-wrap items-center gap-1.5">
                        {op.needsReconcileOnReopen && <StatusPill tone="amber">Interrupted</StatusPill>}
                        <StatusPill tone={phaseTone(op.phase)}>{op.phase}</StatusPill>
                      </div>
                    </div>
                    <p className="font-mono-cloak text-[11px] text-sec break-all">
                      Dest: {op.destination} · Epoch #{op.approvalBinding.policyEpoch} · Binding{" "}
                      {shortHex(op.approvalBindingDigest, 12, 6)}
                    </p>
                    {op.errorMessage && (
                      <p className="text-[11.5px] text-err break-words">{op.errorMessage}</p>
                    )}
                    {op.txHash && (
                      <p className="font-mono-cloak text-[11px] text-ok break-all">
                        Tx: {op.txHash}
                      </p>
                    )}
                    {(op.phase === "staged"
                      || op.phase === "awaitingExecution"
                      || op.phase === "submitted") && (
                      <div className="flex flex-wrap items-center gap-2 pt-1">
                        {(op.phase === "staged" || op.phase === "awaitingExecution") && (
                          <button
                            type="button"
                            className="cloak-btn-primary py-1 text-[11.5px]"
                            disabled={journalBusy}
                            onClick={() => void handleRevalidateOp(op.opId)}
                          >
                            Verify Live Posture
                          </button>
                        )}
                        {(op.phase === "awaitingExecution" || op.phase === "submitted") && (
                          <>
                            <input
                              type="text"
                              value={opTxDrafts[op.opId] ?? ""}
                              onChange={(e) =>
                                setOpTxDrafts((prev) => ({ ...prev, [op.opId]: e.target.value }))
                              }
                              placeholder="0x tx hash to confirm…"
                              className="cloak-input font-mono-cloak min-w-[160px] flex-1 py-1 text-[11px]"
                            />
                            <button
                              type="button"
                              className="cloak-btn-secondary py-1 text-[11.5px]"
                              disabled={journalBusy || !(opTxDrafts[op.opId] ?? "").trim()}
                              onClick={() =>
                                void handleResolveOp(op.opId, "confirmed", opTxDrafts[op.opId])
                              }
                            >
                              Mark Confirmed
                            </button>
                          </>
                        )}
                        {(op.phase === "staged" || op.phase === "awaitingExecution") && (
                          <button
                            type="button"
                            className="cloak-btn-secondary py-1 text-[11.5px]"
                            disabled={journalBusy}
                            onClick={() => void handleResolveOp(op.opId, "cancelled")}
                          >
                            Cancel
                          </button>
                        )}
                      </div>
                    )}
                  </SubtlePanel>
                ))}
              </div>
            )}
          </SectionCard>
        </div>
      )}
    </div>
  );
}
