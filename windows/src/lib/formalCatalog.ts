import type { FormalSpecItem, FormalVerificationCatalog } from "../types/cloak.ts";

export function formatFormalCatalogHeadline(catalog: FormalVerificationCatalog): string {
  const models = catalog.tlaModelCount || catalog.stateMachines.length;
  const parts = [
    `${models} TLA+ ${models === 1 ? "model" : "models"} (${catalog.tlaConfigCount} ${catalog.tlaConfigCount === 1 ? "configuration" : "configurations"})`,
    `${catalog.z3EvaluatedCount} Z3 VM boundary ${catalog.z3EvaluatedCount === 1 ? "check" : "checks"}${catalog.z3UnsupportedCount > 0 ? ` (${catalog.z3UnsupportedCount} unsupported)` : ""}`,
  ];
  if (catalog.lean4TheoremCount && catalog.lean4TheoremCount > 0) {
    parts.push(`${catalog.lean4TheoremCount} Lean 4 ${catalog.lean4TheoremCount === 1 ? "theorem" : "theorems"}`);
  }
  return parts.join(" · ");
}

export function evidenceStatusLabel(spec: FormalSpecItem): string {
  switch (spec.evidenceStatus) {
    case "modeled_and_ci_checked_with_trace_conformance":
      return "Modeled · CI-checked · trace conformance";
    case "dev_only_modeled_and_ci_checked":
      return "Dev-only model · CI-checked";
    case "machine_checked_abstract_model":
      return "Abstract model · Lean 4 checked";
    case "modeled_and_ci_checked":
      return "Modeled · CI-checked";
    default:
      return spec.devOnly ? "Dev-only model" : "Modeled · repo-checked";
  }
}

export function allFormalSpecs(catalog: FormalVerificationCatalog): FormalSpecItem[] {
  return [
    ...catalog.stateMachines,
    ...catalog.containmentPolicies,
    ...(catalog.lean4Models ?? []),
  ];
}
