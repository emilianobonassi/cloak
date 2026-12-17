import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const WINDOWS_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const REPO_ROOT = path.resolve(WINDOWS_ROOT, "..");

test("Gray.ai brand logo assets exist and use expected formats", () => {
  const svgPath = path.join(WINDOWS_ROOT, "public/logos/gray.svg");
  const pngPath = path.join(REPO_ROOT, "app/Sources/RegentsCloak/Resources/Logos/gray.png");
  assert.equal(fs.existsSync(svgPath), true, "windows/public/logos/gray.svg must exist");
  assert.equal(fs.existsSync(pngPath), true, "app/.../Logos/gray.png must exist");
  const svg = fs.readFileSync(svgPath, "utf8");
  assert.match(svg, /viewBox="0 0 180 180"/);
  const png = fs.readFileSync(pngPath);
  assert.deepEqual(Array.from(png.subarray(0, 8)), [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
});

test("GrayPanel enforces generation tokens, isVisible cleanup, and plain-English public copy", () => {
  const src = fs.readFileSync(path.join(WINDOWS_ROOT, "src/components/GrayPanel.tsx"), "utf8");
  assert.match(src, /genRef/);
  assert.match(src, /if \(!isVisible\)/);
  assert.match(src, /invalidateAll\(true\)/);
  assert.match(src, /1 gCREDIT = \$1\.00 USD/);
  assert.doesNotMatch(src, /fail[- ]closed|failing closed/i);
  assert.doesNotMatch(src, /\$1\.00\/token/);
});

test("Gray.ai backend receipt wording avoids $1.00/token ambiguity", () => {
  const trustProofs = fs.readFileSync(
    path.join(WINDOWS_ROOT, "src-tauri/src/trust_proofs.rs"),
    "utf8",
  );
  assert.match(trustProofs, /1 gCREDIT = \$1\.00 USD on MegaETH/);
  assert.doesNotMatch(trustProofs, /\$1\.00\/token/);
});
