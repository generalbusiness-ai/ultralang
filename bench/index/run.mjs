#!/usr/bin/env node
/**
 * UltraLang Language-Index Benchmark & Regression Harness
 *
 * Benchmarks the 96-kernel, 24-family workload from ParkerrDev/language-index
 * (upstream commit beebbc30d69048a65f685536baedb0df98af67cc):
 *   - Cross-builds suite.ultra & empty.ultra for linux-x86_64, macos-arm64, wasm
 *   - Runs every task's 160-input batch (40 canonical cases x 4) N times natively
 *   - Verifies 100% stdout exactness on all 96 x 160 = 15,360 outputs
 *   - Records wall time, CPU time, peak RSS (ru_maxrss / VmHWM), ELF/binary sizes,
 *     and kernel token counts (o200k_base / cl100k_base / p50k_base)
 *   - Writes bench/index/results/<sha>.{json,md}
 *   - Optional --check regression gate against bench/index/baseline.json
 *
 * Usage:
 *   node bench/index/run.mjs --ultrac /path/to/ultrac [--runs 3] [--check]
 *   node bench/index/run.mjs --ultrac /path/to/ultrac --update-baseline
 */

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import crypto from "node:crypto";
import { execFileSync, spawnSync } from "node:child_process";
import { fileURLToPath, pathToFileURL } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.resolve(HERE, "../..");
const SUITE_PATH = path.join(HERE, "suite.ultra");
const EMPTY_PATH = path.join(HERE, "empty.ultra");
const CASES_PATH = path.join(HERE, "cases.json");
const BASELINE_PATH = path.join(HERE, "baseline.json");
const RESULTS_DIR = path.join(HERE, "results");

function parseArgs(argv) {
  const opts = {
    ultrac: process.env.ULTRA_ULTRAC || process.env.ULTRAC_BIN || "",
    runs: 3,
    warmup: 1,
    check: false,
    updateBaseline: false,
    writeResults: true,
    maxArrayRssKib: null,
    maxEmptyElfBytes: null,
    maxTimeRegressPct: 10,
    keepScratch: false,
  };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--ultrac" && i + 1 < argv.length) opts.ultrac = argv[++i];
    else if (a === "--runs" && i + 1 < argv.length) opts.runs = Number(argv[++i]);
    else if (a === "--warmup" && i + 1 < argv.length) opts.warmup = Number(argv[++i]);
    else if (a === "--check") opts.check = true;
    else if (a === "--update-baseline") opts.updateBaseline = true;
    else if (a === "--no-write") opts.writeResults = false;
    else if (a === "--keep-scratch") opts.keepScratch = true;
    else if (a === "--max-array-rss-kib" && i + 1 < argv.length) opts.maxArrayRssKib = Number(argv[++i]);
    else if (a === "--max-empty-elf-bytes" && i + 1 < argv.length) opts.maxEmptyElfBytes = Number(argv[++i]);
    else if (a === "--max-time-regress-pct" && i + 1 < argv.length) opts.maxTimeRegressPct = Number(argv[++i]);
    else if (a === "-h" || a === "--help") {
      console.log(
        "Usage: node bench/index/run.mjs --ultrac <path> [--runs N] [--warmup W] [--check] [--update-baseline] [--no-write]\n" +
          "Env: ULTRA_ULTRAC / ULTRAC_BIN"
      );
      process.exit(0);
    } else {
      throw new Error(`Unknown argument: ${a}`);
    }
  }
  if (!Number.isInteger(opts.runs) || opts.runs < 1) throw new Error("--runs must be >= 1");
  if (!Number.isInteger(opts.warmup) || opts.warmup < 0) throw new Error("--warmup must be >= 0");
  return opts;
}

function gitInfo() {
  const run = (args) => {
    try {
      return execFileSync("git", ["-C", REPO, ...args], { encoding: "utf8" }).trim();
    } catch {
      return "unknown";
    }
  };
  const full = run(["rev-parse", "HEAD"]);
  const short = run(["rev-parse", "--short", "HEAD"]);
  const dirty = run(["status", "--porcelain"]).length > 0;
  return { full, short, dirty };
}

