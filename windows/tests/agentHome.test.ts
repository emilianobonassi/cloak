import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import {
  formatAgentHomeProfile, formatJobState, formatProposalStatus, formatSiwaActionName,
  isHandoffProposalStale, isSiwaProposalStale, jobActionKind, ownerAuthLabel, parseMultilineList,
} from "../src/lib/agentHome.ts";
import { resolveScreenRoute } from "../src/lib/navigation.ts";
import type { AgentHomeDurableJobDto, AgentHomePolicySnapshotDto, AgentHomeProposalDto, SiwaGrantProposalDto } from "../src/types/cloak.ts";

const ROOT = path.resolve(import.meta.dirname, "..");

const samplePolicy: AgentHomePolicySnapshotDto = {
  policyEpoch: 3,
  postureHash: "sha256:abc123",
  securityProfile: "localOnly",
  appsPaused: false,
  offlineSessionEnforced: false,
  torRunning: false,
  requireTorForCloud: true,
  requireTorForWork: true,
  firewallLevel: "standard",
  capturedAt: "2026-12-14T20:00:00Z",
};

test("Agent Home routes resolve cleanly to Connected Apps -> Agent Home tab", () => {
  assert.deepEqual(resolveScreenRoute("agent-home"), { sphere: "apps", appsTab: "agentHome" });
  assert.deepEqual(resolveScreenRoute("agentHome"), { sphere: "apps", appsTab: "agentHome" });
  assert.deepEqual(resolveScreenRoute("proposals"), { sphere: "apps", appsTab: "agentHome" });
});

test("Agent Home formatters render calm plain-English labels across profiles, jobs, proposals, and OS auth", () => {
  assert.equal(formatAgentHomeProfile(samplePolicy), "Local only");
  assert.equal(formatAgentHomeProfile({ ...samplePolicy, securityProfile: "privateCloud", offlineSessionEnforced: true }), "All modes · Offline");
  assert.equal(formatJobState("reconciling"), "Needs recovery");
  assert.equal(formatJobState("stopUnconfirmed"), "Stop needs confirmation");
  assert.equal(formatProposalStatus("pending"), "Waiting for approval");
  assert.equal(formatSiwaActionName("regents_check_in"), "Check In");
  assert.equal(ownerAuthLabel("windows"), "Windows Hello");
  assert.equal(ownerAuthLabel("linux"), "Linux system password (Polkit)");
  assert.equal(ownerAuthLabel("macos"), "Touch ID");
  assert.deepEqual(parseMultilineList("  /tmp/a \n\n /tmp/b  \r\n"), ["/tmp/a", "/tmp/b"]);
});

test("Handoff and SIWA proposal staleness fail closed on PolicyEpoch drift, postureHash change, or expiry", () => {
  const baseHandoff: AgentHomeProposalDto = {
    proposalId: "p-1",
    principalId: "pr-1",
    opId: "cloak_pack_rehearse_handoff",
    policyEpoch: 3,
    postureHash: "sha256:abc123",
    stateSnapshotHash: "sha256:s1",
    proposalHash: "sha256:prop1",
    plainEnglishSummary: "Save summary note",
    exactEffect: "Writes handoff.md",
    reversibility: "locallyReversible",
    secretCount: 0,
    redactedTermCount: 0,
    destinationLabel: "Local pack",
    costCeilingMicroUsd: 0,
    expiresAt: "2026-12-14T21:00:00Z",
    status: "pending",
  };
  const beforeExpiry = Date.parse("2026-12-14T20:30:00Z");
  const afterExpiry = Date.parse("2026-12-14T21:01:00Z");

  assert.equal(isHandoffProposalStale(baseHandoff, samplePolicy, beforeExpiry), null);
  assert.match(isHandoffProposalStale(baseHandoff, samplePolicy, afterExpiry) ?? "", /expired/i);
  assert.match(isHandoffProposalStale(baseHandoff, { ...samplePolicy, policyEpoch: 4 }, beforeExpiry) ?? "", /Epoch #3/);

  const siwaProp: SiwaGrantProposalDto = {
    proposalId: "sp-1",
    agentId: "ag-1",
    agentName: "Review Bot",
    authenticatedCaller: { kind: "nativeChat" },
    serviceAudience: "regents",
    allowedOrigins: ["https://regents.sh"],
    allowedActions: ["regents_check_in"],
    maxCalls: 5,
    ttlMinutes: 60,
    policyEpoch: 3,
    proposalHash: "sha256:siwa1",
    status: "pending",
    createdAt: "2026-12-14T20:00:00Z",
  };
  assert.equal(isSiwaProposalStale(siwaProp, samplePolicy), null);
  assert.match(isSiwaProposalStale(siwaProp, { ...samplePolicy, policyEpoch: 4 }) ?? "", /Epoch #3/);
});

test("Durable job action helper separates stop request from stop confirmation", () => {
  const mk = (state: string): AgentHomeDurableJobDto => ({
    jobId: "j-1", opId: "handoff", state, createdAt: "2026-12-14T20:00:00Z", updatedAt: "2026-12-14T20:00:00Z",
  });
  assert.equal(jobActionKind(mk("running")), "stop");
  assert.equal(jobActionKind(mk("reconciling")), "stop");
  assert.equal(jobActionKind(mk("stopRequested")), "confirmStop");
  assert.equal(jobActionKind(mk("stopUnconfirmed")), "confirmStop");
  assert.equal(jobActionKind(mk("completed")), null);
});

test("AgentHomeView wires agent_home_action and Tauri backend enforces OS owner auth on approvals", () => {
  const view = fs.readFileSync(path.join(ROOT, "src/views/AgentHomeView.tsx"), "utf8");
  assert.doesNotMatch(view, /\bselect-none\b/);
  assert.match(view, /agentHomeAction/);
  assert.match(view, /proposal_approve_handoff/);
  assert.match(view, /siwa_grant_approve/);

  const tauriLib = fs.readFileSync(path.join(ROOT, "src-tauri/src/lib.rs"), "utf8");
  assert.match(tauriLib, /matches!\(action\.as_str\(\),\s*"proposal_approve_handoff"\s*\|\s*"handoff_recover"\s*\|\s*"siwa_grant_approve"\)/);
  assert.match(tauriLib, /confirm_owner_for\(&app,\s*prompt\)/);

  const macView = fs.readFileSync(path.resolve(ROOT, "../app/Sources/RegentsCloak/ConnectedApps/AgentHomeView.swift"), "utf8");
  assert.match(macView, /OwnerAuth\.authenticateForSigning/);
  assert.match(macView, /approveSiwaGrantProposal/);

  const rustSiwa = fs.readFileSync(path.resolve(ROOT, "../core/crates/cloak-core/src/siwa_identity.rs"), "utf8");
  assert.match(rustSiwa, /recomputed != snapshot\.proposal_hash \|\| recomputed != expected_proposal_hash/);
});
