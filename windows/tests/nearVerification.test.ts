import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const read = (rel: string) => readFileSync(resolve(root, rel), "utf8");

test("NEAR AI Windows/Linux streaming & attestation UX enforces honest two-stage verification and zero pagination", () => {
  const chatView = read("src/views/ChatView.tsx");
  const details = read("src/components/ChatTurnDetails.tsx");
  const traces = read("src/components/NearTracesModal.tsx");
  const cloud = read("src/views/PrivateCloudView.tsx");
  const types = read("src/types/cloak.ts");

  assert.match(chatView, /Streaming · E2EE v4 · Unverified until complete/);
  assert.match(chatView, /requireNearSignature=\{state\.firewallSnapshot\.nearRequireSignature\}/);
  assert.match(chatView, /attestationSummary=\{msg\.attestationSummary\}/);
  assert.match(chatView, /attestationSummary=\{sentReply\?\.attestationSummary\}/);

  assert.match(details, /Verifying Ed25519 signature before display/);
  assert.match(details, /Verified · Intel TDX \+ GPU \+ Ed25519/);
  assert.match(details, /NEAR Attestation & Signature Proof/);
  assert.match(details, /Hardware \(NEAR TEE\)/);
  assert.match(details, /not model weights or host non-retention/);

  assert.doesNotMatch(traces, /\bPaginatedList\b/);
  assert.doesNotMatch(traces, /nearChats\.slice\(0,\s*12\)/);

  assert.match(types, /gatewayTlsSha256\?:\s*string \| null/);
  assert.match(cloud, /Gateway TLS/);
  assert.match(cloud, /not model weights or host non-retention/);

  for (const [name, src] of [["ChatView", chatView], ["ChatTurnDetails", details], ["NearTracesModal", traces], ["PrivateCloudView", cloud]]) {
    assert.doesNotMatch(src, /fail[- ]?closed/i, `${name} must never leak internal jargon`);
  }
});
