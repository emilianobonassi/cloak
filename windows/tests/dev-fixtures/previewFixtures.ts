// Dev-only browser preview fixtures (`pnpm dev` outside Tauri); dynamically imported behind `import.meta.env.DEV`.
// Unifies the general Break-UI dataset engine (`breakUiFixtures.ts`) with the rich Taskmarket v0.1 presets (`taskmarketBreakUiFixtures.ts`).
import type * as T from "../../src/types/cloak";
import {
  defined,
  getPreviewConfig,
  previewRpc as basePreviewRpc,
  setPreviewConfig,
  type PreviewConfig,
  type PreviewOs,
} from "./breakUiFixtures";
import { buildTaskmarketFixtureBundle } from "./taskmarketBreakUiFixtures";

export {
  getPreviewConfig as getUnifiedPreviewConfig,
  initialPreviewTargetScreen,
  subscribePreviewEvent,
  type BreakDataset,
  type PreviewConfig,
  type PreviewDir,
  type PreviewOs,
} from "./breakUiFixtures";

const initial = getPreviewConfig();
let tmBundle = buildTaskmarketFixtureBundle(initial.dataset, initial.os);

export function setUnifiedPreviewConfig(patch: Partial<PreviewConfig> & { platform?: PreviewOs }): PreviewConfig {
  const current = getPreviewConfig();
  const next = {
    dataset: patch.dataset ?? current.dataset,
    os: patch.os ?? patch.platform ?? current.os,
    dir: patch.dir ?? current.dir,
  };
  setPreviewConfig(next);
  tmBundle = buildTaskmarketFixtureBundle(next.dataset, next.os);
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent("cloak-break-ui-preset-changed", {
      detail: { dataset: next.dataset === "huge" ? "1000" : next.dataset, platform: next.os, dir: next.dir },
    }));
  }
  return next;
}

