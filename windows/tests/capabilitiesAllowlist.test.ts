import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { parsePolicySource } from "../src/lib/format.ts";

const ROOT = path.resolve(import.meta.dirname, "..");
const REPO_ROOT = path.resolve(ROOT, "..");
const CAPABILITY_PATH = path.join(ROOT, "src-tauri", "capabilities", "default.json");
const CATALOG_PATH = path.join(REPO_ROOT, "reference", "provider-catalog.v1.json");
const SRC_ROOT = path.join(ROOT, "src");

function globToRegExp(pattern: string): RegExp {
  const escaped = pattern.replace(/[.+?^${}()|[\]\\]/g, "\\$&").replace(/\*/g, ".*");
  return new RegExp(`^${escaped}$`);
}

function collectSourceFiles(dir: string): string[] {
  const out: string[] = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === "dev") continue;
      out.push(...collectSourceFiles(full));
    } else if (/\.(ts|tsx)$/.test(entry.name) && !/Fixtures\.ts$/.test(entry.name)) {
      out.push(full);
    }
  }
  return out;
}

test("capabilities/default.json opener:allow-open-url covers all static external links in windows/src", () => {
  const cap = JSON.parse(fs.readFileSync(CAPABILITY_PATH, "utf8")) as {
    permissions: Array<string | { identifier: string; allow?: Array<{ url: string }> }>;
  };
  const opener = cap.permissions.find(
    (p): p is { identifier: string; allow: Array<{ url: string }> } =>
      typeof p === "object" && p.identifier === "opener:allow-open-url" && Array.isArray(p.allow),
  );
  assert.ok(opener, "opener:allow-open-url permission must exist");
  const matchers = opener.allow.map((entry) => globToRegExp(entry.url));

  const missing: string[] = [];
  const hrefRe = /<(?:a|OutsideLink)\b[^>]*\bhref="(https:\/\/[^"]+)"/g;
  for (const file of collectSourceFiles(SRC_ROOT)) {
    const content = fs.readFileSync(file, "utf8");
    for (const match of content.matchAll(hrefRe)) {
      const url = match[1];
      if (!matchers.some((rx) => rx.test(url))) {
        missing.push(`${path.relative(ROOT, file)}: ${url}`);
      }
    }
  }
  // Verify every provider policySource URL from reference/provider-catalog.v1.json is cleanly separated and allowed.
  const catalog = JSON.parse(fs.readFileSync(CATALOG_PATH, "utf8")) as {
    providers: Array<{ id: string; privacyMatrix?: { retentionPolicy?: { policySource?: string } } }>;
  };
  for (const p of catalog.providers) {
    const raw = p.privacyMatrix?.retentionPolicy?.policySource ?? "";
    const parsed = parsePolicySource(raw);
    if (parsed.url) {
      assert.equal(/\s|%20/.test(parsed.url), false, `${p.id} policy URL must not absorb caveat prose: ${parsed.url}`);
      if (!matchers.some((rx) => rx.test(parsed.url))) {
        missing.push(`provider-catalog.v1.json (${p.id}): ${parsed.url}`);
      }
    }
  }
  // Also explicitly verify key external links defined via constants (OpenFace, Venice, op-broker, Agents, OAuth).
  const keyUrls = [
    "https://openface.co",
    "https://openface.co/models/demo",
    "https://github.com/openface-ai/openface",
    "https://github.com/TheFreeIntelligenceCompany/modeltorrent",
    "https://github.com/ikatson/rqbit",
    "https://github.com/nearai/op-broker",
    "https://developer.1password.com/docs/cli/get-started/",
    "https://github.com/TraceCommons/trace-commons",
    "https://gateway.near.ai",
    "https://venice.ai/token",
    "https://venice.ai/settings/api",
    "https://diem-calculator.venice.ai",
    "https://console.darkbloom.dev/",
    "https://antscan.co/api/marketplace?limit=5000",
    "https://faucet.testnet.z.cash",
    "https://regents.sh/account/agents",
    "https://chat.opengradient.ai/cli-auth?callback=http%3A%2F%2F127.0.0.1%3A8742",
    "https://openrouter.ai/auth?callback_url=http%3A%2F%2F127.0.0.1%3A8742",
  ];
  for (const url of keyUrls) {
    if (!matchers.some((rx) => rx.test(url))) {
      missing.push(`required constant URL: ${url}`);
    }
  }
  assert.deepEqual(missing, [], `Missing opener:allow-open-url entries:\n${missing.join("\n")}`);
});