function resolveUltrac(explicitPath) {
  if (explicitPath) {
    const p = path.resolve(explicitPath);
    if (!fs.existsSync(p)) throw new Error(`ultrac binary not found: ${p}`);
    return p;
  }
  const which = spawnSync("which", ["ultrac"], { encoding: "utf8" });
  if (which.status === 0 && which.stdout.trim()) return which.stdout.trim();
  throw new Error(
    "No ultrac binary specified. Pass --ultrac /path/to/ultrac or set ULTRA_ULTRAC.\n" +
      "See bench/index/README.md for how to bootstrap S2 ultrac."
  );
}

function hostTargetName() {
  if (process.platform === "darwin" && process.arch === "arm64") return "macos-arm64";
  if (process.platform === "darwin" && process.arch === "x64") return "macos-x86_64";
  if (process.platform === "linux" && process.arch === "x64") return "linux-x86_64";
  if (process.platform === "linux" && process.arch === "arm64") return "linux-arm64";
  throw new Error(`Unsupported host platform/arch: ${process.platform}/${process.arch}`);
}

function median(vals) {
  const s = [...vals].sort((a, b) => a - b);
  const mid = Math.floor(s.length / 2);
  return s.length % 2 === 1 ? s[mid] : (s[mid - 1] + s[mid]) / 2;
}

function geomean(vals) {
  const pos = vals.filter((v) => Number.isFinite(v) && v > 0);
  if (pos.length === 0) return 0;
  const sumLog = pos.reduce((acc, v) => acc + Math.log(v), 0);
  return Math.exp(sumLog / pos.length);
}

/**
 * Deterministic PRNG matching a simple xorshift32 shuffle for repeating 40 cases x 4 = 160 inputs.
 */
function buildBatch(task, copies) {
  const items = [];
  for (let c = 0; c < copies; c++) {
    for (const [inp, exp] of task.cases) items.push([inp, exp]);
  }
  // Deterministic Fisher-Yates seeded by task index
  let state = ((task.index + 1) * 0x9e3779b1) >>> 0;
  for (let i = items.length - 1; i > 0; i--) {
    state ^= state << 13;
    state ^= state >>> 17;
    state ^= state << 5;
    const j = (state >>> 0) % (i + 1);
    const tmp = items[i];
    items[i] = items[j];
    items[j] = tmp;
  }
  const argv = [String(task.index), ...items.map(([s]) => s)];
  const expected = items.map(([, v]) => `${v}\n`).join("");
  return { argv, expected };
}

/**
 * Load exact tiktoken-compatible encoders (o200k_base, cl100k_base, p50k_base) from
 * evals/node_modules/gpt-tokenizer when available; otherwise fall back to a documented regex heuristic.
 */
async function loadTokenizers() {
  const candidates = [
    path.join(REPO, "evals", "node_modules", "gpt-tokenizer"),
    process.env.GPT_TOKENIZER_DIR || "",
  ].filter(Boolean);

  for (const dir of candidates) {
    const o200kPath = path.join(dir, "esm", "encoding", "o200k_base.js");
    const cl100kPath = path.join(dir, "esm", "encoding", "cl100k_base.js");
    const p50kPath = path.join(dir, "esm", "encoding", "p50k_base.js");
    if (fs.existsSync(o200kPath) && fs.existsSync(cl100kPath) && fs.existsSync(p50kPath)) {
      const [o200k, cl100k, p50k] = await Promise.all([
        import(pathToFileURL(o200kPath).href),
        import(pathToFileURL(cl100kPath).href),
        import(pathToFileURL(p50kPath).href),
      ]);
      return {
        mode: "exact (gpt-tokenizer: o200k_base, cl100k_base, p50k_base)",
        exact: true,
        count: (text) => ({
          o200k_base: o200k.encode(text).length,
          cl100k_base: cl100k.encode(text).length,
          p50k_base: p50k.encode(text).length,
        }),
      };
    }
  }

  // Documented deterministic fallback: approximate BPE chunk count (words, numbers, operators, newlines)
  const approxCount = (text) => {
    const chunks = text.match(/[A-Za-z_][A-Za-z0-9_]*|[0-9]+|\s+|[^\sA-Za-z0-9_]+/g) || [];
    return chunks.length;
  };
  return {
    mode: "approx (regex word/op/ws chunks; run `(cd evals && bun install)` for exact tiktoken)",
    exact: false,
    count: (text) => {
      const n = approxCount(text);
      return { o200k_base: n, cl100k_base: n, p50k_base: n };
    },
  };
}