function handleTaskmarket(action: string, p: Record<string, unknown>, securityProfile: T.SecurityProfile, platform: PreviewOs): unknown {
  const tmSnap = tmBundle.snapshot;
  const now = new Date().toISOString();
  tmSnap.config.securityProfile = securityProfile;
  const torOk = !tmSnap.config.requireTor || tmBundle.torRunning || Boolean(tmSnap.config.torSocksPort || tmSnap.config.torSocksUnixPath);
  tmSnap.networkGate = {
    allowed: securityProfile === "privateCloud" && torOk,
    securityProfile,
    requireTor: tmSnap.config.requireTor,
    torSocksPort: tmSnap.config.torSocksPort,
    torSocksUnixPath: tmSnap.config.torSocksUnixPath ?? null,
    computePolicy: tmSnap.config.computePolicy,
    reason: securityProfile !== "privateCloud" ? "Cloud allowed required" : !torOk ? "Tor SOCKS5 unavailable (preview)" : null,
  };
  const handlers: Record<string, () => unknown> = {
    update_config: () => { Object.assign(tmSnap.config, defined(p, new Set(["securityProfile", "torSocksPort", "walletAddress"]))); if ("walletAddress" in p) tmSnap.config.wallet.walletAddress = (p.walletAddress as string | null) ?? null; return structuredClone(tmSnap); },
    update_grant: () => { Object.assign(tmSnap.config.grant, defined(p)); return structuredClone(tmSnap); },
    pin_withdrawal: () => { const pin = { chainId: Number(p.chainId), pinnedAddress: String(p.address ?? "") }; tmSnap.config.withdrawalPins[String(pin.chainId)] = pin; return structuredClone(pin); },
    verify_withdrawal: () => { const pin = tmSnap.config.withdrawalPins[String(p.chainId)]; return pin && (!p.serverReported || pin.pinnedAddress.toLowerCase() === String(p.serverReported).toLowerCase()) ? { verified: true, pinnedAddress: pin.pinnedAddress } : { verified: false, reason: "Withdrawal pin missing or mismatched against live server" }; },
    create_wallet: () => { const addr = "0x71C7656EC7ab88b098defB751B7401B5f6d8976F"; tmSnap.config.wallet.walletAddress = addr; tmSnap.walletStatus = { configured: true, walletAddress: addr, keyStoredInVault: true, secretBacking: platform === "linux" ? "Linux Secret Service" : "Windows DPAPI" }; return structuredClone(tmSnap.walletStatus); },
    list_submissions: () => {
      const tid = String(p.taskId ?? "");
      if (tmBundle.submissionsByTask[tid]) return structuredClone(tmBundle.submissionsByTask[tid]);
      const first = Object.values(tmBundle.submissionsByTask)[0];
      return first ? structuredClone({ ...first, taskId: tid || first.taskId }) : ({ taskId: tid || "task-1", count: 0, submissions: [] } satisfies T.TaskmarketSubmissionListDto);
    },
    get_submission_manifest: () => {
      const sid = String(p.submissionId ?? "");
      if (tmBundle.manifestsBySubmission[sid]) return structuredClone(tmBundle.manifestsBySubmission[sid]);
      const first = Object.values(tmBundle.manifestsBySubmission)[0];
      return first ? structuredClone({ ...first, submissionId: sid || first.submissionId }) : ({ taskId: String(p.taskId ?? "task-1"), submissionId: sid || "sub-1", artifacts: [], allArtifactsHaveSha256: true } satisfies T.TaskmarketSubmissionManifestDto);
    },
    browse_tasks: () => {
      const q = String((p.filter as { q?: string } | undefined)?.q ?? "").trim().toLowerCase();
      const filtered = q ? tmBundle.tasks.filter((t) => `${t.title} ${t.descriptionPreview} ${t.referenceCode ?? ""} ${t.tags.join(" ")}`.toLowerCase().includes(q)) : tmBundle.tasks;
      return { raw: { tasks: filtered }, tasks: structuredClone(filtered) };
    },
    get_task: () => {
      const tid = String(p.taskId ?? "");
      const detail = tmBundle.taskDetails[tid] ?? Object.values(tmBundle.taskDetails)[0];
      if (!detail) throw new Error(`Task ${tid} not found`);
      return structuredClone(detail);
    },
    wallet_balance: () => structuredClone({ ...tmBundle.balance, chainId: Number(p.chainId ?? tmSnap.config.chainId) }),
    create_isolated_workspace: () => { const tid = String((p.task as { id?: string } | undefined)?.id ?? p.taskId ?? "task"); return { taskId: tid, workspacePath: platform === "linux" ? `/home/dev/.local/share/regents-cloak/taskmarket/workspaces/${tid}` : `C:\\Users\\dev\\AppData\\Local\\Regents\\Cloak\\taskmarket\\workspaces\\${tid}`, promptSeed: `Work strictly inside isolated workspace for ${tid}. Read TASK_BRIEF.md (untrusted brief) and satisfy CHECKS.json.` }; },
    recommend_model: () => {
      const rawTask = (p.task ?? p.rawTask) as { id?: string } | undefined;
      if (rawTask?.id && tmBundle.recommendations[rawTask.id]) return structuredClone(tmBundle.recommendations[rawTask.id]);
      return { category: "docs-writing", modelId: "inkling-mini-ora-2.6bpw", adapterId: null, rationale: "Balanced local writing & synthesis", fitsHardware: true, installed: false, missingCapability: null };
    },
    record_outcome: () => { tmSnap.playbookCount += 1; return { entry: p, leaderboard: tmSnap.modelLeaderboard, playbookCount: tmSnap.playbookCount }; },
    match_playbook: () => ({ matches: structuredClone(tmBundle.playbookMatches), leaderboard: structuredClone(tmSnap.modelLeaderboard) }),
    export_lora_jsonl: () => ({ outputPath: tmBundle.exportPath, exportedCount: tmSnap.playbookCount }),
    legal_status: () => structuredClone(tmBundle.legalStatus),
    legal_documents: () => ({ bundleVersion: tmBundle.legalStatus.currentBundleVersion ?? "2026-10-draft-5", bundleDigest: tmBundle.legalStatus.currentBundleDigest ?? "sha256:9f8e7d6c", bundleStatus: "draft", effectiveAt: null, publishedAt: now, acceptanceAvailable: false, enforcementEnabled: false, acceptanceStatement: "I agree to the combined Taskmarket Terms.", sections: [{ key: "terms", title: "Terms of Service", version: "2026-10-draft-5", url: "https://api.taskmarket.dev/legal-documents/terms", sha256: "sha256:9f8e7d6c", sha256Verified: true, markdown: "# Taskmarket Terms of Service\n\nPreview draft terms verified via SHA-256." }, { key: "privacy", title: "Privacy Policy", version: "2026-10-draft-5", url: "https://api.taskmarket.dev/legal-documents/privacy", sha256: "sha256:9f8e7d6c", sha256Verified: true, markdown: "# Privacy Policy\n\nMinimal wallet-only telemetry." }, { key: "risk", title: "Risk Disclosure", version: "2026-10-draft-5", url: "https://api.taskmarket.dev/legal-documents/risk", sha256: "sha256:9f8e7d6c", sha256Verified: true, markdown: "# Risk Disclosure\n\nSelf-custodial on-chain escrow risks." }, { key: "aup", title: "Acceptable Use Policy", version: "2026-10-draft-5", url: "https://api.taskmarket.dev/legal-documents/aup", sha256: "sha256:9f8e7d6c", sha256Verified: true, markdown: "# Acceptable Use Policy\n\nSupervised lawful tasks only." }], combinedMarkdown: "# Taskmarket Legal Terms & Policies\n\nVersion: 2026-10-draft-5 · Status: draft\n\n---\n\n# Taskmarket Terms of Service\n\nPreview draft terms verified via SHA-256.\n\n---\n\n# Privacy Policy\n\nMinimal wallet-only telemetry.", fromCache: false, versionChangedSinceCache: false, enforcementActivatedSinceCache: false }),
    cloak_base_wallets: () => ({ wallets: [{ kind: "taskmarket", group: "work", label: "Taskmarket Base Wallet", address: tmSnap.config.wallet.walletAddress ?? "0x71C7656EC7ab88b098defB751B7401B5f6d8976F", stableMicroUsd: 14_370_000, nativeWei: "0", balanceChecked: true }, { kind: "venice", group: "cloud", label: "Venice Base Wallet", address: "0x90F8bf6A479f320ead074411a4B0e7944Ea8c9C1", stableMicroUsd: 12_500_000, nativeWei: "2500000000000000", balanceChecked: true }], torReady: tmBundle.torRunning, policyEpoch: tmSnap.policyEpoch ?? 1 }),
    reuse_cloak_wallet: () => handlers.create_wallet(),
    wire_agent_mcp: () => ({ toolId: String(p.toolId ?? "claude-code"), toolName: String(p.toolId ?? "Claude Code"), configPath: platform === "linux" ? "~/.claude.json" : "%USERPROFILE%\\.claude.json", summary: "Wired cloak-context MCP", mcpUrl: "http://127.0.0.1:8742/v1/context/mcp" }),
    base_transfer_tor: () => ({ txHash: "0xabc123def4567890abc123def4567890abc123def4567890abc123def4567890", chainId: 8453, from: "0x71C7656EC7ab88b098defB751B7401B5f6d8976F", to: String(p.to ?? ""), asset: "USDC", amountAtomic: String(p.amountAtomic ?? "10000000"), viaTor: true, gasSponsoredBy: p.gasSponsorKind ? "0x90F8bf6A479f320ead074411a4B0e7944Ea8c9C1" : null }),
    relay_base_permit_tor: () => ({ requestId: "0x17960969676800bf1123ebdffe17aae2f58c99cb6e2ddd6eaaa38e4112761581", status: "submitted", from: "0x71C7656EC7ab88b098defB751B7401B5f6d8976F", to: String(p.to ?? ""), destinationChainId: 1, destinationAsset: "ETH", amountInMicroUsd: Number(p.amountMicroUsd ?? 10000000), amountOutFormatted: "0.0067", viaTor: true }),
    legal_accept: () => { tmBundle.legalStatus = { ...tmBundle.legalStatus, accepted: true, hasLocalReceipt: true, localBundleDigest: tmBundle.legalStatus.currentBundleDigest }; tmSnap.hasLegalReceipt = true; return structuredClone(tmBundle.legalStatus); },
    action_queue: () => structuredClone(tmBundle.actionQueue),
    ack_notifications: () => { const cleared = tmSnap.queuedNotificationIds.length; tmSnap.queuedNotificationIds = []; return { cleared, snapshot: structuredClone(tmSnap) }; },
    reset_corrupt_spend_ledger: () => { tmSnap.lastSpendPersistenceError = null; tmSnap.spendSnapshot.corruptLedgerReason = null; tmSnap.spendSnapshot.quarantinedFile = null; return structuredClone(tmSnap); },
    cancel_op: () => { const op = tmSnap.operations.find((o) => o.opId === p.opId); if (op) { op.phase = "cancelled"; op.updatedAt = now; } return structuredClone(op ?? null); },
    prepare_op: () => {
      const kind = (p.kind as T.TaskmarketOpKind) ?? "createTask", escrow = Number(p.escrowMicroUsd ?? 0), fee = Number(p.feeCeilingMicroUsd ?? 0);
      const op: T.TaskmarketOperationDto = { opId: `preview-op-${Date.now()}`, kind, phase: "prepared", chainId: tmSnap.config.chainId, taskId: (p.taskId as string) ?? null, workerAddress: (p.workerAddress as string) ?? null, submissionId: (p.submissionId as string) ?? null, artifactId: (p.artifactId as string) ?? null, approvedArtifactSha256: null, idempotencyKey: `idem-${Date.now()}`, approvalSummary: `${kind} (${p.taskId ?? "new"})`, exactEffect: kind === "acceptSubmission" ? "Pay this worker for this task" : `Execute ${kind}`, approvedByHuman: false, biometricVerified: false, proposalHash: `sha256:${"a1b2c3d4".repeat(8)}`, policyEpoch: tmSnap.policyEpoch ?? 1, approvedMaxMicroUsd: escrow + fee, escrowMicroUsd: escrow, feeCeilingMicroUsd: fee, paymentOutcome: "notStarted", taskActionOutcome: "notStarted", indexingOutcome: "notStarted", refundOutcome: "notApplicable", userMessage: null, lastError: null, createdAt: now, updatedAt: now };
      tmSnap.operations = [op, ...tmSnap.operations]; return structuredClone(op);
    },
    poll_events: () => ({ added: [], snapshot: structuredClone(tmSnap) }),
  };
  if (action === "import_wallet") return handlers.create_wallet();
  if (action === "approve_op" || action === "execute_op" || action === "execute_proposal" || action === "retry_op") {
    const op = tmSnap.operations.find((o) => o.opId === p.opId);
    if (op) {
      if (action === "approve_op") {
        Object.assign(op, { approvedByHuman: true, biometricVerified: true, phase: "approved", updatedAt: now });
      } else {
        Object.assign(op, {
          phase: "completed", paymentOutcome: "confirmed", taskActionOutcome: "confirmed", indexingOutcome: "confirmed", updatedAt: now,
          ...(op.kind === "setWithdrawalAddress" ? { responseJson: { accountRecoveryCode: tmBundle.recoveryCode, withdrawalAddress: op.workerAddress ?? tmSnap.config.withdrawalPins[String(op.chainId)]?.pinnedAddress ?? "" } } : {}),
        });
      }
    }
    return structuredClone(op ?? null);
  }
  return handlers[action] ? handlers[action]() : structuredClone(tmSnap);
}

