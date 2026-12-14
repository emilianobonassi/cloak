import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import type { Chat } from "../src/lib/chatHistory.ts";
import {
  LOCAL_TOKEN_LEDGER_TOOLTIP,
  buildCloudProviderShareArtifact,
  buildPrivacyShieldShareArtifact,
  buildXIntentUrl,
  canonicalShareProviderId,
  cleanShareUrl,
  cloakAppPlatformFooter,
  formatCompactTokens,
  hydrateCloudProviderTokens,
  sanitizeShareText,
} from "../src/lib/cloakShare.ts";

const ROOT = path.resolve(import.meta.dirname, "..");

test("Cloak Share privacy guard strips secrets, local paths, Private Funds terms, and UTM params", () => {
  const dirty = "Key sk-live-abcdef1234567890 and xoxb-1234567890-abcdef at /Users/sean/secret.env and C:\\Users\\sean\\.ssh\\id_rsa plus railgun shielded balance";
  const cleaned = sanitizeShareText(dirty);
  assert.doesNotMatch(cleaned, /sk-live-/);
  assert.doesNotMatch(cleaned, /xoxb-/);
  assert.doesNotMatch(cleaned, /\/Users\/sean/);
  assert.doesNotMatch(cleaned, /C:\\Users\\sean/);
  assert.doesNotMatch(cleaned, /railgun/i);
  assert.doesNotMatch(cleaned, /shielded balance/i);

  assert.equal(
    cleanShareUrl("https://regents.sh/cloak?utm_source=x&utm_campaign=launch&ref=123#cloud"),
    "https://regents.sh/cloak#cloud",
  );
  assert.equal(cleanShareUrl("https://evil.example.com/phish"), "https://regents.sh/cloak");

  const intent = buildXIntentUrl("Routed 1.2M tokens via NEAR AI", "https://regents.sh/cloak?utm_medium=social");
  assert.match(intent, /^https:\/\/x\.com\/intent\/tweet\?/);
  assert.doesNotMatch(intent, /utm_/);
});

test("Cloak Share local-only lifetime token ledger hydrates across route aliases and stays monotonic", () => {
  assert.equal(canonicalShareProviderId("tempo"), "boundless");
  assert.equal(canonicalShareProviderId("orbio_incognito"), "orbio");
  assert.equal(canonicalShareProviderId("opengradient_verified"), "opengradient");
  assert.equal(canonicalShareProviderId("local"), null);

  const sampleChats = [
    {
      id: "c1",
      title: "Cloud chat",
      route: "near",
      model: "deepseek-v3",
      createdAt: "2026-12-14T00:00:00Z",
      updatedAt: "2026-12-14T00:00:00Z",
      messages: [
        { id: "m1", role: "user", content: "hi", route: "near", model: "deepseek-v3", timestamp: "2026-12-14T00:00:00Z" },
        { id: "m2", role: "assistant", content: "ok", route: "near", model: "deepseek-v3", timestamp: "2026-12-14T00:00:01Z", tokens: { input: 1200, output: 800 } },
        { id: "m3", role: "assistant", content: "ok", route: "tempo", model: "claude-sonnet", timestamp: "2026-12-14T00:00:02Z", tokens: { input: 5000, output: 7500 } },
      ],
    },
  ] as unknown as Chat[];

  const hydrated = hydrateCloudProviderTokens(sampleChats, {
    near: { inputTokens: 9000, outputTokens: 1000, requestCount: 12, lastModel: "qwen" },
  });
  assert.equal(hydrated.near.inputTokens, 9000);
  assert.equal(hydrated.near.outputTokens, 1000);
  assert.equal(hydrated.boundless.inputTokens, 5000);
  assert.equal(hydrated.boundless.outputTokens, 7500);
  assert.equal(formatCompactTokens(hydrated.boundless.inputTokens + hydrated.boundless.outputTokens), "12.5K");
  assert.match(LOCAL_TOKEN_LEDGER_TOOLTIP, /locally on this device only/i);
});

test("Cloak Share platform footers and artifacts brand Windows, Linux, and macOS cleanly", () => {
  assert.equal(cloakAppPlatformFooter("windows"), "Cloak app on Windows");
  assert.equal(cloakAppPlatformFooter("linux"), "Cloak app on Linux");
  assert.equal(cloakAppPlatformFooter("macos"), "Cloak app on macOS");

  const cloudCard = buildCloudProviderShareArtifact({
    providerId: "venice",
    providerName: "Venice",
    railSummary: "Base USDC · zero-retention",
    privacyLabels: ["Zero Retention", "Tor"],
    totals: { inputTokens: 800_000, outputTokens: 450_000, requestCount: 42, lastModel: "qwen3" },
    platform: "linux",
  });
  assert.equal(cloudCard.heroValue, "1.3M tokens");
  assert.match(cloudCard.defaultPostText, /Cloak on Linux/);
  assert.equal(cloudCard.privacyNote, LOCAL_TOKEN_LEDGER_TOOLTIP);

  const shieldCard = buildPrivacyShieldShareArtifact({
    blockedCount: 3,
    redactedCount: 9,
    totalCount: 44,
    platform: "windows",
  });
  assert.equal(shieldCard.heroValue, "12 protected");
  assert.match(shieldCard.defaultPostText, /Windows/);
});

test("Private Funds views contain zero share UI on Windows and Linux", () => {
  for (const rel of ["src/views/ShieldedWalletView.tsx", "src/views/ZcashWalletView.tsx"]) {
    const src = fs.readFileSync(path.join(ROOT, rel), "utf8");
    assert.doesNotMatch(src, /CloakShareModal|cloakShare|buildCloudProviderShareArtifact/, `${rel} must never expose share UI`);
  }
  const cap = fs.readFileSync(path.join(ROOT, "src-tauri", "capabilities", "default.json"), "utf8");
  assert.match(cap, /https:\/\/x\.com\/intent\/tweet\*/, "Tauri opener capability must allow https://x.com/intent/tweet*");
});