function extractKernelsFromSuite(suiteSource) {
  const kernels = new Map();
  const re = /^fn q(\d+) [^\n]*\n[\s\S]*?^end$/gm;
  let m;
  while ((m = re.exec(suiteSource)) !== null) {
    kernels.set(Number(m[1]), m[0]);
  }
  return kernels;
}

function buildTarget(ultrac, libDir, srcPath, target, outPath) {
  const args = ["build", "--native", "--target", target, srcPath, "--lib-dir", libDir, "-o", outPath];
  const t0 = process.hrtime.bigint();
  const res = spawnSync(ultrac, args, { encoding: "utf8", maxBuffer: 16 * 1024 * 1024 });
  const elapsedMs = Number(process.hrtime.bigint() - t0) / 1e6;
  if (res.status !== 0) {
    throw new Error(`ultrac build failed (${target} ${path.basename(srcPath)}):\n${res.stderr}\n${res.stdout}`);
  }
  const bytes = fs.statSync(outPath).size;
  return { bytes, build_ms: Number(elapsedMs.toFixed(2)) };
}

function runTimed(binPath, argv, expected) {
  const t0 = process.hrtime.bigint();
  const res = spawnSync(binPath, argv, { encoding: "utf8", maxBuffer: 8 * 1024 * 1024 });
  const wallMs = Number(process.hrtime.bigint() - t0) / 1e6;
  if (res.status !== 0) {
    throw new Error(`Kernel exited with status ${res.status} (task=${argv[0]}): ${res.stderr}`);
  }
  if (res.stdout !== expected) {
    const expLines = expected.split("\n");
    const gotLines = res.stdout.split("\n");
    let diffInfo = `expected ${expLines.length - 1} lines, got ${gotLines.length - 1}`;
    for (let i = 0; i < Math.max(expLines.length, gotLines.length); i++) {
      if (expLines[i] !== gotLines[i]) {
        diffInfo = `line ${i + 1}: expected ${JSON.stringify(expLines[i])}, got ${JSON.stringify(gotLines[i])} (input=${JSON.stringify(argv[i + 1])})`;
        break;
      }
    }
    throw new Error(`Output mismatch for task ${argv[0]}: ${diffInfo}`);
  }
  return wallMs;
}

function measureCpuAndRss(binPath, argv, expected) {
  if (process.platform === "darwin") {
    const res = spawnSync("/usr/bin/time", ["-l", binPath, ...argv], {
      encoding: "utf8",
      maxBuffer: 8 * 1024 * 1024,
    });
    if (res.status !== 0) throw new Error(`/usr/bin/time -l failed for task ${argv[0]}: ${res.stderr}`);
    if (res.stdout !== expected) throw new Error(`Output mismatch during RSS probe for task ${argv[0]}`);
    const stderr = res.stderr;
    const cpuM = stderr.match(/([\d.]+)\s+user\s+([\d.]+)\s+sys/);
    const rssM = stderr.match(/(\d+)\s+maximum resident set size/);
    const fpM = stderr.match(/(\d+)\s+peak memory footprint/);
    const cpuMs = cpuM ? (Number(cpuM[1]) + Number(cpuM[2])) * 1000 : 0;
    const rssKib = rssM ? Math.round(Number(rssM[1]) / 1024) : 0;
    const footprintKib = fpM ? Math.round(Number(fpM[1]) / 1024) : null;
    return { cpu_ms: Number(cpuMs.toFixed(3)), rss_kib: rssKib, footprint_kib: footprintKib, rss_method: "macOS ru_maxrss (/usr/bin/time -l)" };
  }

  if (process.platform === "linux") {
    const res = spawnSync("/usr/bin/time", ["-v", binPath, ...argv], {
      encoding: "utf8",
      maxBuffer: 8 * 1024 * 1024,
    });
    if (res.status === 0) {
      if (res.stdout !== expected) throw new Error(`Output mismatch during RSS probe for task ${argv[0]}`);
      const stderr = res.stderr;
      const uM = stderr.match(/User time \(seconds\):\s*([\d.]+)/);
      const sM = stderr.match(/System time \(seconds\):\s*([\d.]+)/);
      const rssM = stderr.match(/Maximum resident set size \(kbytes\):\s*(\d+)/);
      const cpuMs = ((uM ? Number(uM[1]) : 0) + (sM ? Number(sM[1]) : 0)) * 1000;
      const rssKib = rssM ? Number(rssM[1]) : 0;
      return { cpu_ms: Number(cpuMs.toFixed(3)), rss_kib: rssKib, footprint_kib: null, rss_method: "Linux ru_maxrss (/usr/bin/time -v)" };
    }
  }

  return { cpu_ms: 0, rss_kib: 0, footprint_kib: null, rss_method: "unavailable" };
}

