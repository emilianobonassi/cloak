import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { evaluateRegentsAccess, isRegentsAccountAllowed } from "../src/lib/regentsGuard.ts";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

test("Regents Tor fail-closed disables public lookups and agent pairing when tokenTor is on and Tor is stopped", () => {
  const torOff = evaluateRegentsAccess(
    { securityProfile: "privateCloud", offlineSessionEnforced: false, tokenTor: true, torRunning: false },
    "patchbay",
  );
  assert.equal(torOff.online, true);
  assert.equal(torOff.local, false);
  assert.equal(torOff.torNeeded, true);
  assert.equal(torOff.canRunPublicLookup, false);
  assert.equal(torOff.canRunAgentOnlineOp, false);

  // Local tabs (siwa, defend, gallery, mobile, cloak) never report torNeeded for local reads,
  // while agent pairing/status checks still fail closed until Tor runs.
  for (const localSlug of ["siwa", "defend", "gallery", "mobile", "cloak"]) {
    const localState = evaluateRegentsAccess(
      { securityProfile: "privateCloud", offlineSessionEnforced: false, tokenTor: true, torRunning: false },
      localSlug,
    );
    assert.equal(localState.local, true);
    assert.equal(localState.torNeeded, false);
    assert.equal(localState.canRunAgentOnlineOp, false);
  }

  // Once Tor is running, both public lookups and agent pairing become enabled.
  const torReady = evaluateRegentsAccess(
    { securityProfile: "privateCloud", offlineSessionEnforced: false, tokenTor: true, torRunning: true },
    "patchbay",
  );
  assert.equal(torReady.torNeeded, false);
  assert.equal(torReady.canRunPublicLookup, true);
  assert.equal(torReady.canRunAgentOnlineOp, true);
});

test("Regents offline session and restricted security profiles fail closed", () => {
  for (const input of [
    { securityProfile: "localOnly" as const, offlineSessionEnforced: false, tokenTor: false, torRunning: true },
    { securityProfile: "anonCloud" as const, offlineSessionEnforced: false, tokenTor: true, torRunning: true },
    { securityProfile: "privateCloud" as const, offlineSessionEnforced: true, tokenTor: false, torRunning: true },
  ]) {
    const res = evaluateRegentsAccess(input, "techtree");
    assert.equal(res.online, false);
    assert.equal(res.torNeeded, false);
    assert.equal(res.canRunPublicLookup, false);
    assert.equal(res.canRunAgentOnlineOp, false);
  }
});

test("Regents Account card respects backend allowedInCurrentProfile and offline session flag", () => {
  assert.equal(isRegentsAccountAllowed("privateCloud", true, false), true);
  assert.equal(isRegentsAccountAllowed("privateCloud", undefined, false), true);
  assert.equal(isRegentsAccountAllowed("privateCloud", false, false), false);
  assert.equal(isRegentsAccountAllowed("privateCloud", true, true), false);
  assert.equal(isRegentsAccountAllowed("anonCloud", true, false), false);
  assert.equal(isRegentsAccountAllowed("localOnly", true, false), false);
});

test("Regents workspace uses All Apps (never Today) and distinct colored Crown logos for every product on all OSes", () => {
  const winView = fs.readFileSync(path.join(ROOT, "src/views/RegentsView.tsx"), "utf8");
  assert.doesNotMatch(winView, /"Today"|>Today</);
  assert.match(winView, /All Apps/);
  assert.match(winView, /crownBadgeColors/);
  assert.match(winView, /crownTextColors/);
  assert.doesNotMatch(winView, /IntegrationLogo/);
  for (const kind of ["techtree", "keyfleet", "patchbay", "autolaunch", "chainagent", "siwa", "protocol", "mobile", "cloak", "defend"]) {
    assert.match(winView, new RegExp(`\\b${kind}:\\s*"bg-`));
    assert.match(winView, new RegExp(`\\b${kind}:\\s*"text-`));
  }

  const macView = fs.readFileSync(path.resolve(ROOT, "../app/Sources/RegentsCloak/Regents/RegentsWorkspaceView.swift"), "utf8");
  assert.doesNotMatch(macView, /"Today"/);
  assert.match(macView, /"All Apps"/);
  assert.doesNotMatch(macView, /if kind == "cloak"/);
  assert.doesNotMatch(macView, /if (?:product\.)?kind == "techtree"/);
  assert.match(macView, /private struct RegentsLogoBadge: View \{\s*let color: Color; var size: CGFloat = 30\s*var body: some View \{\s*RegentsMarkGlyph/);
});
