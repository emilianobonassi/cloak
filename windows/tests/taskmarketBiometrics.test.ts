import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";

const ROOT = path.resolve(import.meta.dirname, "..");
const readRel = (rel: string) => fs.readFileSync(path.join(ROOT, rel), "utf8");
const TASKMARKET_UI_FILES = [
  "src/components/TaskmarketWorkbench.tsx",
  "src/components/taskmarket/helpers.ts",
  "src/components/taskmarket/primitives.tsx",
  "src/components/taskmarket/ExploreTab.tsx",
  "src/components/taskmarket/WorkAndRequestTabs.tsx",
  "src/components/taskmarket/Modals.tsx",
  "src/components/taskmarket/TapAndBountyUI.tsx",
] as const;

test("Tier B-6: TaskmarketWorkbench & LocalWorkView enforce Windows Hello / Linux Polkit with zero Hold-to-Confirm fallback", () => {
  const view = TASKMARKET_UI_FILES.map(readRel).join("\n");
  const localWork = readRel("src/views/LocalWorkView.tsx");
  assert.doesNotMatch(localWork, /HoldToConfirmButton|cloak-tm-hold-confirm|cloak-tm-confirm-input/);

  // Hold-to-Confirm & typed CONFIRM fallback MUST be completely removed from Taskmarket approval.
  assert.doesNotMatch(view, /HoldToConfirmButton/);
  assert.doesNotMatch(view, /cloak-tm-hold-confirm/);
  assert.doesNotMatch(view, /cloak-tm-confirm-input/);
  assert.doesNotMatch(view, /biometricVerified:\s*fallbackConfirmed/);
  assert.doesNotMatch(view, /Fallback:\s*type\s*"CONFIRM"/);

  // Approve & Execute MUST bind to expectedProposalHash and expectedPolicyEpoch.
  assert.match(view, /"approve_op",\s*\{[^}]*expectedProposalHash[^}]*expectedPolicyEpoch/);
  assert.match(view, /"execute_op",\s*\{[^}]*expectedProposalHash[^}]*expectedPolicyEpoch/);

  // Consequential non-op actions MUST propagate expectedPolicyEpoch.
  assert.match(view, /"legal_accept",\s*\{[^}]*expectedPolicyEpoch/);
  assert.match(view, /"pin_withdrawal",\s*\{[^}]*expectedPolicyEpoch/);
  assert.match(view, /"import_wallet",\s*\{[^}]*expectedPolicyEpoch/);
  assert.match(view, /"reuse_cloak_wallet",\s*\{[^}]*expectedPolicyEpoch/);
  assert.match(view, /"apply_reintegration",\s*\{[^}]*expectedPolicyEpoch/);

  // Honest OS biometric copy + Policy Epoch / Proposal Digest + 4-track recovery inside Review modal.
  assert.match(view, /Windows Hello/);
  assert.match(view, /Linux Polkit/);
  assert.match(view, /label:\s*"Policy epoch"/);
  assert.match(view, /label:\s*"Proposal digest"/);
  assert.match(view, /cloak-tm-modal-reconcile/);
  assert.match(view, /cloak-tm-modal-cancel-op/);
  assert.match(view, /liveReviewOp\.phase !== "prepared" && <OutcomePills/);
});

test("Tier B-6: SendToPrivateModal passes expectedPolicyEpoch and discloses Windows Hello / Linux Polkit", () => {
  const modal = readRel("src/components/SendToPrivateModal.tsx");
  assert.match(modal, /"relay_base_permit_tor",\s*\{[^}]*expectedPolicyEpoch/);
  assert.match(modal, /"base_transfer_tor",\s*\{[^}]*expectedPolicyEpoch/);
  assert.match(modal, /Linux Polkit/);
  assert.match(modal, /Windows Hello/);
});

test("Tier B-6: Tauri backend enforces fail-closed confirm_owner_for with zero unavailable fallback and full consequential coverage", () => {
  const libRs = readRel("src-tauri/src/lib.rs");
  const authRs = readRel("src-tauri/src/taskmarket_auth.rs");

  // Fail-open unavailable fallback MUST NOT exist anywhere in lib.rs or taskmarket_auth.rs.
  assert.doesNotMatch(libRs, /is_owner_auth_unavailable_error/);
  assert.doesNotMatch(authRs, /is_owner_auth_unavailable_error/);
  assert.doesNotMatch(libRs, /"holdToConfirm"/);

  // Every consequential Taskmarket action must route through fail-closed OS auth + PolicyEpoch check.
  for (const needle of [
    "funds::confirm_owner_for",
    "policy_epoch_drift",
    "proposal_hash_mismatch",
    "verify_owner_and_recheck_epoch",
    "\"execute_op\"",
    "\"execute_proposal\"",
    "\"legal_accept\"",
    "\"accept_legal_tos\"",
    "\"pin_withdrawal\"",
    "\"import_wallet\"",
    "\"apply_reintegration\"",
    "\"tap_enrol\"",
    "\"tap_import_key\"",
    "\"tap_remove_key\"",
  ]) {
    assert.ok(authRs.includes(needle), `taskmarket_auth.rs missing required guard: ${needle}`);
  }

  for (const needle of [
    "taskmarket_auth::authorize_shared_action",
    "taskmarket_auth::verify_owner_and_recheck_epoch",
    "taskmarket_auth::attach_snapshot_bindings",
    "\"ownerAuthFailClosed\": true",
    "p.require_biometric_on_financial_ops == Some(false)",
  ]) {
    assert.ok(libRs.includes(needle), `lib.rs missing required wiring: ${needle}`);
  }
});
