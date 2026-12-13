// Dev-only `/break-ui` segmented control (never shipped in production).
import type { CSSProperties } from "react";
import type { BreakDataset, PreviewConfig, PreviewDir, PreviewOs } from "../lib/breakUiFixtures";

const DATASETS: ReadonlyArray<[BreakDataset, string, string]> = [
  ["demo", "break-ui-data-demo", "Demo"],
  ["worst", "break-ui-data-worst", "Worst case"],
  ["empty", "break-ui-data-empty", "Empty"],
  ["one", "break-ui-data-one", "One"],
  ["huge", "break-ui-data-1000", "1,000 rows"],
];
const OS_LIST: ReadonlyArray<[PreviewOs, string, string]> = [
  ["windows", "break-ui-os-windows", "Windows"],
  ["linux", "break-ui-os-linux", "Linux"],
];
const DIRS: ReadonlyArray<[PreviewDir, string, string]> = [
  ["ltr", "break-ui-ltr", "LTR"],
  ["rtl", "break-ui-rtl", "RTL"],
];

const barStyle: CSSProperties = {
  position: "fixed", bottom: 10, left: "50%", transform: "translateX(-50%)", zIndex: 9999,
  display: "flex", alignItems: "center", gap: 6, maxWidth: "calc(100vw - 16px)", overflowX: "auto",
};
const trackStyle: CSSProperties = {
  display: "inline-flex", alignItems: "center", gap: 2, padding: 3, borderRadius: 999,
  background: "#e4e4e7", border: "1px solid rgba(0,0,0,0.12)", boxShadow: "0 4px 14px rgba(0,0,0,0.16)",
  fontFamily: "system-ui, -apple-system, BlinkMacSystemFont, sans-serif",
  fontSize: 11.5, lineHeight: 1, color: "#18181b",
};
const pill = (active: boolean): CSSProperties => ({
  border: 0, borderRadius: 999, padding: "5px 9px", fontSize: 11.5, cursor: "pointer",
  fontWeight: active ? 600 : 500, background: active ? "#ffffff" : "transparent",
  color: active ? "#09090b" : "#52525b",
  boxShadow: active ? "0 1px 2px rgba(0,0,0,0.12)" : "none", whiteSpace: "nowrap",
});

function PillGroup<T extends string>({
  ariaLabel, items, active, onSelect,
}: {
  ariaLabel: string; items: ReadonlyArray<[T, string, string]>; active: T; onSelect: (id: T) => void;
}) {
  return (
    <div role="group" aria-label={ariaLabel} style={trackStyle}>
      {items.map(([id, testId, label]) => (
        <button key={id} type="button" data-testid={testId} aria-pressed={active === id}
          style={pill(active === id)} onClick={() => onSelect(id)}>
          {label}
        </button>
      ))}
    </div>
  );
}

export function BreakUiToggle({
  config, onChange,
}: { config: PreviewConfig; onChange: (patch: Partial<PreviewConfig>) => void }) {
  return (
    <div data-testid="cloak-break-ui-toggle" dir="ltr" role="toolbar"
      aria-label="Break UI dev dataset toggle" style={barStyle}>
      <PillGroup ariaLabel="Dataset preset" items={DATASETS} active={config.dataset}
        onSelect={(dataset) => onChange({ dataset })} />
      <PillGroup ariaLabel="Desktop OS target" items={OS_LIST} active={config.os}
        onSelect={(os) => onChange({ os })} />
      <PillGroup ariaLabel="Text direction" items={DIRS} active={config.dir}
        onSelect={(dir) => onChange({ dir })} />
    </div>
  );
}
