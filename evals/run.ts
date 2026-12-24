#!/usr/bin/env bun
/**
 * UltraLang Reproducible Eval Harness (`./evals`)
 *
 * Usage (from `./evals/`):
 *   bun run evals list
 *   bun run evals browser-llm <model> [--base-url http://127.0.0.1:11434/v1]
 *   bun run evals modules <model> [--base-url http://127.0.0.1:11434/v1]
 *   bun run evals all <model>
 *
 * Or from the repository root:
 *   bun evals/run.ts list
 *   bun evals/run.ts browser-llm <model> [options]
 */
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { createClient, type ClientOptions } from "./lib/client.ts";
import { formatMarkdownTable, type EvalContext, type EvalSuite, type TrialResult } from "./lib/types.ts";
import { browserLlmSuite } from "./suites/browser-llm.ts";
import { modulesSuite } from "./suites/modules.ts";

const EVALS_DIR = resolve(import.meta.dir);
const REPO_ROOT = resolve(EVALS_DIR, "..");

const SUITES: Record<string, EvalSuite> = {
  "browser-llm": browserLlmSuite,
  modules: modulesSuite,
};

const RECOMMENDED_MODELS = [
  { tier: "Browser WebGPU Default (1.5B, 1.1 GB)", id: "qwen2.5-coder:1.5b", note: "80% Pass@1 (~1.5-2.0 s/task); best tiny coding model" },
  { tier: "Browser WebGPU Pro (3B, 2.1 GB)", id: "qwen2.5-coder:3b", note: "80% Pass@3 w/ V2 Spock self-repair" },
  { tier: "Gemini Nano Proxy (4B, 2.5 GB)", id: "gemma3:4b", note: "100% (2/2) Spock protocols, weaker on fn compute" },
  { tier: "Cloudflare Workers AI (Tiny)", id: "@cf/meta/llama-3.2-3b-instruct", note: "Requires CF_ACCOUNT_ID + CF_API_TOKEN" },
  { tier: "Cloud Reference Baseline", id: "@cf/deepseek-ai/deepseek-v4.1-flash-1214", note: "100% (5/5) Pass@1 via opencode-cf / pi" },
];

function printList() {
  console.log("# UltraLang Reproducible Eval Suites (`./evals`)\n");
  console.log("## Available Suites");
  for (const s of Object.values(SUITES)) {
    console.log(`\n- **\`${s.id}\`** — ${s.name}`);
    console.log(`  ${s.description}`);
    console.log(`  Tasks (${s.tasks.length}): ${s.tasks.map((t) => `\`${t.id}\``).join(", ")}`);
  }
  console.log("\n- **`all`** — Runs every registered suite and outputs a combined Markdown summary table + JSON artifact.");

  console.log("\n## Recommended Models");
  console.log("| Tier | Example Model ID | Notes |");
  console.log("| --- | --- | --- |");
  for (const m of RECOMMENDED_MODELS) {
    console.log(`| ${m.tier} | \`${m.id}\` | ${m.note} |`);
  }

  console.log("\n## Examples");
  console.log("```sh");
  console.log("# Local Ollama / vLLM / LM Studio / llama-server (OpenAI-compatible)");
  console.log("bun evals/run.ts browser-llm qwen2.5-coder:1.5b --base-url http://127.0.0.1:11434/v1");
  console.log("");
  console.log("# Direct local GGUF via llama-server (auto-starts & cleans up)");
  console.log("bun evals/run.ts browser-llm /path/to/qwen2.5-coder-1.5b-instruct-q4_k_m.gguf");
  console.log("");
  console.log("# Cloudflare Workers AI (uses CF_ACCOUNT_ID + CF_API_TOKEN)");
  console.log("bun evals/run.ts browser-llm @cf/meta/llama-3.2-3b-instruct");
  console.log("");
  console.log("# Installed `pi` CLI provider (`opencode-cf` default)");
  console.log("bun evals/run.ts all @cf/deepseek-ai/deepseek-v4.1-flash-1214");
  console.log("```");
}

function parseArgs(argv: string[]) {
  const positional: string[] = [];
  const flags: Record<string, string> = {};
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "-h" || a === "--help") {
      flags.help = "true";
    } else if (a.startsWith("--")) {
      const eq = a.indexOf("=");
      if (eq > 0) {
        flags[a.slice(2, eq)] = a.slice(eq + 1);
      } else {
        const next = argv[i + 1];
        if (next && !next.startsWith("--")) {
          flags[a.slice(2)] = next;
          i++;
        } else {
          flags[a.slice(2)] = "true";
        }
      }
    } else {
      positional.push(a);
    }
  }
  return { positional, flags };
}

