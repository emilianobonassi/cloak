#!/usr/bin/env node
/**
 * Portable frontend test discovery & runner for Regents Cloak (macOS, Linux, Windows).
 *
 * Replaces the hand-maintained partial filename list in `windows/package.json` so new
 * `*.test.{ts,mts,mjs,js}` suites under `tests/` and `src/tests/` are automatically
 * executed without bash-only globbing or silent omissions.
 */
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const TEST_ROOTS = ["tests", path.join("src", "tests")];
const IGNORED_DIRS = new Set(["dev-fixtures", "fixtures", "node_modules", "dist"]);
const TEST_FILE_RE = /\.test\.(?:ts|mts|mjs|js)$/;

export function discoverFrontendTests(windowsRoot) {
  const discovered = [];
  const walk = (dir) => {
    if (!fs.existsSync(dir)) return;
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) {
        if (!IGNORED_DIRS.has(entry.name)) walk(full);
      } else if (entry.isFile() && TEST_FILE_RE.test(entry.name)) {
        discovered.push(path.relative(windowsRoot, full).split(path.sep).join("/"));
      }
    }
  };
  for (const rel of TEST_ROOTS) walk(path.join(windowsRoot, rel));
  discovered.sort((a, b) => a.localeCompare(b));
  return discovered;
}

const isMain = () => {
  if (!process.argv[1]) return false;
  try {
    return fs.realpathSync(fileURLToPath(import.meta.url)) === fs.realpathSync(process.argv[1]);
  } catch {
    return false;
  }
};

if (isMain()) {
  const windowsRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
  const files = discoverFrontendTests(windowsRoot);
  if (files.length === 0) {
    console.error("ERROR: discoverFrontendTests found 0 test files under tests/ and src/tests/.");
    process.exit(1);
  }
  const extraArgs = process.argv.slice(2);
  console.log(`[cloak-tests] Running ${files.length} discovered test files:\n  - ${files.join("\n  - ")}`);
  const res = spawnSync(process.execPath, ["--test", ...files, ...extraArgs], {
    cwd: windowsRoot,
    stdio: "inherit",
  });
  if (res.error) {
    console.error(res.error);
    process.exit(1);
  }
  if (res.signal) {
    process.kill(process.pid, res.signal);
  }
  process.exit(res.status ?? 1);
}
