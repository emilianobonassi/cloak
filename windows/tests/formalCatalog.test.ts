import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { allFormalSpecs, evidenceStatusLabel, formatFormalCatalogHeadline } from "../src/lib/formalCatalog.ts";
import type { FormalVerificationCatalog } from "../src/types/cloak.ts";

const ROOT = path.resolve(import.meta.dirname, "..");
const REPO_ROOT = path.resolve(ROOT, "..");
const CATALOG_PATH = path.join(REPO_ROOT, "reference", "formal-catalog.json");
const CLAIMS_PATH = path.join(REPO_ROOT, "formal", "CLAIMS.json");

test("formalCatalog helpers reflect authoritative reference/formal-catalog.json and formal/CLAIMS.json", () => {
  const catalog = JSON.parse(fs.readFileSync(CATALOG_PATH, "utf8")) as FormalVerificationCatalog;
  const claims = JSON.parse(fs.readFileSync(CLAIMS_PATH, "utf8")) as {
    suiteSummary: { tlaModelCount: number; tlaConfigCount: number; z3PolicyCheckCount: number; z3UnsupportedCount: number; lean4TheoremCount: number };
  };

  assert.equal(catalog.tlaModelCount, claims.suiteSummary.tlaModelCount);
  assert.equal(catalog.tlaConfigCount, claims.suiteSummary.tlaConfigCount);
  assert.equal(catalog.z3EvaluatedCount, claims.suiteSummary.z3PolicyCheckCount);
  assert.equal(catalog.z3UnsupportedCount, claims.suiteSummary.z3UnsupportedCount);
  assert.equal(catalog.lean4TheoremCount, claims.suiteSummary.lean4TheoremCount);

  const headline = formatFormalCatalogHeadline(catalog);
  assert.match(headline, new RegExp(`${claims.suiteSummary.tlaModelCount} TLA\\+ models \\(${claims.suiteSummary.tlaConfigCount} configurations\\)`));
  assert.match(headline, new RegExp(`${claims.suiteSummary.z3PolicyCheckCount} Z3 VM boundary checks`));
  assert.match(headline, new RegExp(`${claims.suiteSummary.lean4TheoremCount} Lean 4 theorems`));

  const specs = allFormalSpecs(catalog);
  assert.equal(specs.length, catalog.stateMachines.length + catalog.containmentPolicies.length + (catalog.lean4Models?.length ?? 0));
  assert.ok(specs.some((s) => s.id === "AgentHomeAuthority" && evidenceStatusLabel(s).includes("CI-checked")));
  assert.ok(specs.some((s) => s.id === "CloakPPv2ValueConservation" && evidenceStatusLabel(s).includes("Lean 4")));
});

test("TrustProofsDialog consumes formalCatalog dynamically with zero hardcoded stale counts", () => {
  const dialog = fs.readFileSync(path.join(ROOT, "src", "components", "TrustProofsDialog.tsx"), "utf8");
  assert.doesNotMatch(dialog, /44 safety models/);
  assert.doesNotMatch(dialog, /205 configurations/);
  assert.doesNotMatch(dialog, /const FORMAL_CHECKS\b/);
  assert.match(dialog, /formatFormalCatalogHeadline/);
  assert.match(dialog, /snapshot\.formalCatalog/);
});
