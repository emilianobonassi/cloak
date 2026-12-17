import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import {
  computePqAuditBlockers,
  computeProverBlockers,
  filterRecoveredNotes,
  isNetworkBlockedForTacit,
  isNonZeroAddressHex,
  isNonZeroBytes32Hex,
  isValidProverBasename,
  isValidSha256Hex,
  shortHex,
} from "../src/lib/tacit.ts";

const REPO_ROOT = resolve(import.meta.dirname, "../..");

test("Tacit address, bytes32, and blocker helpers enforce strict validation", () => {
  assert.equal(isNonZeroAddressHex("0x0000000000000000000000000000000000000000"), false);
  assert.equal(isNonZeroAddressHex("0x0000000000000c9e1d42cbd694a1dd3715e22d83"), true);
  assert.equal(isNonZeroBytes32Hex(`0x${"00".repeat(32)}`), false);
  assert.equal(isNonZeroBytes32Hex(`0x${"ab".repeat(32)}`), true);
  assert.equal(shortHex("0x1234567890abcdef1234", 6, 4), "0x1234…1234");
  assert.equal(isNetworkBlockedForTacit("localOnly", false), true);
  assert.equal(isNetworkBlockedForTacit("anonCloud", true), true);
  assert.equal(isNetworkBlockedForTacit("anonCloud", false), false);

  const validSha = "a".repeat(64);
  assert.equal(isValidSha256Hex(validSha), true);
  assert.equal(isValidSha256Hex(`sha256:${validSha.toUpperCase()}`), true);
  assert.equal(isValidSha256Hex("not-a-sha"), false);
  assert.equal(isValidProverBasename("/usr/local/bin/tacit-prover"), true);
  assert.equal(isValidProverBasename("C:\\bin\\tacit-prover.exe"), true);
  assert.equal(isValidProverBasename("/usr/bin/bash"), false);

  const proverBlocked = computeProverBlockers({
    binaryPath: "/usr/bin/bash",
    expectedSha256: "",
    networkBlocked: false,
    clearnetAllowed: false,
    poolMiningOptIn: false,
    payoutAddress: "",
    hasApprovalOp: false,
  });
  assert.equal(proverBlocked.length, 4);

  const poolNeedApproval = computeProverBlockers({
    binaryPath: "/usr/local/bin/tacit-prover",
    expectedSha256: validSha,
    networkBlocked: false,
    clearnetAllowed: true,
    poolMiningOptIn: true,
    payoutAddress: "0x0000000000000c9e1d42cbd694a1dd3715e22d83",
    hasApprovalOp: false,
  });
  assert.equal(poolNeedApproval.length, 1);
  assert.match(poolNeedApproval[0], /Remote Proof-Pool Launch/);

  const localReady = computeProverBlockers({
    binaryPath: "/usr/local/bin/tacit-prover",
    expectedSha256: validSha,
    networkBlocked: false,
    clearnetAllowed: true,
    poolMiningOptIn: false,
    payoutAddress: "",
    hasApprovalOp: true,
  });
  assert.equal(localReady.length, 0);

  const pqBlocked = computePqAuditBlockers({
    networkBlocked: false,
    torRunning: false,
    address: "0xdead",
  });
  assert.equal(pqBlocked.length, 2);
});

test("filterRecoveredNotes searches bookmarks, destinations, and assets", () => {
  const sample = [
    {
      bookmark: "bm-eth-1",
      item: "0x1111",
      block: 10,
      position: 0,
      destination: "0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      example: false,
      chainId: 1,
      totals: { ETH: "100000000" },
      discoveredAt: "2026-12-16T00:00:00Z",
    },
    {
      bookmark: "bm-tac-2",
      item: "0x2222",
      block: 11,
      position: 1,
      destination: "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      example: false,
      chainId: 1,
      totals: { TAC: "500000000" },
      discoveredAt: "2026-12-16T00:00:01Z",
    },
  ];
  assert.equal(filterRecoveredNotes(sample, "").length, 2);
  assert.equal(filterRecoveredNotes(sample, "tac").length, 1);
  assert.equal(filterRecoveredNotes(sample, "bbbb")[0].bookmark, "bm-tac-2");
});

test("TacitView contains zero banned public copy and zero pagination footers", () => {
  const viewSrc = readFileSync(resolve(REPO_ROOT, "windows/src/views/TacitView.tsx"), "utf8");
  const lower = viewSrc.toLowerCase();
  assert.equal(lower.includes("fail-closed"), false);
  assert.equal(lower.includes("fail closed"), false);
  assert.equal(lower.includes("failing closed"), false);
  assert.equal(viewSrc.includes("PaginatedList"), false);
  assert.equal(viewSrc.includes("Show more"), false);
  assert.equal(viewSrc.includes("Confined"), false);
  assert.equal(lower.includes("confined local"), false);
});
