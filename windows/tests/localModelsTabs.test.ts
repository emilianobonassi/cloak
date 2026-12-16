import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import {
  LOCAL_MODEL_CATEGORIES,
  NON_SCIENTIFIC_CANDIDATES,
  SCIENTIFIC_CANDIDATES,
  UNCENSORED_CANDIDATES,
  externalDecisionLaunchCommands,
  isCatalogVisibleOnDesktop,
  isExternalDecisionModel,
  isGgufRunnable,
  resolveLocalModelCategory,
} from "../src/lib/modelCandidates.ts";

const REPO_ROOT = path.resolve(import.meta.dirname, "../..");

test("Available local model categories match the 5 requested tabs in order", () => {
  assert.deepEqual(
    LOCAL_MODEL_CATEGORIES.map((c) => [c.id, c.label]),
    [
      ["fastDecisions", "Fast Decisions"],
      ["everydayAgentic", "Everyday, Agentic"],
      ["smarterSlower", "Smarter, Slower"],
      ["scientific", "Scientific"],
      ["uncensoredAbliterated", "Uncensored / Abliterated"],
    ],
  );
  assert.ok(SCIENTIFIC_CANDIDATES.some((m) => m.id === "bioemu2-mlx"));
  assert.ok(UNCENSORED_CANDIDATES.some((m) => m.id === "inkling-mini-unbound"));
  assert.equal(NON_SCIENTIFIC_CANDIDATES.some((m) => m.id === "inkling-mini-unbound"), false);
  assert.equal(resolveLocalModelCategory({ id: "deepseek-v41-flash-1214-abliterated-mlx-4bit", role: "specialist" }), "uncensoredAbliterated");
  assert.equal(resolveLocalModelCategory({ id: "glm-5.3-flash-uncensored", role: "everyday" }), "uncensoredAbliterated");
});

test("NVIDIA Nemotron-3.5-Decision-8B-NVFP4 is visible in Fast Decisions, never llama.cpp runnable, with honest vLLM/SGLang commands", () => {
  const nemotron = {
    id: "nvidia-nemotron-3.5-decision-8b-nvfp4",
    role: "fastSmall",
    catalogCategory: "fastDecisions" as const,
    engine: "vllm/sglang",
    repo: "nvidia/NVIDIA-Nemotron-3.5-Decision-8B-NVFP4",
    filename: "model.safetensors",
    installed: false,
    isUserOverride: false,
  };
  assert.equal(isGgufRunnable(nemotron), false);
  assert.equal(isExternalDecisionModel(nemotron), true);
  assert.equal(isCatalogVisibleOnDesktop(nemotron), true);
  assert.equal(resolveLocalModelCategory(nemotron), "fastDecisions");

  const remoteCmds = externalDecisionLaunchCommands(nemotron, "/Users/test/models");
  assert.equal(remoteCmds.vllm, "vllm serve nvidia/NVIDIA-Nemotron-3.5-Decision-8B-NVFP4 --port 8000");
  assert.match(remoteCmds.sglang, /sglang\.launch_server --model-path nvidia\/NVIDIA-Nemotron-3\.5-Decision-8B-NVFP4/);

  const stagedCmds = externalDecisionLaunchCommands({ ...nemotron, installed: true }, "C:\\Users\\Test\\models");
  assert.equal(stagedCmds.vllm, "vllm serve C:\\Users\\Test\\models\\nvidia-nemotron-3.5-decision-8b-nvfp4 --port 8000");
});

test("reference/models.json and reference/tested-local-models.json pin verified Nemotron NVFP4 hashes and categories", () => {
  const modelsJson = JSON.parse(fs.readFileSync(path.join(REPO_ROOT, "reference/models.json"), "utf8"));
  const entry = modelsJson.models.find((m: { name: string }) => m.name === "nvidia-nemotron-3.5-decision-8b-nvfp4");
  assert.ok(entry, "missing nvidia-nemotron-3.5-decision-8b-nvfp4 in reference/models.json");
  assert.equal(entry.revision, "ef1a265d1bb1cf78685ef48cf249a9e3e0b28535");
  assert.equal(entry.license, "openmdw-1.1");
  assert.equal(entry.engine, "vllm/sglang");
  assert.equal("answers" in entry, false, "must not enter macOS chat answer_models");
  assert.equal(entry.files.length, 10);
  const sumBytes = entry.files.reduce((acc: number, f: { size: number }) => acc + f.size, 0);
  assert.equal(sumBytes, 7107401161);
  assert.equal(entry.total_bytes, 7107401161);
  assert.equal(entry.files[0].sha256, "a2da22b9a29275b583ada99ddbf7022c9d8c142c37a917c53ad1d7fb4db2c443");
  assert.equal(entry.files[1].sha256, "623c34567aebb18582765289fbe23d901c62704d6518d71866e0e58db892b5b7");

  const tested = JSON.parse(fs.readFileSync(path.join(REPO_ROOT, "reference/tested-local-models.json"), "utf8"));
  for (const rec of tested) {
    assert.ok(
      ["fastDecisions", "everydayAgentic", "smarterSlower", "scientific", "uncensoredAbliterated"].includes(rec.catalogCategory),
      `missing or invalid catalogCategory on ${rec.id}`,
    );
  }
  const tNem = tested.find((r: { id: string }) => r.id === "nvidia-nemotron-3.5-decision-8b-nvfp4");
  assert.ok(tNem && tNem.catalogCategory === "fastDecisions" && tNem.downloadGB === 7.11 && tNem.workingMemoryGB === 9.0);
  const unbound = tested.find((r: { id: string }) => r.id === "inkling-mini-unbound");
  assert.ok(unbound && unbound.catalogCategory === "uncensoredAbliterated");
  for (const [id, dl, ram] of [
    ["deepseek-v41-flash-1214-abliterated-mlx-4bit", 458.7, 512],
    ["deepseek-v41-flash-1214-abliterated-mlx-3bit", 364.3, 512],
    ["deepseek-v41-flash-1214-abliterated-mlx-2bit", 212.2, 256],
  ] as const) {
    const rec = tested.find((r: { id: string }) => r.id === id);
    assert.ok(
      rec
        && rec.catalogCategory === "uncensoredAbliterated"
        && rec.repo === "orcarouter/DeepSeek-V4.1-Flash-1214-abliterated-MLX"
        && rec.revision === "778b94fb1e705cdcb234e1fee141b97fbbd9c5e8"
        && rec.license === "MIT"
        && rec.builtInModelName === null
        && rec.downloadGB === dl
        && rec.minMacRAMGiB === ram,
      `invalid OrcaRouter MLX entry for ${id}`,
    );
  }
});