function resolveUltraBin(flagVal?: string): string {
  const candidates = [
    flagVal,
    process.env.ULTRA_BIN,
    process.env.ULTRAC_BIN,
    Bun.which("ultra") ?? undefined,
    Bun.which("ultrac") ?? undefined,
  ].filter(Boolean) as string[];
  const found = candidates.find((p) => existsSync(p));
  if (!found) {
    throw new Error(
      `Could not find \`ultra\` or \`ultrac\` binary. Set ULTRA_BIN/ULTRAC_BIN, add \`ultra\` to PATH, or pass --ultra-bin <path>.`,
    );
  }
  return resolve(found);
}

async function main() {
  const { positional, flags } = parseArgs(process.argv.slice(2));
  const cmd = positional[0];

  if (!cmd || cmd === "list" || flags.help) {
    printList();
    process.exit(0);
  }

  const suiteIds = cmd === "all" ? Object.keys(SUITES) : [cmd];
  for (const sid of suiteIds) {
    if (!SUITES[sid]) {
      console.error(`Unknown suite: \`${sid}\`. Available: ${Object.keys(SUITES).join(", ")}, all, list`);
      process.exit(1);
    }
  }

  const modelArg = positional[1] ?? flags.model ?? flags.gguf ?? process.env.EVAL_MODEL;
  if (!modelArg) {
    console.error(`Missing <model> argument.\nExample: bun evals/run.ts ${cmd} qwen2.5-coder:1.5b --base-url http://127.0.0.1:11434/v1`);
    process.exit(1);
  }

  const ultraBin = resolveUltraBin(flags["ultra-bin"]);
  const wasmDir = resolve(flags["wasm-dir"] ?? join(EVALS_DIR, ".cache"));
  const maxTurns = Number(flags.turns ?? 3);
  const baseTemp = Number(flags.temp ?? 0.0);
  const repairMode = (flags["repair-mode"] === "v1" ? "v1" : "v2") as "v1" | "v2";
  const taskFilter = flags.tasks ? flags.tasks.split(",").map((s) => s.trim()).filter(Boolean) : null;

  const clientOpts: ClientOptions = {
    model: modelArg,
    backend: (flags.backend as ClientOptions["backend"]) ?? "auto",
    baseUrl: flags["base-url"],
    apiKey: flags["api-key"],
    provider: flags.provider,
    ggufPath: flags.gguf,
    contextSize: flags.context ? Number(flags.context) : 4096,
  };

  const client = await createClient(clientOpts);
  const ctx: EvalContext = {
    repoRoot: REPO_ROOT,
    evalsDir: EVALS_DIR,
    ultraBin,
    wasmDir,
    maxTurns,
    baseTemp,
    repairMode,
    taskFilter,
  };

  console.error(`\n=== UltraLang Evals | suite=${cmd} | model=${client.model} | backend=${client.backend} | turns=${maxTurns} | repair=${repairMode} ===`);

  const allResults: TrialResult[] = [];
  try {
    for (const sid of suiteIds) {
      console.error(`\n--- Suite: ${SUITES[sid].name} (${sid}) ---`);
      const suiteResults = await SUITES[sid].run(client, ctx);
      allResults.push(...suiteResults);
    }
  } finally {
    if (client.close) await client.close();
  }

  const resultsDir = join(EVALS_DIR, "results");
  mkdirSync(resultsDir, { recursive: true });
  const safeModel = client.model.replace(/[^a-zA-Z0-9._-]+/g, "_").slice(0, 64);
  const outPath = join(resultsDir, `${cmd}-${safeModel}-${Date.now()}.json`);
  writeFileSync(
    outPath,
    JSON.stringify(
      {
        timestamp: new Date().toISOString(),
        suite: cmd,
        model: client.model,
        backend: client.backend,
        repairMode,
        maxTurns,
        results: allResults,
      },
      null,
      2,
    ),
  );

  console.log(`\n### Results — \`${client.model}\` (${client.backend}, repair=${repairMode})\n`);
  console.log(formatMarkdownTable(allResults));
  console.log(`\nSaved JSON results: \`${outPath}\``);
}

main().catch((err) => {
  console.error(`ERROR: ${err instanceof Error ? err.message : String(err)}`);
  process.exit(1);
});
