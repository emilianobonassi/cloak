import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
  buildVisaAgentPrompt,
  formatOusdMicros,
  isProductionVisaDirectory,
  submissionOutcomeLabel,
  validateVisaHandoffUrl,
  visaInstallCommand,
} from "../src/lib/visa.ts";
import { computeVirtualWindow } from "../src/lib/virtualWindow.ts";

const WINDOWS_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

test("Visa OUSD formatting and submission labels handle edge cases cleanly", () => {
  assert.equal(formatOusdMicros(0), "0.000000 OUSD");
  assert.equal(formatOusdMicros(5_000_000), "5.000000 OUSD");
  assert.equal(formatOusdMicros(12_345_678), "12.345678 OUSD");
  assert.equal(formatOusdMicros(null), "Unverified");
  assert.equal(formatOusdMicros(Number.NaN), "Unverified");
  assert.equal(formatOusdMicros(-100), "Unverified");

  assert.equal(submissionOutcomeLabel("submitted"), "Submitted. Payout unconfirmed.");
  assert.equal(submissionOutcomeLabel("waiting"), "Waiting for your approval in Visa");
  assert.equal(submissionOutcomeLabel("unknown"), "Outcome unknown. Check the original submission.");
  assert.equal(submissionOutcomeLabel("declined"), "Declined");
});

test("Visa handoff URL validation strictly allows official app.visacli.sh routes", () => {
  assert.equal(validateVisaHandoffUrl("https://app.visacli.sh/connect/abc123", false), true);
  assert.equal(validateVisaHandoffUrl("https://app.visacli.sh/setup/abc123", false), true);
  assert.equal(validateVisaHandoffUrl("https://app.visacli.sh/approvals/123", true), true);
  assert.equal(validateVisaHandoffUrl("https://app.visacli.sh/protected-agent", false), true);
  assert.equal(validateVisaHandoffUrl("https://app.visacli.sh/protected-agent", true), false);
  assert.equal(validateVisaHandoffUrl("http://app.visacli.sh/connect/abc", false), false);
  assert.equal(validateVisaHandoffUrl("https://evil.example/connect/abc", true), false);
  assert.equal(validateVisaHandoffUrl("https://app.visacli.sh:8443/connect/abc", true), false);
  assert.equal(validateVisaHandoffUrl("https://app.visacli.sh/admin", true), false);
});

test("Visa OS install command, directory check, and agent prompt stay honest", () => {
  assert.match(visaInstallCommand("windows"), /@visa\/cli@5\.0\.1/);
  assert.match(visaInstallCommand("windows"), /--ignore-scripts/);
  assert.match(visaInstallCommand("linux"), /@visa\/cli@5\.0\.1/);
  assert.match(visaInstallCommand("macos"), /@visa\/cli@5\.0\.1/);

  assert.equal(isProductionVisaDirectory("production"), true);
  assert.equal(isProductionVisaDirectory("https://agenticdirectory.visa.com"), true);
  assert.equal(isProductionVisaDirectory("http://127.0.0.1:9999"), false);

  const prompt = buildVisaAgentPrompt();
  assert.match(prompt, /cloak_visa_draft_save/);
  assert.match(prompt, /cloak_visa_propose_submission/);
  assert.match(prompt, /0 OUSD/);
});

test("VirtualList window computation keeps 1,000+ rows O(1) without ShowMoreFooter", () => {
  const winTop = computeVirtualWindow(1_000, 0, 340, 68, 3);
  assert.equal(winTop.start, 0);
  assert.ok(winTop.end < 15, `expected bounded top slice, got ${winTop.end}`);
  assert.equal(winTop.padTop, 0);
  assert.equal(winTop.padBottom, (1_000 - winTop.end) * 68);

  const winMid = computeVirtualWindow(1_000, 34_000, 340, 68, 3);
  assert.equal(winMid.start, 497);
  assert.equal(winMid.end, 508);
  assert.equal(winMid.padTop, 497 * 68);
  assert.equal(winMid.padBottom, (1_000 - 508) * 68);
});

test("VisaView enforces isVisible lifecycle, VirtualList, zero StatusPill, and zero fail-closed copy", () => {
  const viewSrc = fs.readFileSync(path.join(WINDOWS_ROOT, "src/views/VisaView.tsx"), "utf8");
  const libSrc = fs.readFileSync(path.join(WINDOWS_ROOT, "src/lib/visa.ts"), "utf8");
  const vlistSrc = fs.readFileSync(path.join(WINDOWS_ROOT, "src/components/VirtualList.tsx"), "utf8");

  assert.match(viewSrc, /\bisVisible:\s*boolean\b/);
  assert.match(viewSrc, /<VirtualList\b/);
  assert.match(viewSrc, /Open Visa Console/);
  assert.match(viewSrc, /Add (&|&amp;) verify (your )?Visa card/);
  assert.doesNotMatch(viewSrc, /id:\s*"wallet"/);
  assert.doesNotMatch(viewSrc, /Review setup/);
  assert.doesNotMatch(viewSrc, /ShowMoreFooter|PagedListFooter|Show \d+ more/i);
  assert.doesNotMatch(viewSrc, /\bStatusPill\b/);
  assert.doesNotMatch(viewSrc, /ExternalLink\b/);
  for (const [name, content] of [
    ["VisaView.tsx", viewSrc],
    ["visa.ts", libSrc],
    ["VirtualList.tsx", vlistSrc],
  ]) {
    assert.doesNotMatch(content, /fail[- ]closed|failing closed/i, `Banned jargon found in ${name}`);
  }
});
