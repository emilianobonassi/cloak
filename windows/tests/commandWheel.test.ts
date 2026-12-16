import test from "node:test";
import assert from "node:assert/strict";
import {
  COMMAND_WHEEL_GEOMETRY, COMMAND_WHEEL_SECTORS, SECTOR_META, annularWedgePath, buildCommandWheelSnapshot,
  clampedPanelOrigin, dispatchCommandWheelAction, findCommandWheelItem, getCommandWheelItem, hitTestCommandWheel,
  ring2SliceAngles, sectorForDegrees, selectRegentsApps, selectWorkApps, stepSector,
} from "../src/lib/commandWheel.ts";

test("center hub dead zone, 6-sector 60° polar mapping, ±180° wrap-around, and stepping", () => {
  assert.deepEqual(hitTestCommandWheel(0, 0, null), { kind: "center" });
  assert.deepEqual(hitTestCommandWheel(59, 0, "cloud"), { kind: "center" });
  const r1 = (deg: number) => [100 * Math.cos((deg * Math.PI) / 180), 100 * Math.sin((deg * Math.PI) / 180)] as const;
  assert.deepEqual(hitTestCommandWheel(...r1(-90), null), { kind: "ring1", sector: "ask" });
  assert.deepEqual(hitTestCommandWheel(...r1(-30), null), { kind: "ring1", sector: "local" });
  assert.deepEqual(hitTestCommandWheel(...r1(30), null), { kind: "ring1", sector: "cloud" });
  assert.deepEqual(hitTestCommandWheel(...r1(90), null), { kind: "ring1", sector: "private" });
  assert.deepEqual(hitTestCommandWheel(...r1(150), null), { kind: "ring1", sector: "work" });
  assert.deepEqual(hitTestCommandWheel(...r1(-150), null), { kind: "ring1", sector: "regents" });
  assert.equal(sectorForDegrees(179), "work");
  assert.equal(sectorForDegrees(-179), "regents");
  assert.equal(stepSector("ask", -1), "regents");
  assert.equal(stepSector("regents", 1), "ask");
  assert.equal(SECTOR_META.regents.usesRegentsLogo, true);
});

test("ring 2 preserves reading order for Private/Work/Regents and honors hysteresis", () => {
  const pt = (deg: number) => [190 * Math.cos((deg * Math.PI) / 180), 190 * Math.sin((deg * Math.PI) / 180)] as const;
  // Private (center 90°, 5 slices = 170° span -> 5°..175°, reversed so slice 0 is on the left/high angle)
  assert.deepEqual(hitTestCommandWheel(...pt(160), "private", () => 5), { kind: "ring2", sector: "private", sliceIndex: 0 });
  assert.deepEqual(hitTestCommandWheel(...pt(20), "private", () => 5), { kind: "ring2", sector: "private", sliceIndex: 4 });
  // Ask (center -90°, 4 slices = 136° span -> -158°..-22°, normal left-to-right)
  assert.deepEqual(hitTestCommandWheel(...pt(-145), "ask", (s) => (s === "ask" ? 4 : 5)), { kind: "ring2", sector: "ask", sliceIndex: 0 });
  assert.deepEqual(hitTestCommandWheel(...pt(-35), "ask", (s) => (s === "ask" ? 4 : 5)), { kind: "ring2", sector: "ask", sliceIndex: 3 });
  // Hysteresis keeps active Ask sector within +8° outside half-span
  assert.deepEqual(hitTestCommandWheel(...pt(-162), "ask", (s) => (s === "ask" ? 4 : 5)), { kind: "ring2", sector: "ask", sliceIndex: 0 });
});

