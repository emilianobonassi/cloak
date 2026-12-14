import test from "node:test";
import assert from "node:assert/strict";
import {
  normalizeHostLabelCommit,
  phalaReceiptBadge,
  secretsBrokerRemoteAccess,
  type PhalaReceiptSummary,
} from "../src/types/cloak.ts";

test("secretsBrokerRemoteAccess allows remote tunnels only in privateCloud without Offline Session", () => {
  assert.deepEqual(
    secretsBrokerRemoteAccess({ securityProfile: "privateCloud", offlineSessionEnforced: false }),
    { allowed: true, blockedReason: null },
  );
  assert.deepEqual(
    secretsBrokerRemoteAccess({ securityProfile: "privateCloud" }),
    { allowed: true, blockedReason: null },
  );

  const localOnly = secretsBrokerRemoteAccess({ securityProfile: "localOnly", offlineSessionEnforced: false });
  assert.equal(localOnly.allowed, false);
  assert.match(localOnly.blockedReason ?? "", /Local-only/);

  const anonCloud = secretsBrokerRemoteAccess({ securityProfile: "anonCloud", offlineSessionEnforced: false });
  assert.equal(anonCloud.allowed, false);
  assert.match(anonCloud.blockedReason ?? "", /Cloud allowed/);

  const offline = secretsBrokerRemoteAccess({ securityProfile: "privateCloud", offlineSessionEnforced: true });
  assert.equal(offline.allowed, false);
  assert.match(offline.blockedReason ?? "", /Offline Session/);
});

test("normalizeHostLabelCommit trims updates, ignores no-ops, and restores fallback on blank input", () => {
  assert.deepEqual(normalizeHostLabelCommit("  gpu-box  ", "devbox"), {
    next: "gpu-box",
    resetValue: "gpu-box",
  });
  assert.deepEqual(normalizeHostLabelCommit("devbox", "devbox"), {
    next: null,
    resetValue: "devbox",
  });
  assert.deepEqual(normalizeHostLabelCommit("   ", "gpu-box"), {
    next: null,
    resetValue: "gpu-box",
  });
  assert.deepEqual(normalizeHostLabelCommit("", ""), {
    next: null,
    resetValue: "devbox",
  });
});

test("phalaReceiptBadge formats short commit and attribution tooltip matching macOS TrustProofsView", () => {
  assert.equal(phalaReceiptBadge(null), null);
  assert.equal(phalaReceiptBadge(undefined), null);

  const summary: PhalaReceiptSummary = {
    appId: "app_phala_aci_0123",
    composeSha256: "a".repeat(64),
    keyId: "kid_1",
    keysetDigest: "b".repeat(64),
    passedAt: "2026-12-13T18:00:00Z",
    receiptId: "rcpt_phala_42",
    repoCommit: "abcdef1234567890",
    repoUrl: "https://github.com/Phala-Network/phala-cloud-aci",
    requestSha256: "c".repeat(64),
    responseSha256: "d".repeat(64),
    servedAt: "2026-12-13T18:00:05Z",
    upstreamHosts: ["tee-01.phala.network"],
  };

  assert.deepEqual(phalaReceiptBadge(summary), {
    label: "Phala ACI · abcdef1",
    title: "Verified Phala gateway attestation (app_phala_aci_0123) and signed receipt rcpt_phala_42.",
  });
  assert.equal(phalaReceiptBadge({ ...summary, repoCommit: "   " }), null);
});
