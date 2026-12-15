import test from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { resolve } from "node:path";

const REPO_ROOT = resolve(import.meta.dirname, "../..");
const LOGOS_DIR = resolve(REPO_ROOT, "windows/public/logos");
const PROVIDER_LOGOS_TSX = resolve(REPO_ROOT, "windows/src/components/ProviderLogos.tsx");

const FORBIDDEN_PREVIEW_TOKENS = ["aztec", "tacit", "starfish", "seal"];

test("bundled Windows/Linux logos exist, are compact, and contain zero dev-preview leaks", () => {
  const src = readFileSync(PROVIDER_LOGOS_TSX, "utf8");
  const referenced = Array.from(src.matchAll(/(?:file|light|dark):\s*"([^"]+)"/g), (m) => m[1]).sort();
  assert.ok(referenced.length >= 26, `expected >= 26 logo files, got ${referenced.length}`);

  const diskFiles = readdirSync(LOGOS_DIR).sort();
  assert.deepEqual(diskFiles, referenced, "windows/public/logos files must match ProviderLogos.tsx asset table");

  for (const file of diskFiles) {
    const lower = file.toLowerCase();
    for (const token of FORBIDDEN_PREVIEW_TOKENS) {
      assert.equal(lower.includes(token), false, `dev-only preview token "${token}" must not be bundled in ${file}`);
    }
    const full = resolve(LOGOS_DIR, file);
    const size = statSync(full).size;
    assert.ok(size > 100 && size <= 64 * 1024, `${file} must be non-empty and <= 64 KiB (got ${size} B)`);
    if (file.endsWith(".svg")) {
      const svg = readFileSync(full, "utf8");
      assert.match(svg, /<svg\b/i, `${file} must be a valid SVG`);
      assert.doesNotMatch(svg, /prefers-color-scheme/i, `${file} must not embed @media prefers-color-scheme`);
    }
  }
});

test("zkapi stays the Ethereum diamond inside a circle", () => {
  const src = readFileSync(PROVIDER_LOGOS_TSX, "utf8");
  assert.match(src, /if \(id === "zkapi"\)[\s\S]*?<svg[\s\S]*?<circle[\s\S]*?<path d="M12 5\.4L8\.1 12\.1L12 14\.5L15\.9 12\.1L12 5\.4Z"/);
});