test("dynamic Work & Regents pinning (including work.arkhai scm), offline & hidden-sphere fail-closed gates, and removal of Test Secret Block", async () => {
  const workApps = selectWorkApps(["work.arkhai scm", "work.antseed"], true);
  assert.deepEqual(workApps.slice(0, 2).map((a) => [a.slug, a.isPinned]), [["arkhai", true], ["antseed", true]]);
  assert.equal(workApps.length, 4);

  const regentsApps = selectRegentsApps(["regents.mobile", "regents.defend"]);
  assert.deepEqual(regentsApps.slice(0, 2).map((a) => [a.slug, a.isPinned]), [["defend", true], ["mobile", true]]);
  assert.equal(regentsApps.length, 4);

  const offlineSnap = buildCommandWheelSnapshot({
    profile: "privateCloud", offline: true, localReady: true, connectedAppsCount: 2, appsPaused: false, balanceSummary: "$3.72",
    pinnedSphereApps: ["work.arkhai scm", "regents.techtree"], workVisible: false, regentsVisible: true,
  });
  assert.equal(offlineSnap.hubTitle, "Offline");
  assert.equal(offlineSnap.hubTint, "amber");
  assert.doesNotMatch(offlineSnap.hubSubtitle, /\$3\.72/);
  assert.equal(findCommandWheelItem(offlineSnap, "newCloudChat")?.isEnabled, false);
  assert.equal(findCommandWheelItem(offlineSnap, "profileAnonOnly")?.isEnabled, false);
  assert.equal(findCommandWheelItem(offlineSnap, "profileAllModes")?.isEnabled, false);
  assert.equal(findCommandWheelItem(offlineSnap, "profileLocalOnly")?.isActive, true);
  assert.equal(offlineSnap.sectors.work.isHiddenInSidebar, true);
  assert.equal(getCommandWheelItem(offlineSnap, "work", 0)?.isEnabled, false);
  assert.equal(getCommandWheelItem(offlineSnap, "regents", 1)?.id, "regentsApp:techtree");

  // Legacy Test Secret Block is completely removed across all 6 sectors.
  const allTitles = COMMAND_WHEEL_SECTORS.flatMap((s) => offlineSnap.items[s].map((i) => i.title));
  assert.ok(!allTitles.some((t) => /test secret/i.test(t)));

  // Fail-closed dispatch: offline refuses profile switches to anonCloud/privateCloud and routes Regents deep slugs.
  const calls: string[] = [];
  const adapter = {
    openScreen: (s: string) => { calls.push(`screen:${s}`); },
    openQuickBar: () => { calls.push("quickBar"); },
    openNewChat: (r: string) => { calls.push(`chat:${r}`); },
    onCloudChatBlocked: () => { calls.push("blocked"); },
    setProfile: (p: string) => { calls.push(`profile:${p}`); },
    togglePauseApps: (p: boolean) => { calls.push(`pause:${p}`); },
    scrubClipboard: () => { calls.push("scrub"); },
  };
  await dispatchCommandWheelAction("profileAllModes", { profile: "localOnly", appsPaused: false, offline: true }, adapter);
  await dispatchCommandWheelAction("profileAnonOnly", { profile: "localOnly", appsPaused: false, offline: true }, adapter);
  await dispatchCommandWheelAction("regentsHome", { profile: "privateCloud", appsPaused: false }, adapter);
  await dispatchCommandWheelAction("regentsApp:keyfleet", { profile: "privateCloud", appsPaused: false }, adapter);
  await dispatchCommandWheelAction("workApp:yukon", { profile: "privateCloud", appsPaused: false }, adapter);
  assert.deepEqual(calls, ["screen:regents:gallery", "screen:regents:keyfleet", "screen:yukon"]);
  assert.equal(getCommandWheelItem(offlineSnap, "regents", 0)?.title, "All Apps");

  const origin = clampedPanelOrigin({ x: 1735, y: 1410 }, { width: COMMAND_WHEEL_GEOMETRY.panelDiameter, height: COMMAND_WHEEL_GEOMETRY.panelDiameter }, { x: 1728, y: 0, width: 2560, height: 1415 }, 12);
  assert.ok(origin.x >= 1740 && origin.y + 504 <= 1403);
  for (const s of ring2SliceAngles("ask", 4)) {
    const d = annularWedgePath(252, 252, 142, 236, s.start, s.end, 1.2);
    assert.ok(d.startsWith("M ") && d.includes(" A ") && d.endsWith(" Z"));
  }
});