function handleArkhai(action: string, p: Record<string, unknown>, dataset: string, securityProfile: T.SecurityProfile): unknown {
  const isW = dataset === "worst" || dataset === "huge";
  const count = dataset === "empty" ? 0 : dataset === "one" ? 1 : dataset === "huge" ? 1_000 : (isW ? 5 : 2);
  const worstRef = "bartholomew.fitzgerald@northwind-industries-holdings.example.com · نور الهدى <script>alert(1)</script>";
  const deals = Array.from({ length: count }, (_, idx) => {
    const i = idx + 1;
    const live = (isW && i !== 5) || i === 2;
    const status = i === 1 ? "confirmed" : i === 2 ? "reverted" : i === 3 ? "reclaimPending" : i === 4 ? "approvePending" : "simulated";
    return {
      dealId: `ark-${dataset}-${String(i).padStart(4, "0")}`,
      reference: isW ? (i === 1 ? worstRef : i === 2 ? "👩🏽‍💻 Priya · Đặng Thị Ngọc Hân" : i === 3 ? "   " : i === 4 ? "J" : "expired-rack-eu") : (i === 1 ? "rack-west-h200" : "nordic-b200"),
      gpu: i % 2 === 0 ? "B200" : "H200", gpuCount: isW && i === 1 ? 999 : (i === 5 ? 1 : 2), hours: isW && i === 1 ? 9999 : (i === 5 ? 1 : 4),
      hourlyVmCents: 315, feesCents: 150,
      totalCents: isW && i === 1 ? 99_999_999 : 1_410,
      capU256Hex: "0x0000000000000000000000000000000000000000000000000000000000d72760",
      reclaimDeadlineUtc: i === 3 && isW ? "" : (i === 5 && isW ? "2020-01-01T00:00:00Z" : "2028-01-01T00:00:00Z"),
      approvalDigestA: "sha256:1111111111111111111111111111111111111111111111111111111111111111",
      approvalDigestB: "sha256:2222222222222222222222222222222222222222222222222222222222222222",
      arbiterKind: "hardwareTruthProbe",
      stage: i === 1 ? "fulfilled" : i === 2 ? "disputed" : i === 3 ? "reclaimable" : "demand",
      stepAApprovedAtUtc: i >= 4 ? null : "2026-12-14T12:01:00Z",
      proposalSource: i === 2 ? "Codex" : null,
      network: i === 2 ? "baseSepolia" : "ethereumMainnet",
      liveBroadcast: live,
      escrowContract: live ? "0xB2c808911E84E80156101983897Da7c80e13cB47" : null,
      tokenAddress: live ? "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48" : null,
      approveTxHash: live ? "0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" : null,
      escrowTxHash: live && status !== "approvePending" ? "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb" : null,
      escrowUid: live && status !== "approvePending" ? "0xcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd" : null,
      reclaimTxHash: live && status === "reclaimPending" ? "0xeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee" : null,
      broadcastStatus: live ? status : "simulated",
    };
  });
  const proposals = Array.from({ length: count }, (_, idx) => {
    const i = idx + 1;
    return {
      proposalId: `prop-${dataset}-${i}`,
      callerLabel: isW && i === 1 ? "Codex · نور الهدى <script>alert(1)</script>" : "Claude Code",
      isRemote: i % 2 === 1,
      reference: isW && i === 1 ? worstRef : `seller-${i}.example.org`,
      gpu: i % 2 === 0 ? "B200" : "H200", gpuCount: isW && i === 1 ? 999 : 1, hours: isW && i === 1 ? 9999 : (i === 2 ? 1 : 4),
      totalCents: isW && i === 1 ? 99_999_999 : 1_410,
      reclaimDeadlineUtc: isW && i === 3 ? "2020-01-01T00:00:00Z" : "2028-01-01T00:00:00Z",
      rationale: isW && i === 1 ? "Burst LoRA run for Q3 Board Deck — FINAL v12 [approved by legal]" : "Best all-in H200 offer under cap.",
      status: "pendingOwnerApproval",
    };
  });
  const snap = {
    honestyNotice: isW ? "Live on Ethereum Mainnet over direct HTTPS. Every escrow and reclaim requires owner approval." : "Simulation mode — no funds leave your wallet.",
    posture: { allowed: securityProfile === "privateCloud", summary: securityProfile === "privateCloud" ? "Private Cloud · Direct HTTPS" : "Local only · Offline" },
    config: { network: "ethereumMainnet", liveMode: isW, registryUrl: isW ? "https://registry.arkhai.io/markets/compute/v1/9f8e7d6c5b4a?filter=open" : null, customRpcUrl: null },
    localWallet: dataset === "empty" ? { hasWallet: false } : { hasWallet: true, walletLabel: "Arkhai Wallet", walletAddress: "0x2222222222222222222222222222222222222222" },
    activeDealCount: count, reclaimableDealCount: count > 2 ? 1 : 0, pendingProposalCount: count, deals, proposals,
    actionGraph: {
      stage: isW ? "awaitingConfirmation" : "readyToCompare",
      headline: isW ? "2 transaction(s) confirming on-chain" : "No escrows created yet",
      nextStep: isW ? "Open Deals and select Check Status." : "Try example offers in Market.",
      blockers: [],
      availableAgentTools: ["cloak_arkhai_compare_quotes", "cloak_arkhai_route_intent", "cloak_arkhai_propose_deal", "cloak_arkhai_deal_status"],
      blockedAgentTools: isW ? [{ code: "cloak_arkhai_fetch_live_listings", summary: "No owner-approved SCM Registry URL is saved yet.", humanAction: "Connect Live Registry in Market." }] : [],
    },
  };
  const wrap = (result: unknown) => (p.includeSnapshot ? { result, snapshot: snap } : result);
  if (action === "snapshot") return snap;
  if (action === "create_wallet") {
    return { hasWallet: true, walletLabel: "Arkhai Wallet", walletAddress: "0x2222222222222222222222222222222222222222", message: "Dedicated Arkhai Wallet ready for Ethereum Mainnet and Base Sepolia." };
  }
  if (action === "wallet_status") {
    return dataset === "empty"
      ? { hasWallet: false, message: "No Arkhai Wallet set up yet. Select Create Arkhai Wallet to generate a dedicated Ethereum Mainnet / Base Sepolia key." }
      : {
          hasWallet: true, walletLabel: "Arkhai Wallet",
          walletAddress: "0x2222222222222222222222222222222222222222", network: "ethereumMainnet", chainId: 1,
          rpcUrl: "https://ethereum-rpc.publicnode.com", ethBalanceDisplay: isW ? "12,840.9999 ETH" : "0.1420 ETH",
          usdcBalanceMicro: isW ? 12_345_678_900_000 : 480_000_000,
          usdcBalanceDisplay: isW ? "$12,345,678.90 USDC" : "$480.00 USDC",
          usdcAllowanceDisplay: "$0.00 USDC", hasMinimumGas: !isW, liveEscrowSupported: true,
        };
  }
  if (action === "fetch_live_listings") {
    return {
      registryUrl: "https://registry.arkhai.io", fetchedAtUtc: "2026-12-14T12:00:00Z", fromCache: false,
      descriptor: { registryUrl: "https://registry.arkhai.io", name: isW ? "Benachrichtigungseinstellungen · Paramètres" : "Arkhai Community Registry", domains: ["vms"], admission: "public", verifiedDescriptor: true },
      listings: Array.from({ length: count }, (_, idx) => {
        const i = idx + 1;
        return {
          listingId: `lst-${i}`, reference: isW && i === 1 ? worstRef : (isW && i === 2 ? "نور الهدى · 👩🏽‍💻 Priya" : `rack-west-${i}`),
          storefrontUrl: null, gpu: i % 2 === 0 ? "B200" : "H200", gpuCount: isW && i === 1 ? 999 : 1,
          hourlyVmCents: isW && i === 1 ? 99_999_999 : 315, feesCents: 150, maxHours: 9999,
          settlementChains: [1, 84532], alkahestSupported: true,
          canonicalQuoteLine: `rack-west-${i} | H200 | 1 | 4 | USD | 3.15 | 1.50 | 2028-01-01T00:00Z`,
          warnings: isW && i === 1 ? ["Auto-renewal clause detected — confirm fixed-term cap."] : [],
        };
      }),
      droppedInjectionCount: isW ? 7 : 0, scrubbedSecretCount: isW ? 3 : 0,
    };
  }
  if (action === "route_intent") {
    return {
      recommendedRail: "arkhaiScm", headline: isW ? "Burst to Arkhai SCM (8 × B200 · est. $439,956.00)" : "Burst to Arkhai SCM (1 × H200 · est. $13.00)",
      rationale: "Dedicated VRAM or private weights; Alkahest caps exposure with a reclaim deadline.",
      rails: [
        { rail: "localAppleSilicon", title: "This device (48 GB)", eligible: false, recommended: false, estimatedTotalCents: 0, privacyPosture: "On-device · $0", summary: "141 GB exceeds ~33 GB safe budget.", blockReason: "Needs 141 GB RAM." },
        { rail: "arkhaiScm", title: "Arkhai SCM (1 × H200)", eligible: true, recommended: true, estimatedTotalCents: 1300, privacyPosture: "Dedicated VM", summary: "Est. $13.00 for 4 h + HW check.", blockReason: null },
      ],
    };
  }
  if (action === "extract_quotes") {
    return { canonicalQuotesText: "rack-west | H200 | 1 | 4 | USD | 3.15 | 1.50 | 2028-01-01T00:00Z\ncluster-eu | H200 | 1 | 4 | USD | 2.95 | 4.00 | 2028-01-01T00:00Z", scrubbedCount: 0, disclosureBlocked: false, disclosureFindings: [], injectionFlagged: false, injectionReasons: [] };
  }
  if (action === "check_bounty_margin") return { withinSafeMargin: !isW, rationale: isW ? "Compute exceeds 60% margin cap." : "Compute is 24% of bounty — within 60% cap." };
  if (action === "ephemeral_node_spec") return { engine: "vllm", transport: "WireGuard ephemeral tunnel", leaseExpiresUtc: "2028-01-01T00:00:00Z", allowed: true, blockReason: null, launchCommand: "vllm serve Qwen/Qwen3-32B-FP8 --host 127.0.0.1 --port 8000 --tensor-parallel-size 2" };
  if (action === "shielded_funding_plan") return { exactU256Hex: "0x0000000000000000000000000000000000000000000000000000000000d72760", privacyRail: "Privacy Pools v2 → Fresh Ephemeral Buyer Address", ephemeralBuyerNote: "Exact exit ($0.00 dust) breaks vault linkability." };
  if (action === "dismiss_deal") return wrap({ dismissed: true });
  if (action === "reconcile_onchain") return wrap({ receipt: { txHash: "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", status: "confirmed" } });
  return wrap(deals[0] ?? { cleared: true });
}