function fmt(n, d = 2) {
  return Number.isFinite(n) ? n.toFixed(d) : "n/a";
}

function renderMarkdown(report, comparison) {
  const lines = [];
  lines.push(`# UltraLang Language-Index Benchmark (${report.git.short}${report.git.dirty ? "-dirty" : ""})`);
  lines.push("");
  lines.push(`- **Commit:** \`${report.git.full}\``);
  lines.push(`- **Generated:** ${report.generated_at}`);
  lines.push(`- **Host:** ${report.host.platform}/${report.host.arch} (${report.host.cpu}, ${report.host.cpus} CPUs, Node ${report.host.node})`);
  lines.push(`- **Upstream suite:** \`${report.upstream.repo}\` @ \`${report.upstream.commit}\` (96 tasks, 24 families, ${report.config.copies_per_batch * 40} inputs/task, ${report.config.runs} timed runs)`);
  lines.push(`- **Tokenizer:** ${report.tokenizer.mode}`);
  lines.push(`- **RSS method:** ${report.host.rss_method}`);
  lines.push("");
  lines.push("## Summary");
  lines.push("");
  lines.push("| Metric | Value | vs Baseline |");
  lines.push("| --- | ---: | ---: |");
  lines.push(`| Correctness | ${report.summary.passed}/${report.summary.total_tasks} (15,360 outputs) | exact |`);
  lines.push(`| Total wall time (sum of 96 medians) | ${fmt(report.summary.total_wall_ms, 2)} ms | ${comparison ? `${fmt(comparison.total_wall_ratio, 3)}x` : "baseline"} |`);
  lines.push(`| Geomean wall time / task | ${fmt(report.summary.geomean_wall_ms, 3)} ms | ${comparison ? `${fmt(comparison.geomean_wall_ratio, 3)}x` : "baseline"} |`);
  lines.push(`| Geomean peak RSS (all 96) | ${fmt(report.summary.geomean_rss_kib, 1)} KiB | ${comparison ? `${fmt(comparison.geomean_rss_ratio, 3)}x` : "baseline"} |`);
  lines.push(`| Max peak RSS (12 array tasks) | ${report.summary.array_tasks_max_rss_kib} KiB | ${comparison ? `${fmt(comparison.array_max_rss_ratio, 3)}x` : "baseline"} |`);
  lines.push(`| Kernel tokens (sum, o200k / cl100k / p50k) | ${report.summary.tokens_sum.o200k_base} / ${report.summary.tokens_sum.cl100k_base} / ${report.summary.tokens_sum.p50k_base} | ${comparison ? `${fmt(comparison.tokens_o200k_ratio, 3)}x` : "baseline"} |`);
  lines.push(`| \`suite.ultra\` binary (linux-x86_64 / macos-arm64 / wasm) | ${report.binaries.suite["linux-x86_64"].bytes} B / ${report.binaries.suite["macos-arm64"].bytes} B / ${report.binaries.suite["wasm"].bytes} B | ${comparison ? `${fmt(comparison.suite_elf_ratio, 3)}x (ELF)` : "baseline"} |`);
  lines.push(`| \`empty.ultra\` binary (linux-x86_64 / macos-arm64 / wasm) | ${report.binaries.empty["linux-x86_64"].bytes} B / ${report.binaries.empty["macos-arm64"].bytes} B / ${report.binaries.empty["wasm"].bytes} B | ${comparison ? `${fmt(comparison.empty_elf_ratio, 3)}x (ELF)` : "baseline"} |`);
  lines.push("");

  lines.push("## Per-Family Breakdown (24 Families)");
  lines.push("");
  lines.push("| Family | Tasks | Geomean Wall (ms) | Sum Wall (ms) | Geomean RSS (KiB) | Geomean Tokens (o200k) |");
  lines.push("| --- | ---: | ---: | ---: | ---: | ---: |");
  for (const fam of report.families) {
    lines.push(
      `| ${fam.name} | ${fam.tasks} | ${fmt(fam.geomean_wall_ms, 3)} | ${fmt(fam.sum_wall_ms, 2)} | ${fmt(fam.geomean_rss_kib, 1)} | ${fmt(fam.geomean_tokens_o200k, 1)} |`
    );
  }
  lines.push("");

  lines.push("## 12 `array i64 257` Tasks (RSS Watchlist)");
  lines.push("");
  lines.push("| # | Task | Family | Wall (ms) | CPU (ms) | Peak RSS (KiB) | Footprint (KiB) | Tokens (o200k) |");
  lines.push("| ---: | --- | --- | ---: | ---: | ---: | ---: | ---: |");
  for (const t of report.tasks.filter((x) => x.uses_array)) {
    lines.push(
      `| ${t.index} | \`${t.name}\` | ${t.family} | ${fmt(t.wall_ms, 3)} | ${fmt(t.cpu_ms, 2)} | ${t.rss_kib} | ${t.footprint_kib ?? "n/a"} | ${t.tokens.o200k_base} |`
    );
  }
  lines.push("");

  lines.push("## All 96 Tasks");
  lines.push("");
  lines.push("| # | Task | Family | Array | Wall (ms) | CPU (ms) | Peak RSS (KiB) | o200k | cl100k | p50k |");
  lines.push("| ---: | --- | --- | :---: | ---: | ---: | ---: | ---: | ---: | ---: |");
  for (const t of report.tasks) {
    lines.push(
      `| ${t.index} | \`${t.name}\` | ${t.family} | ${t.uses_array ? "yes" : ""} | ${fmt(t.wall_ms, 3)} | ${fmt(t.cpu_ms, 2)} | ${t.rss_kib} | ${t.tokens.o200k_base} | ${t.tokens.cl100k_base} | ${t.tokens.p50k_base} |`
    );
  }
  lines.push("");
  return lines.join("\n");
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  const ultrac = resolveUltrac(opts.ultrac);
  const libDir = path.join(REPO, "lib");
  const git = gitInfo();
  const hostTarget = hostTargetName();

  const casesData = JSON.parse(fs.readFileSync(CASES_PATH, "utf8"));
  const suiteSource = fs.readFileSync(SUITE_PATH, "utf8");
  const kernelTexts = extractKernelsFromSuite(suiteSource);
  if (kernelTexts.size !== casesData.tasks.length) {
    throw new Error(`Expected ${casesData.tasks.length} kernels in suite.ultra, found ${kernelTexts.size}`);
  }

  const tokenizer = await loadTokenizers();
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), "ultra-index-bench-"));

  try {
    // 1. Cross-build suite.ultra & empty.ultra for linux-x86_64, macos-arm64, wasm
    const buildTargets = Array.from(new Set(["linux-x86_64", "macos-arm64", "wasm", hostTarget]));
    const binaries = { suite: {}, empty: {} };
    for (const tgt of buildTargets) {
      const ext = tgt === "wasm" ? ".wasm" : "";
      binaries.suite[tgt] = buildTarget(ultrac, libDir, SUITE_PATH, tgt, path.join(scratch, `suite-${tgt}${ext}`));
      binaries.empty[tgt] = buildTarget(ultrac, libDir, EMPTY_PATH, tgt, path.join(scratch, `empty-${tgt}${ext}`));
    }
    const hostSuiteBin = path.join(scratch, `suite-${hostTarget}`);

    // Warm the freshly emitted native binary (exec/page/AMFI cache) before timing task 0
    if (opts.warmup > 0 && casesData.tasks.length > 0) {
      const firstBatch = buildBatch(casesData.tasks[0], casesData.copies_per_batch);
      for (let w = 0; w < 3; w++) runTimed(hostSuiteBin, firstBatch.argv, firstBatch.expected);
    }

    // 2. Run all 96 tasks (160-input batches) N times + CPU/RSS probe
    const taskResults = [];
    let rssMethod = "unknown";
    for (const task of casesData.tasks) {
      const { argv, expected } = buildBatch(task, casesData.copies_per_batch);
      for (let w = 0; w < opts.warmup; w++) {
        runTimed(hostSuiteBin, argv, expected);
      }
      const wallSamples = [];
      for (let r = 0; r < opts.runs; r++) {
        wallSamples.push(runTimed(hostSuiteBin, argv, expected));
      }
      const probe = measureCpuAndRss(hostSuiteBin, argv, expected);
      rssMethod = probe.rss_method;
      const kText = kernelTexts.get(task.index);
      const tokens = tokenizer.count(kText);

      taskResults.push({
        index: task.index,
        name: task.name,
        family: task.family,
        numeric: task.numeric,
        uses_array: task.uses_array,
        wall_ms: Number(median(wallSamples).toFixed(3)),
        wall_samples_ms: wallSamples.map((v) => Number(v.toFixed(3))),
        cpu_ms: probe.cpu_ms,
        rss_kib: probe.rss_kib,
        footprint_kib: probe.footprint_kib,
        tokens,
      });
    }

    // 3. Aggregate per-family & overall summaries
    const families = casesData.families.map((famName) => {
      const members = taskResults.filter((t) => t.family === famName);
      return {
        name: famName,
        tasks: members.length,
        geomean_wall_ms: Number(geomean(members.map((m) => m.wall_ms)).toFixed(3)),
        sum_wall_ms: Number(members.reduce((a, m) => a + m.wall_ms, 0).toFixed(3)),
        geomean_rss_kib: Number(geomean(members.map((m) => m.rss_kib)).toFixed(1)),
        geomean_tokens_o200k: Number(geomean(members.map((m) => m.tokens.o200k_base)).toFixed(1)),
      };
    });

    const arrayTasks = taskResults.filter((t) => t.uses_array);
    const totalWallMs = Number(taskResults.reduce((a, t) => a + t.wall_ms, 0).toFixed(2));
    const tokensSum = {
      o200k_base: taskResults.reduce((a, t) => a + t.tokens.o200k_base, 0),
      cl100k_base: taskResults.reduce((a, t) => a + t.tokens.cl100k_base, 0),
      p50k_base: taskResults.reduce((a, t) => a + t.tokens.p50k_base, 0),
    };
    const suiteTokens = tokenizer.count(suiteSource);

    const report = {
      schema_version: 1,
      generated_at: new Date().toISOString(),
      git,
      upstream: {
        repo: casesData.upstream_repo,
        commit: casesData.upstream_commit,
      },
      host: {
        platform: process.platform,
        arch: process.arch,
        target: hostTarget,
        cpu: os.cpus()[0]?.model || "unknown",
        cpus: os.cpus().length,
        node: process.version,
        rss_method: rssMethod,
      },
      config: {
        runs: opts.runs,
        warmup: opts.warmup,
        copies_per_batch: casesData.copies_per_batch,
        inputs_per_task: casesData.copies_per_batch * 40,
        ultrac_sha256: crypto.createHash("sha256").update(fs.readFileSync(ultrac)).digest("hex"),
      },
      tokenizer: {
        mode: tokenizer.mode,
        exact: tokenizer.exact,
      },
      binaries,
      summary: {
        passed: taskResults.length,
        total_tasks: casesData.tasks.length,
        total_wall_ms: totalWallMs,
        geomean_wall_ms: Number(geomean(taskResults.map((t) => t.wall_ms)).toFixed(3)),
        geomean_rss_kib: Number(geomean(taskResults.map((t) => t.rss_kib)).toFixed(1)),
        array_tasks_count: arrayTasks.length,
        array_tasks_geomean_rss_kib: Number(geomean(arrayTasks.map((t) => t.rss_kib)).toFixed(1)),
        array_tasks_max_rss_kib: Math.max(...arrayTasks.map((t) => t.rss_kib)),
        tokens_sum: tokensSum,
        suite_total_tokens: suiteTokens,
      },
      families,
      tasks: taskResults,
    };

    // 4. Compare against stored baseline (if present and not replacing it)
    let baseline = null;
    let comparison = null;
    if (!opts.updateBaseline && fs.existsSync(BASELINE_PATH)) {
      baseline = JSON.parse(fs.readFileSync(BASELINE_PATH, "utf8"));
      comparison = {
        baseline_commit: baseline.git?.short || "unknown",
        same_machine:
          baseline.host?.platform === report.host.platform &&
          baseline.host?.arch === report.host.arch &&
          baseline.host?.cpu === report.host.cpu,
        total_wall_ratio: report.summary.total_wall_ms / baseline.summary.total_wall_ms,
        geomean_wall_ratio: report.summary.geomean_wall_ms / baseline.summary.geomean_wall_ms,
        geomean_rss_ratio:
          baseline.summary.geomean_rss_kib > 0
            ? report.summary.geomean_rss_kib / baseline.summary.geomean_rss_kib
            : 1,
        array_max_rss_ratio:
          baseline.summary.array_tasks_max_rss_kib > 0
            ? report.summary.array_tasks_max_rss_kib / baseline.summary.array_tasks_max_rss_kib
            : 1,
        tokens_o200k_ratio: report.summary.tokens_sum.o200k_base / baseline.summary.tokens_sum.o200k_base,
        suite_elf_ratio:
          report.binaries.suite["linux-x86_64"].bytes / baseline.binaries.suite["linux-x86_64"].bytes,
        empty_elf_ratio:
          report.binaries.empty["linux-x86_64"].bytes / baseline.binaries.empty["linux-x86_64"].bytes,
      };
    }

    // 5. Update baseline if requested
    if (opts.updateBaseline) {
      const arrayBudget =
        opts.maxArrayRssKib ?? Math.ceil((report.summary.array_tasks_max_rss_kib * 1.15) / 64) * 64;
      const emptyElfBudget =
        opts.maxEmptyElfBytes ?? Math.ceil((report.binaries.empty["linux-x86_64"].bytes * 1.05) / 1024) * 1024;
      const baselineObj = {
        ...report,
        budgets: {
          array_task_rss_kib: arrayBudget,
          empty_linux_elf_bytes: emptyElfBudget,
          max_time_regress_pct: opts.maxTimeRegressPct,
        },
      };
      fs.writeFileSync(BASELINE_PATH, JSON.stringify(baselineObj, null, 2) + "\n");
      console.log(`Updated baseline: ${path.relative(REPO, BASELINE_PATH)}`);
      baseline = baselineObj;
    }

    // 6. Write results/<sha>.{json,md}
    if (opts.writeResults) {
      fs.mkdirSync(RESULTS_DIR, { recursive: true });
      const tag = git.short;
      const jsonOut = path.join(RESULTS_DIR, `${tag}.json`);
      const mdOut = path.join(RESULTS_DIR, `${tag}.md`);
      fs.writeFileSync(jsonOut, JSON.stringify(report, null, 2) + "\n");
      fs.writeFileSync(mdOut, renderMarkdown(report, comparison));
      console.log(`Wrote ${path.relative(REPO, jsonOut)} and ${path.relative(REPO, mdOut)}`);
    }

    // 7. Print summary line + 12 array-task RSS numbers
    const ratioStr = comparison
      ? `vs ${comparison.baseline_commit}: wall=${fmt(comparison.total_wall_ratio, 3)}x geomean_wall=${fmt(comparison.geomean_wall_ratio, 3)}x rss=${fmt(comparison.geomean_rss_ratio, 3)}x elf=${fmt(comparison.empty_elf_ratio, 3)}x`
      : "no baseline";
    console.log(
      `SUMMARY ${git.short}: ${report.summary.passed}/${report.summary.total_tasks} ok | ` +
        `total_wall=${fmt(report.summary.total_wall_ms, 1)}ms geomean_wall=${fmt(report.summary.geomean_wall_ms, 3)}ms | ` +
        `geomean_rss=${fmt(report.summary.geomean_rss_kib, 1)}KiB array_max_rss=${report.summary.array_tasks_max_rss_kib}KiB | ` +
        `empty_elf=${report.binaries.empty["linux-x86_64"].bytes}B suite_elf=${report.binaries.suite["linux-x86_64"].bytes}B | ` +
        `tokens(o200k)=${report.summary.tokens_sum.o200k_base} | ${ratioStr}`
    );
    console.log(
      "ARRAY_12_RSS_KIB: " + arrayTasks.map((t) => `${t.name}=${t.rss_kib}`).join(" ")
    );

    // 8. Regression gate (--check)
    if (opts.check) {
      if (!baseline) throw new Error("--check requires bench/index/baseline.json");
      const failures = [];
      const arrBudget = opts.maxArrayRssKib ?? baseline.budgets?.array_task_rss_kib;
      const elfBudget = opts.maxEmptyElfBytes ?? baseline.budgets?.empty_linux_elf_bytes;
      const timePct = opts.maxTimeRegressPct ?? baseline.budgets?.max_time_regress_pct ?? 10;

      // (a) Output correctness already asserted per task; confirm full count
      if (report.summary.passed !== report.summary.total_tasks) {
        failures.push(`correctness: ${report.summary.passed}/${report.summary.total_tasks} passed`);
      }

      // (b) 12 array tasks RSS budget (checked on matching OS where RSS units/method match)
      if (arrBudget && baseline.host?.platform === report.host.platform) {
        for (const t of arrayTasks) {
          if (t.rss_kib > arrBudget) {
            failures.push(`array RSS budget exceeded: ${t.name} = ${t.rss_kib} KiB > ${arrBudget} KiB`);
          }
        }
      }

      // (c) Empty-main Linux x86-64 ELF size budget
      const emptyElf = report.binaries.empty["linux-x86_64"].bytes;
      if (elfBudget && emptyElf > elfBudget) {
        failures.push(`empty linux-x86_64 ELF exceeded budget: ${emptyElf} B > ${elfBudget} B`);
      }

      // (d) Total wall time regression > timePct% on same machine
      if (comparison && comparison.same_machine) {
        const limit = 1 + timePct / 100;
        if (comparison.total_wall_ratio > limit) {
          failures.push(
            `total wall time regressed ${fmt((comparison.total_wall_ratio - 1) * 100, 1)}% (> ${timePct}%): ` +
              `${fmt(report.summary.total_wall_ms, 2)} ms vs baseline ${fmt(baseline.summary.total_wall_ms, 2)} ms`
          );
        }
      } else if (comparison) {
        console.log(
          `NOTE: host differs from baseline (${report.host.platform}/${report.host.arch}/${report.host.cpu} vs ` +
            `${baseline.host.platform}/${baseline.host.arch}/${baseline.host.cpu}); skipping >${timePct}% wall-time gate.`
        );
      }

      if (failures.length > 0) {
        console.error("REGRESSION GATE FAILED:");
        for (const f of failures) console.error(`  - ${f}`);
        process.exit(1);
      }
      console.log(
        `REGRESSION GATE PASSED (96/96 outputs exact, array_max_rss=${report.summary.array_tasks_max_rss_kib}<=${arrBudget}KiB, ` +
          `empty_elf=${emptyElf}<=${elfBudget}B, wall_ratio=${comparison ? fmt(comparison.total_wall_ratio, 3) : "1.000"}x)`
      );
    }
  } finally {
    if (!opts.keepScratch) fs.rmSync(scratch, { recursive: true, force: true });
  }
}

main().catch((err) => {
  console.error(err instanceof Error ? err.message : String(err));
  process.exit(1);
});
