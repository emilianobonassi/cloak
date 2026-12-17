import { copyFile, mkdir } from "node:fs/promises";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const at = (rel) => new URL(rel, import.meta.url);
const pathOf = (url) => fileURLToPath(url);
const run = (cmd, args, opts = {}) => execFileSync(cmd, args, { stdio: "inherit", ...opts });
const uv = (script, out) => run("uv", ["run", "--python", "3.13", pathOf(at(script)), pathOf(out)]);
const cargoBin = async (cwd, target, bin, outDir, extra = []) => {
  run("cargo", ["build", "--release", "--locked", ...extra, "--target-dir", pathOf(target)], { cwd: pathOf(at(cwd)) });
  await mkdir(outDir, { recursive: true });
  await copyFile(new URL(`release/${bin}`, target), new URL(bin, outDir));
};

const guestDst = at("../src-tauri/target/installer-guest/");
await mkdir(guestDst, { recursive: true });
for (const name of ["Image", "initrd.gz"]) await copyFile(new URL(name, at("../../guest/build/amd64/")), new URL(name, guestDst));

uv("../../web-tools/build.py", at("../src-tauri/target/web-tools"));
uv("./stage-llama.py", at("../src-tauri/target/llama-runtime"));

// Cloud & Private Funds helpers (NEAR, Boundless/Venice sender, Private Funds wallet, Tor, and iOS Companion handoff), pinned together.
const binaries = at("../src-tauri/target/cloud-binaries/");
// Unified confined Cloak Agent & passage-selection worker (`cloak-agent.exe`), built with agent-worker/rust-toolchain.toml.
await cargoBin("../../agent-worker/", at("../src-tauri/target/agent-worker-build/"), "cloak-agent.exe", binaries, ["--bin", "cloak-agent"]);
const nanocodeLicenses = new URL("Nanocode-Licenses/", binaries);
await mkdir(nanocodeLicenses, { recursive: true });
for (const lic of ["LICENSE-APACHE", "LICENSE-MIT"]) {
  await copyFile(new URL(lic, at("../../agent-worker/THIRD_PARTY_LICENSES/nanocode/")), new URL(lic, nanocodeLicenses));
}
await cargoBin("../../guest/near/", at("../src-tauri/target/near-build/"), "cloak-near.exe", binaries);
await cargoBin("../../guest/sender/", at("../src-tauri/target/sender-build/"), "cloak-sender.exe", binaries);
await cargoBin("../../wallet/", at("../src-tauri/target/wallet-build/"), "cloak-wallet.exe", binaries, ["-p", "cloak-wallet", "--bin", "cloak-wallet"]);
uv("./stage-tor.py", binaries);

const archKey = process.env.TAURI_ENV_ARCH || process.arch;
const handoffArch = { x64: "amd64", x86_64: "amd64", arm64: "arm64", aarch64: "arm64" }[archKey];
if (!handoffArch) throw new Error(`Unsupported Windows architecture for cloak-handoff: ${archKey}`);
run("go", ["build", "-trimpath", "-o", pathOf(new URL("cloak-handoff.exe", binaries)), "."], {
  cwd: pathOf(at("../../handoff/")),
  env: { ...process.env, CGO_ENABLED: "0", GOOS: "windows", GOARCH: handoffArch },
});

// `cloak.exe` gets its own PATH folder so no helper sits on PATH beside it.
await cargoBin("../../core/", at("../src-tauri/target/cli-build/"), "cloak.exe", at("../src-tauri/target/cloak-cli/"), ["--package", "cloak-cli"]);
// Confined Model Swarm / OpenFace P2P worker (`cloak-share-worker.exe`), bundled into `binaries/` and launched inside Windows AppContainer.
await cargoBin("../../core/", at("../src-tauri/target/cli-build/"), "cloak-share-worker.exe", binaries, ["--package", "cloak-model-share", "--bin", "cloak-share-worker"]);
