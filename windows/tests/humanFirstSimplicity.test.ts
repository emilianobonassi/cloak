import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { parsePolicySource } from "../src/lib/format.ts";

const ROOT = path.resolve(import.meta.dirname, "..");
const SRC_ROOT = path.join(ROOT, "src");

function readRel(rel: string): string {
  return fs.readFileSync(path.join(ROOT, rel), "utf8");
}

function collectSourceFiles(dir: string): string[] {
  const out: string[] = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === "dev" || entry.name === "tests") continue;
      out.push(...collectSourceFiles(full));
    } else if (/\.(ts|tsx)$/.test(entry.name) && !/Fixtures\.ts$/.test(entry.name)) {
      out.push(full);
    }
  }
  return out;
}

test("Human-first Rule #6: selectable text is enforced globally and never blocked on HUDs, toasts, modals, or status labels", () => {
  const css = readRel("src/styles/app.css");
  assert.match(css, /html,\s*body,\s*#root\s*\{[^}]*user-select:\s*text;/);
  assert.match(css, /dialog,\s*\[role="alertdialog"\],\s*\[role="alert"\],\s*\[role="status"\]\s*\{[^}]*user-select:\s*text;/);

  for (const rel of [
    "src/windows/FailClosedHudShell.tsx",
    "src/windows/QuickBarWindow.tsx",
    "src/components/CloudProviderPicker.tsx",
    "src/components/NetworkTrafficSigil.tsx",
    "src/components/ClipboardGuardToast.tsx",
  ]) {
    assert.doesNotMatch(readRel(rel), /\bselect-none\b/, `${rel} must not suppress text selection`);
  }

  assert.match(readRel("src/App.tsx"), /pointer-events-auto\s+select-text/);
  assert.match(readRel("src/components/Controls.tsx"), /select-text/);
  assert.match(readRel("src/components/Controls.tsx"), /select-all/);
  assert.match(readRel("src/components/primitives.tsx"), /select-text/);
});

test("Human-first Rules #1, #3, #7, #9: no raw code leaks, scary internal labels, iPhone-only pairing, or ExternalLink icons", () => {
  const forbidden: Array<[RegExp, string]> = [
    [/redirect::Policy::none\(\)/, "raw Rust redirect::Policy::none()"],
    [/UNTRUSTED EXTERNAL TASK BRIEF/, "ALL-CAPS UNTRUSTED EXTERNAL TASK BRIEF"],
    [/Untrusted Taskmarket brief/, "harsh Untrusted Taskmarket brief"],
    [/Pair iPhone/, "iPhone-only pairing label"],
    [/Regents iOS 3\.0/, "iOS-only version badge"],
    [/\bSource Only\b/, "internal Source Only label"],
    [/\bLocal Trusted\b/, "internal Local Trusted label"],
    [/hardware_derived_software/, "raw hardware_derived_software enum"],
    [/0ms local secret scan active/, "jargon 0ms local secret scan active"],
    [/>[^<]*X-Cloak-Privacy-Mode:\s*degraded-regex-only/, "raw HTTP header in visible UI text (tooltip only)"],
    [/\bExternalLink\b/, "ExternalLink icon (use trailing ArrowUpRight via OutsideLink)"],
  ];

  const violations: string[] = [];
  for (const file of collectSourceFiles(SRC_ROOT)) {
    const rel = path.relative(ROOT, file);
    const content = fs.readFileSync(file, "utf8");
    for (const [rx, desc] of forbidden) {
      if (rx.test(content)) violations.push(`${rel}: ${desc}`);
    }
  }
  assert.deepEqual(violations, [], `Human-first copy/icon regressions:\n${violations.join("\n")}`);
});

test("Human-first Rule #5: StatusPill badge density stays strictly bounded across views, windows, and components", () => {
  let viewsPills = 0;
  let windowsPills = 0;
  let allPills = 0;

  for (const file of collectSourceFiles(SRC_ROOT)) {
    const rel = path.relative(SRC_ROOT, file);
    const count = (fs.readFileSync(file, "utf8").match(/<StatusPill\b/g) ?? []).length;
    allPills += count;
    if (rel.startsWith(`views${path.sep}`)) viewsPills += count;
    if (rel.startsWith(`windows${path.sep}`)) windowsPills += count;
  }

  assert.ok(viewsPills > 0 && viewsPills <= 80, `views StatusPill budget out of range (${viewsPills}; expected 1..80, cut from 232)`);
  assert.ok(windowsPills <= 8, `windows StatusPill budget exceeded (${windowsPills} > 8)`);
  assert.ok(allPills > 0 && allPills <= 165, `total StatusPill budget out of range (${allPills}; expected 1..165)`);
});

test("Human-first Rules #8, #9, #10: Settings arrival highlight, confirmed OutsideLink, and full-row disclosure hitboxes", () => {
  const css = readRel("src/styles/app.css");
  assert.match(css, /\.cloak-arrival-highlight\b/);
  assert.match(css, /details\s*>\s*summary\s*\{[^}]*width:\s*100%;/);

  const general = readRel("src/views/GeneralView.tsx");
  for (const anchor of ["settings-connections", "settings-regents-account", "settings-phone-companion"]) {
    assert.ok(general.includes(anchor), `GeneralView missing Settings anchor #${anchor}`);
  }
  assert.match(general, /cloak-arrival-highlight/);

  const feedback = readRel("src/components/Feedback.tsx");
  assert.match(feedback, /ExternalBrowserConfirmModal/);
  assert.match(feedback, /ArrowUpRight/);
  assert.match(feedback, /if\s*\(!isWebUrl\s*&&\s*!isMailto\)/, "OutsideLink must fail closed on unsupported URL schemes");

  // P1-1 regression: parsePolicySource never percent-encodes trailing privacy caveats into href
  const deepinfra = parsePolicySource(
    "https://deepinfra.com/privacy (Direct hosted models document ZDR with exceptions, but third-party models are excluded; Cloak does not yet filter non-direct models)",
  );
  assert.equal(deepinfra.url, "https://deepinfra.com/privacy");
  assert.equal(deepinfra.host, "deepinfra.com");
  assert.match(deepinfra.note, /third-party models are excluded/);

  const localOnly = parsePolicySource("On-device execution only");
  assert.deepEqual(localOnly, { url: null, host: null, note: "On-device execution only" });

  const badScheme = parsePolicySource("javascript:alert(1) (note)");
  assert.deepEqual(badScheme, { url: null, host: null, note: "javascript:alert(1) (note)" });
});
