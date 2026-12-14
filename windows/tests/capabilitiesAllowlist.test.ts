import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";

const ROOT = path.resolve(import.meta.dirname, "..");
const CAPABILITY_PATH = path.join(ROOT, "src-tauri", "capabilities", "default.json");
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
  const hrefRe = /<a\b[^>]*\bhref="(https:\/\/[^"]+)"/g;
  for (const file of collectSourceFiles(SRC_ROOT)) {
    const content = fs.readFileSync(file, "utf8");
    for (const match of content.matchAll(hrefRe)) {
      const url = match[1];
      if (!matchers.some((rx) => rx.test(url))) {
        missing.push(`${path.relative(ROOT, file)}: ${url}`);
      }
    }
  }
  // Also explicitly verify key external links defined via constants (OpenFace, Venice, op-broker, Agents).
  const keyUrls = [
    "https://openface.co",
    "https://openface.co/models/demo",
    "https://github.com/openface-ai/openface",
    "https://github.com/TheFreeIntelligenceCompany/modeltorrent",
    "https://github.com/ikatson/rqbit",
    "https://github.com/nearai/op-broker",
    "https://github.com/TraceCommons/trace-commons",
    "https://gateway.near.ai",
    "https://venice.ai/token",
    "https://venice.ai/settings/api",
    "https://diem-calculator.venice.ai",
    "https://console.darkbloom.dev/",
    "https://antscan.co/api/marketplace?limit=5000",
    "https://faucet.testnet.z.cash",
    "https://regents.sh/account/agents",
  ];
  for (const url of keyUrls) {
    if (!matchers.some((rx) => rx.test(url))) {
      missing.push(`required constant URL: ${url}`);
    }
  }
  assert.deepEqual(missing, [], `Missing opener:allow-open-url entries:\n${missing.join("\n")}`);
});
