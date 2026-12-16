import assert from "node:assert/strict";
import test from "node:test";
import {
  binaryStateLabel,
  createRevisionGuard,
  filterGnosisVpnDestinations,
  gnosisVpnStatusHeadline,
  shortMiddleAddress,
  type GnosisVpnDestinationDto,
  type GnosisVpnWorkspaceSnapshotDto,
} from "../src/lib/gnosisVpn.ts";
import { computeVirtualWindow } from "../src/lib/virtualWindow.ts";

function makeDest(
  id: string,
  displayName: string,
  country: string | null,
  readyToConnect: boolean,
): GnosisVpnDestinationDto {
  return {
    id,
    displayName,
    description: null,
    country,
    address: "0x1111111111111111111111111111111111111111",
    hops: 2,
    source: "discovered",
    healthState: readyToConnect ? "ready" : "no_route",
    readyToConnect,
    percentOfBest: readyToConnect ? 95 : null,
    quickProbeRttMs: readyToConnect ? 45 : null,
    slotsAvailable: readyToConnect ? 10 : null,
    slotsTotal: readyToConnect ? 20 : null,
    serverVersion: "1.4.2",
    lastError: null,
    isRecent: false,
    isActive: false,
  };
}

function makeSnapshot(
  reachability: string,
  phase: string,
  stalled = false,
): GnosisVpnWorkspaceSnapshotDto {
  return {
    revision: 1,
    policyEpoch: 2,
    posture: {
      connectAllowed: reachability === "ready",
      disconnectAllowed: true,
      code: "allowed",
      reason: null,
      securityProfile: "privateCloud",
      offlineSessionEnforced: false,
      cloakTorRunning: true,
      requiresTeardown: false,
    },
    verification: {
      ctlVerified: true,
      allDiscoveredVerified: true,
      socketPath: "/var/run/gnosisvpn.sock",
      socketExists: true,
      binaries: [],
      installGuide: {
        platform: "linux",
        nativeDaemonSupported: true,
        latestReleaseVersion: "1.4.2",
        genesisUrl: "https://genesis.vpn.gnosis.eth.limo/",
        releasesUrl: "https://github.com/gnosis/gnosis_vpn/releases/latest",
        repoUrl: "https://github.com/gnosis/gnosis_vpn-client",
        gpgKeyId: "84F73FEA46D10972",
        gpgFingerprint: "9A30 8031 FD3B FE8E DBF5 076D 84F7 3FEA 46D1 0972",
        summary: "Install guide",
        steps: [],
      },
    },
    daemon: {
      reachability,
      serviceErrorCode: null,
      message: null,
      runMode: "running",
      hoprStatus: "running",
      mode: "normal",
      connection: {
        phase,
        destinationId: phase === "connected" ? "berlin-a1b2" : null,
        sinceUnixMs: null,
        stepLabel: phase === "connecting" ? "Opening WireGuard + HOPR tunnel" : null,
        tunnelPingRttMs: phase === "connected" ? 42 : null,
        stalled,
        pixPhase: "funded",
        issue: null,
      },
      destinations: [],
      otherVpns: [],
      funding: {
        readiness: "ready",
        chainId: 100,
        chainName: "Gnosis Chain",
        channelsOutCount: 2,
        needsSafeFunding: false,
        needsNodeGas: false,
        summary: "Safe funded",
      },
    },
    proposals: [],
    torVsMixnet: [],
    boundaryNotice: "Separate from Cloak Tor.",
  };
}

test("filterGnosisVpnDestinations filters by country, ID, and readyOnly", () => {
  const list = [
    makeDest("berlin-a1b2", "Berlin Exit", "DE", true),
    makeDest("zurich-c3d4", "Zurich Exit", "CH", false),
    makeDest("amsterdam-e5f6", "Amsterdam Exit", "NL", true),
  ];

  assert.deepEqual(
    filterGnosisVpnDestinations(list, "", true).map((d) => d.id),
    ["berlin-a1b2", "amsterdam-e5f6"],
  );
  assert.deepEqual(
    filterGnosisVpnDestinations(list, "CH", false).map((d) => d.id),
    ["zurich-c3d4"],
  );
  assert.deepEqual(filterGnosisVpnDestinations(list, "CH", true), []);
});

test("computeVirtualWindow slices 1,200 exits into a bounded O(1) window", () => {
  const win = computeVirtualWindow(1200, 6400, 320, 64, 4);
  assert.equal(win.start, 96);
  assert.equal(win.end, 109);
  assert.equal(win.padTop, 96 * 64);
  assert.equal(win.padBottom, (1200 - 109) * 64);
  assert.ok(win.end - win.start <= 15);

  const empty = computeVirtualWindow(0, 0, 320, 64, 4);
  assert.equal(empty.padTop, 0);
  assert.equal(empty.padBottom, 0);
  assert.equal(empty.end, 0);
});

test("createRevisionGuard rejects stale generation tokens and regressing revisions", () => {
  const guard = createRevisionGuard();
  const gen0 = guard.currentGeneration();
  assert.equal(guard.accept(gen0, 5), true);
  assert.equal(guard.accept(gen0, 4), false);

  const gen1 = guard.invalidate();
  assert.notEqual(gen1, gen0);
  assert.equal(guard.isCurrent(gen0), false);
  assert.equal(guard.accept(gen0, 6), false);
  assert.equal(guard.accept(gen1, 6), true);
});

test("gnosisVpnStatusHeadline and formatting helpers produce clean human labels", () => {
  assert.equal(
    gnosisVpnStatusHeadline(makeSnapshot("inUseByOtherUser", "disconnected")),
    "In use by another local user",
  );
  assert.equal(
    gnosisVpnStatusHeadline(makeSnapshot("ready", "connected")),
    "Connected to berlin-a1b2",
  );
  assert.equal(
    gnosisVpnStatusHeadline(makeSnapshot("ready", "connected", true)),
    "Tunnel stalled (berlin-a1b2)",
  );
  assert.equal(
    gnosisVpnStatusHeadline(makeSnapshot("workerOffline", "disconnected")),
    "Worker idle — ready to start",
  );
  assert.equal(
    shortMiddleAddress("0x1234567890abcdef1234567890abcdef12345678"),
    "0x123456…345678",
  );
  assert.equal(binaryStateLabel("hashMismatch"), "Checksum mismatch");
  assert.equal(binaryStateLabel("verified"), "Verified");
});