export function previewRpc<TRes>(cmd: string, args?: Record<string, unknown>): TRes {
  if (cmd === "regents_companion") return "idle" as TRes;
  if (cmd === "regents_work" || cmd === "regents_agent" || cmd === "open_regents_url") throw new Error("Open Regents in the Cloak desktop app.");
  if (cmd === "yukon_read" || cmd === "yukon_preflight_scan" || cmd === "yukon_inspect_checkout" || cmd === "yukon_ops" || cmd === "open_yukon_url") throw new Error("Open Yukon in the Cloak desktop app.");
  if (cmd === "taskmarket_action") {
    const cfg = getPreviewConfig();
    const appState = basePreviewRpc<T.AppStateSnapshot>("get_app_state");
    return handleTaskmarket(String(args?.action ?? ""), (args?.params ?? {}) as Record<string, unknown>, appState.securityProfile, cfg.os) as TRes;
  }
  if (cmd === "arkhai_action") {
    const cfg = getPreviewConfig();
    const appState = basePreviewRpc<T.AppStateSnapshot>("get_app_state");
    return handleArkhai(String(args?.action ?? ""), (args?.params ?? {}) as Record<string, unknown>, cfg.dataset, appState.securityProfile) as TRes;
  }
  if (cmd === "agent_home_action") {
    const action = String(args?.action ?? "");
    const appState = basePreviewRpc<T.AppStateSnapshot>("get_app_state");
    if (action === "policy_snapshot") {
      return {
        policyEpoch: 1, postureHash: "sha256:preview0000000000000000", securityProfile: appState.securityProfile,
        appsPaused: appState.doorPaused, offlineSessionEnforced: appState.offlineSessionEnforced,
        torRunning: false, requireTorForCloud: true, requireTorForWork: true, firewallLevel: appState.firewallLevel,
        capturedAt: new Date().toISOString(),
      } as TRes;
    }
    if (action === "pending_proposals") {
      return { policyEpoch: 1, postureHash: "sha256:preview0000000000000000", pendingCount: 0, staleCount: 0, countsByDomain: {}, items: [] } as TRes;
    }
    if (action === "pack_list" || action === "proposal_list" || action === "siwa_grant_proposals" || action === "job_list" || action === "receipt_list") {
      return [] as TRes;
    }
    throw new Error("Open Personal Agent Home in the Cloak desktop app.");
  }
  if (cmd === "window_ready" || cmd === "hide_utility_window") return undefined as TRes;
  if (cmd === "get_active_tripwire_prompt") return null as TRes;
  return basePreviewRpc<TRes>(cmd, args);
}
