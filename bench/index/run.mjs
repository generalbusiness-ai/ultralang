#!/usr/bin/env node
/**
 * UltraLang Language-Index Benchmark, Edition 13 Rubric & Regression Harness
 *
 * Benchmarks the 96-kernel, 24-family workload from ParkerrDev/language-index
 * (upstream commit beebbc30d69048a65f685536baedb0df98af67cc):
 *   - Measures warm median compile time (2 warmup + 7 timed), sizes & SHA-256s
 *     for linux-x86_64, macos-arm64, wasm
 *   - Runs every task's 160-input batch (40 canonical cases x 4) N times natively
 *     with exact wait4/clock_gettime (wall ns, CPU us, peak RSS / Linux VmHWM)
 *   - Builds and measures the pinned upstream C suite (clang -O3) on the SAME host
 *     to compute the exact Edition 13 rubric score (C = 50.00):
 *       1/3 time (wall + CPU), 1/3 memory (peak RSS), 1/3 tokens (o200k/cl100k/p50k)
 *   - Records host load average (start/end) and binary SHA-256 bit-identity
 *   - Enforces deterministic hard gates on CI & local (--check); timing/compile
 *     gates are hard on a quiet local host when codegen changed, and advisory on
 *     shared CI runners or busy hosts.
 *
 * Usage:
 *   node bench/index/run.mjs --ultrac /path/to/ultrac [--runs 5] [--check] [--ci]
 *   node bench/index/run.mjs --ultrac /path/to/ultrac --runs 5 --with-tests --update-baseline
 */

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import crypto from "node:crypto";
import { execFileSync, spawnSync } from "node:child_process";
import { fileURLToPath, pathToFileURL } from "node:url";
import {
  buildMeterTools,
  runMetered,
  measurePeakVmHwm,
  buildAndMeasureCReference,
  computeEdition13Rubric,
  runSafetyAudit,
} from "./score.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.resolve(HERE, "../..");
const SUITE_PATH = path.join(HERE, "suite.ultra");
const EMPTY_PATH = path.join(HERE, "empty.ultra");
const CASES_PATH = path.join(HERE, "cases.json");
const BASELINE_PATH = path.join(HERE, "baseline.json");
const SCORE_BASELINE_PATH = path.join(HERE, "score-baseline.json");
const RESULTS_DIR = path.join(HERE, "results");

function parseArgs(argv) {
  const opts = {
    ultrac: process.env.ULTRA_ULTRAC || process.env.ULTRAC_BIN || "",
    runs: 3,
    warmup: 1,
    compileRuns: 7,
    check: false,
    ci: process.env.CI === "true" || process.env.GITHUB_ACTIONS === "true",
    strictTiming: false,
    quietLoad: null,
    updateBaseline: false,
    writeResults: true,
    outDir: null,
    summaryMd: null,
    withTests: false,
    skipC: false,
    allowTokenDelta: null,
    maxArrayRssKib: null,
    maxGeomeanRssKib: null,
    maxEmptyElfBytes: null,
    maxSuiteElfBytes: null,
    maxTimeRegressPct: 10,
    maxCompileRegressPct: 10,
    keepScratch: false,
  };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--ultrac" && i + 1 < argv.length) opts.ultrac = argv[++i];
    else if (a === "--runs" && i + 1 < argv.length) opts.runs = Number(argv[++i]);
    else if (a === "--warmup" && i + 1 < argv.length) opts.warmup = Number(argv[++i]);
    else if (a === "--compile-runs" && i + 1 < argv.length) opts.compileRuns = Number(argv[++i]);
    else if (a === "--check") opts.check = true;
    else if (a === "--ci") opts.ci = true;
    else if (a === "--local") opts.ci = false;
    else if (a === "--strict-timing") opts.strictTiming = true;
    else if (a === "--quiet-load" && i + 1 < argv.length) opts.quietLoad = Number(argv[++i]);
    else if (a === "--update-baseline") opts.updateBaseline = true;
    else if (a === "--no-write") opts.writeResults = false;
    else if (a === "--out-dir" && i + 1 < argv.length) opts.outDir = path.resolve(argv[++i]);
    else if (a === "--summary-md" && i + 1 < argv.length) opts.summaryMd = path.resolve(argv[++i]);
    else if (a === "--with-tests") opts.withTests = true;
    else if (a === "--skip-c") opts.skipC = true;
    else if (a === "--allow-token-delta" && i + 1 < argv.length) opts.allowTokenDelta = argv[++i];
    else if (a === "--keep-scratch") opts.keepScratch = true;
    else if (a === "--max-array-rss-kib" && i + 1 < argv.length) opts.maxArrayRssKib = Number(argv[++i]);
    else if (a === "--max-geomean-rss-kib" && i + 1 < argv.length) opts.maxGeomeanRssKib = Number(argv[++i]);
    else if (a === "--max-empty-elf-bytes" && i + 1 < argv.length) opts.maxEmptyElfBytes = Number(argv[++i]);
    else if (a === "--max-suite-elf-bytes" && i + 1 < argv.length) opts.maxSuiteElfBytes = Number(argv[++i]);
    else if (a === "--max-time-regress-pct" && i + 1 < argv.length) opts.maxTimeRegressPct = Number(argv[++i]);
    else if (a === "--max-compile-regress-pct" && i + 1 < argv.length) opts.maxCompileRegressPct = Number(argv[++i]);
    else if (a === "-h" || a === "--help") {
      console.log(
        "Usage: node bench/index/run.mjs --ultrac <path> [--runs N] [--warmup W] [--compile-runs C]\n" +
          "       [--check] [--ci | --local] [--strict-timing] [--quiet-load L]\n" +
          "       [--update-baseline] [--no-write] [--out-dir dir] [--summary-md file]\n" +
          "       [--with-tests] [--skip-c] [--allow-token-delta 'reason']\n" +
          "Env: ULTRA_ULTRAC / ULTRAC_BIN / CI"
      );
      process.exit(0);
    } else {
      throw new Error(`Unknown argument: ${a}`);
    }
  }
  if (!Number.isInteger(opts.runs) || opts.runs < 1) throw new Error("--runs must be >= 1");
  if (!Number.isInteger(opts.warmup) || opts.warmup < 0) throw new Error("--warmup must be >= 0");
  if (!Number.isInteger(opts.compileRuns) || opts.compileRuns < 1) throw new Error("--compile-runs must be >= 1");
  return opts;
}

function sha256File(filePath) {
  return crypto.createHash("sha256").update(fs.readFileSync(filePath)).digest("hex");
}

function readLoadAvg() {
  return os.loadavg().map((x) => Number(x.toFixed(2)));
}

function gitInfo() {
  const run = (args) => {
    try {
      return execFileSync("git", ["-C", REPO, ...args], { encoding: "utf8" }).trim();
    } catch {
      return "unknown";
    }
  };
  return {
    full: run(["rev-parse", "HEAD"]),
    short: run(["rev-parse", "--short", "HEAD"]),
    dirty: run(["status", "--porcelain"]).length > 0,
  };
}

function resolveUltrac(explicitPath) {
  if (explicitPath) {
    const p = path.resolve(explicitPath);
    if (!fs.existsSync(p)) throw new Error(`ultrac binary not found: ${p}`);
    return p;
  }
  const which = spawnSync("which", ["ultrac"], { encoding: "utf8" });
  if (which.status === 0 && which.stdout.trim()) return which.stdout.trim();
  throw new Error("No ultrac binary specified. Pass --ultrac /path/to/ultrac or set ULTRA_ULTRAC.");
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
  return Math.exp(pos.reduce((acc, v) => acc + Math.log(v), 0) / pos.length);
}

function buildBatch(task, copies) {
  const items = [];
  for (let c = 0; c < copies; c++) {
    for (const [inp, exp] of task.cases) items.push([inp, exp]);
  }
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
  return {
    argv: [String(task.index), ...items.map(([s]) => s)],
    expected: items.map(([, v]) => `${v}\n`).join(""),
  };
}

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

  const approxCount = (text) => (text.match(/[A-Za-z_][A-Za-z0-9_]*|[0-9]+|\s+|[^\sA-Za-z0-9_]+/g) || []).length;
  return {
    mode: "approx (regex chunks; run `(cd evals && bun install)` for exact tiktoken)",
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

function buildOnce(ultrac, libDir, srcPath, target, outPath) {
  if (fs.existsSync(outPath)) fs.unlinkSync(outPath);
  const args = ["build", "--native", "--target", target, srcPath, "--lib-dir", libDir, "-o", outPath];
  const t0 = process.hrtime.bigint();
  const res = spawnSync(ultrac, args, { encoding: "utf8", maxBuffer: 16 * 1024 * 1024 });
  const elapsedMs = Number(process.hrtime.bigint() - t0) / 1e6;
  if (res.status !== 0) {
    throw new Error(`ultrac build failed (${target} ${path.basename(srcPath)}):\n${res.stderr}\n${res.stdout}`);
  }
  return {
    bytes: fs.statSync(outPath).size,
    sha256: sha256File(outPath),
    build_ms: Number(elapsedMs.toFixed(2)),
  };
}

function buildWarmMedian(ultrac, libDir, srcPath, target, outPath, compileRuns) {
  // 2 warmup builds + compileRuns timed builds
  buildOnce(ultrac, libDir, srcPath, target, outPath);
  buildOnce(ultrac, libDir, srcPath, target, outPath);
  const samples = [];
  let lastBytes = 0;
  let lastSha = "";
  for (let i = 0; i < compileRuns; i++) {
    const r = buildOnce(ultrac, libDir, srcPath, target, outPath);
    samples.push(r.build_ms);
    lastBytes = r.bytes;
    lastSha = r.sha256;
  }
  return {
    bytes: lastBytes,
    sha256: lastSha,
    build_ms: Number(median(samples).toFixed(2)),
    build_samples_ms: samples,
  };
}

function runTestsSuite(ultrac, libDir) {
  const res = spawnSync(ultrac, ["test", "--native", "--lib-dir", libDir, path.join(REPO, "tests/lang")], {
    encoding: "utf8",
    maxBuffer: 16 * 1024 * 1024,
    env: { ...process.env, ULTRA_ULTRAC: ultrac, ULTRA_LIB_PATH: libDir },
  });
  const m = (res.stdout + "\n" + res.stderr).match(/(\d+)\/(\d+) tests passed/);
  return {
    ok: res.status === 0,
    passed: m ? Number(m[1]) : 0,
    total: m ? Number(m[2]) : 0,
  };
}

function fmt(n, d = 2) {
  return Number.isFinite(n) ? n.toFixed(d) : "n/a";
}

function fmtDelta(cur, base, suffix = "") {
  if (!Number.isFinite(cur) || !Number.isFinite(base)) return "n/a";
  const d = cur - base;
  const sign = d > 0 ? "+" : "";
  return `${sign}${d.toFixed(2)}${suffix}`;
}

function evaluateGates(report, baseline, scoreBaseline, comparison, opts) {
  if (!opts.check) return null;
  if (!baseline) throw new Error("--check requires bench/index/baseline.json");

  const failures = [];
  const advisories = [];
  const b = scoreBaseline?.budgets || baseline.budgets || {};
  const arrBudget =
    opts.maxArrayRssKib ??
    (process.platform === "linux" ? b.linux_array_task_rss_kib : b.darwin_array_task_rss_kib) ??
    b.array_task_rss_kib;
  const geoRssBudget =
    opts.maxGeomeanRssKib ??
    (process.platform === "linux" ? b.linux_geomean_rss_kib : b.darwin_geomean_rss_kib) ??
    b.geomean_rss_kib ??
    null;
  const emptyElfBudget = opts.maxEmptyElfBytes ?? b.empty_linux_elf_bytes;
  const suiteElfBudget = opts.maxSuiteElfBytes ?? b.suite_linux_elf_bytes ?? null;
  const timePct = opts.maxTimeRegressPct ?? b.max_time_regress_pct ?? 10;
  const compilePct = opts.maxCompileRegressPct ?? b.max_compile_regress_pct ?? 10;
  const arrayTasks = report.tasks.filter((t) => t.uses_array);

  // === HARD DETERMINISTIC GATES (always fail on CI and local) ===
  if (report.summary.passed !== report.summary.total_tasks) {
    failures.push(`correctness: ${report.summary.passed}/${report.summary.total_tasks}`);
  }
  if (report.tests && !report.tests.ok) {
    failures.push(`tests/lang failed (${report.tests.passed}/${report.tests.total})`);
  }
  if (!report.safety.ultrac_check_ok) failures.push("safety: ultrac check failed on bench/index/suite.ultra");
  if (!report.safety.verify_opt_ok) failures.push("safety: ultrac build --verify-opt failed on bench/index/suite.ultra");
  if (report.safety.raw_ptr_ops > 0) failures.push(`safety: suite.ultra has ${report.safety.raw_ptr_ops} raw ptr ops`);
  if (report.safety.extern_decls > 0) failures.push(`safety: suite.ultra has ${report.safety.extern_decls} extern decls`);

  if (arrBudget && report.summary.array_tasks_max_rss_kib > 0) {
    for (const t of arrayTasks) {
      if (t.rss_kib > arrBudget) {
        failures.push(`array RSS budget exceeded: ${t.name} = ${t.rss_kib} KiB > ${arrBudget} KiB`);
      }
    }
  }

  if (geoRssBudget && report.summary.geomean_rss_kib > geoRssBudget) {
    failures.push(
      `96-task geomean RSS budget exceeded: ${fmt(report.summary.geomean_rss_kib, 1)} KiB > ${geoRssBudget} KiB`
    );
  }

  const emptyElf = report.binaries.empty["linux-x86_64"].bytes;
  if (emptyElfBudget && emptyElf > emptyElfBudget) {
    failures.push(`empty linux-x86_64 ELF exceeded budget: ${emptyElf} B > ${emptyElfBudget} B`);
  }

  const suiteElf = report.binaries.suite["linux-x86_64"].bytes;
  if (suiteElfBudget && suiteElf > suiteElfBudget) {
    failures.push(`suite linux-x86_64 ELF exceeded budget: ${suiteElf} B > ${suiteElfBudget} B`);
  }

  const baseTok = baseline.summary?.tokens_sum?.o200k_base;
  const baseExact = baseline.tokenizer?.exact;
  if (baseTok && report.tokenizer.exact === baseExact && report.summary.tokens_sum.o200k_base > baseTok) {
    if (opts.allowTokenDelta) {
      advisories.push(
        `kernel tokens increased ${baseTok} -> ${report.summary.tokens_sum.o200k_base} (allowed: ${opts.allowTokenDelta})`
      );
    } else {
      failures.push(
        `kernel tokens increased without reason: ${report.summary.tokens_sum.o200k_base} > ${baseTok} (pass --allow-token-delta "<reason>" if intentional)`
      );
    }
  }

  // === TIMING / COMPILE / RUBRIC GATES (noise-aware: advisory on CI or busy host, hard on quiet local host) ===
  const hardTiming = opts.strictTiming || (!opts.ci && report.host.quiet);
  const timingReason = opts.strictTiming
    ? "strict-timing"
    : opts.ci
      ? "CI shared runner (advisory)"
      : report.host.quiet
        ? "quiet local host (hard)"
        : `busy local host: loadavg 1m=${report.host.max_load_1m} > ${report.host.quiet_threshold_1m} (inconclusive/advisory)`;

  const emitTiming = (msg, isIdenticalBinary = false) => {
    if (isIdenticalBinary) {
      advisories.push(`${msg} [NO-OP: host suite binary is bit-identical to baseline; delta is host noise]`);
      return;
    }
    if (hardTiming) failures.push(msg);
    else advisories.push(`${msg} [${timingReason}]`);
  };

  if (report.rubric && b.min_rubric_score && report.rubric.overall.index_score < b.min_rubric_score) {
    emitTiming(
      `Edition 13 rubric score below floor: ${fmt(report.rubric.overall.index_score, 2)} < ${fmt(b.min_rubric_score, 2)}`,
      Boolean(comparison?.suite_binary_identical)
    );
  }

  if (comparison && comparison.same_machine) {
    if (comparison.total_wall_ratio > 1 + timePct / 100) {
      emitTiming(
        `total wall time regressed ${fmt((comparison.total_wall_ratio - 1) * 100, 1)}% (> ${timePct}%): ` +
          `${fmt(report.summary.total_wall_ms, 2)} ms vs ${fmt(comparison.total_wall_base_ms, 2)} ms`,
        Boolean(comparison.suite_binary_identical)
      );
    }
    if (
      comparison.compile_ratio &&
      comparison.compile_ratio > 1 + compilePct / 100 &&
      report.summary.host_compile_ms - comparison.host_compile_base_ms > 10.0
    ) {
      emitTiming(
        `warm compile time regressed ${fmt((comparison.compile_ratio - 1) * 100, 1)}% (> ${compilePct}%): ` +
          `${fmt(report.summary.host_compile_ms, 2)} ms vs ${fmt(comparison.host_compile_base_ms, 2)} ms`
      );
    }
  } else if (comparison) {
    advisories.push(
      `host differs from baseline (${report.host.platform}/${report.host.arch}/${report.host.cpu} vs ` +
        `${baseline.host.platform}/${baseline.host.arch}/${baseline.host.cpu}); same-machine wall/compile % gates skipped.`
    );
  }

  return {
    mode: opts.ci ? "ci" : "local",
    timing_policy: timingReason,
    passed: failures.length === 0,
    failures,
    advisories,
    budgets: {
      array_task_rss_kib: arrBudget,
      geomean_rss_kib: geoRssBudget,
      empty_linux_elf_bytes: emptyElfBudget,
      suite_linux_elf_bytes: suiteElfBudget,
    },
  };
}

function renderMarkdown(report, comparison, gateResult) {
  const lines = [];
  lines.push(`# UltraLang Language-Index Benchmark (${report.git.short}${report.git.dirty ? "-dirty" : ""})`);
  lines.push("");
  lines.push(`- **Commit:** \`${report.git.full}\``);
  lines.push(`- **Generated:** ${report.generated_at}`);
  lines.push(`- **Host:** ${report.host.platform}/${report.host.arch} (${report.host.cpu}, ${report.host.cpus} CPUs, Node ${report.host.node})`);
  lines.push(
    `- **Host load avg (1m/5m/15m):** start \`${report.host.loadavg_start.join(" / ")}\` → end \`${report.host.loadavg_end.join(" / ")}\` ` +
      `(${report.host.quiet ? "quiet" : "busy — timing advisory"}; quiet threshold <= ${report.host.quiet_threshold_1m})`
  );
  lines.push(`- **Upstream suite:** \`${report.upstream.repo}\` @ \`${report.upstream.commit}\` (96 tasks, 24 families, ${report.config.inputs_per_task} inputs/task, ${report.config.runs} runs)`);
  lines.push(`- **Rubric C baseline:** ${report.rubric ? report.rubric.c_baseline_mode : "skipped/unavailable"}`);
  lines.push(`- **Tokenizer:** ${report.tokenizer.mode}`);
  lines.push(`- **RSS method:** ${report.host.rss_method}`);
  if (comparison) {
    lines.push(
      `- **Host \`suite\` binary vs baseline (\`${comparison.baseline_commit}\`):** ` +
        `${comparison.suite_binary_identical ? "bit-identical (`sha256` match)" : "changed"} ` +
        `(\`${report.binaries.suite[report.host.target].sha256.slice(0, 12)}\`)`
    );
  }
  lines.push("");

  if (gateResult) {
    lines.push("## Gate Verdict & Advisories");
    lines.push("");
    lines.push(`- **Status:** ${gateResult.passed ? "PASS" : "FAIL"} (mode: \`${gateResult.mode}\`, timing policy: ${gateResult.timing_policy})`);
    if (gateResult.failures.length > 0) {
      lines.push("- **Hard gate failures:**");
      for (const f of gateResult.failures) lines.push(`  - ${f}`);
    }
    if (gateResult.advisories.length > 0) {
      lines.push("- **Advisory warnings (non-fatal):**");
      for (const a of gateResult.advisories) lines.push(`  - ${a}`);
    }
    lines.push("");
  }

  if (report.rubric) {
    const o = report.rubric.overall;
    const bo = comparison?.baseline_rubric_overall;
    lines.push("## Edition 13 Rubric Score (C = 50.00)");
    lines.push("");
    lines.push("| Dimension | Score | vs Baseline |");
    lines.push("| --- | ---: | ---: |");
    lines.push(`| **Index Score (overall)** | **${fmt(o.index_score, 2)}** | ${bo ? fmtDelta(o.index_score, bo.index_score) : "baseline"} |`);
    lines.push(`| Time (1/3: wall + CPU) | ${fmt(o.time_score, 2)} | ${bo ? fmtDelta(o.time_score, bo.time_score) : "baseline"} |`);
    lines.push(`| Memory (1/3: peak RSS) | ${fmt(o.memory_score, 2)} | ${bo ? fmtDelta(o.memory_score, bo.memory_score) : "baseline"} |`);
    lines.push(`| Source Tokens (1/3: o200k/cl100k/p50k) | ${fmt(o.source_score, 2)} | ${bo ? fmtDelta(o.source_score, bo.source_score) : "baseline"} |`);
    lines.push("");
  }

  lines.push("## Engineering Dimensions & Tradeoffs");
  lines.push("");
  lines.push("| Metric | Value | vs Baseline |");
  lines.push("| --- | ---: | ---: |");
  const testStr = report.tests ? ` + tests/lang ${report.tests.passed}/${report.tests.total}` : "";
  lines.push(`| Correctness | ${report.summary.passed}/${report.summary.total_tasks} (15,360 outputs)${testStr} | exact |`);
  lines.push(`| Safety | \`${report.safety.summary}\` | checked |`);
  lines.push(`| Total wall time (sum of 96 medians) | ${fmt(report.summary.total_wall_ms, 2)} ms | ${comparison ? `${fmt(comparison.total_wall_ratio, 3)}x` : "baseline"} |`);
  lines.push(`| Geomean wall / CPU per task | ${fmt(report.summary.geomean_wall_ms, 3)} ms / ${fmt(report.summary.geomean_cpu_ms, 3)} ms | ${comparison ? `${fmt(comparison.geomean_wall_ratio, 3)}x wall` : "baseline"} |`);
  lines.push(`| Startup (unscored: \`empty\` vs C) | ${fmt(report.startup.ultra.wall_ms, 3)} ms (${report.startup.ultra.rss_kib} KiB) vs ${report.startup.c ? `${fmt(report.startup.c.wall_ms, 3)} ms (${report.startup.c.rss_kib} KiB)` : "n/a"} | unscored |`);
  lines.push(`| Geomean peak RSS (all 96) | ${fmt(report.summary.geomean_rss_kib, 1)} KiB | ${comparison ? `${fmt(comparison.geomean_rss_ratio, 3)}x` : "baseline"} |`);
  lines.push(`| Max peak RSS (12 array tasks) | ${report.summary.array_tasks_max_rss_kib} KiB | ${comparison ? `${fmt(comparison.array_max_rss_ratio, 3)}x` : "baseline"} |`);
  lines.push(`| Kernel tokens (o200k / cl100k / p50k) | ${report.summary.tokens_sum.o200k_base} / ${report.summary.tokens_sum.cl100k_base} / ${report.summary.tokens_sum.p50k_base} | ${comparison ? `${fmt(comparison.tokens_o200k_ratio, 3)}x (${report.summary.tokens_sum.o200k_base - comparison.tokens_o200k_base >= 0 ? "+" : ""}${report.summary.tokens_sum.o200k_base - comparison.tokens_o200k_base})` : "baseline"} |`);
  lines.push(`| Compile time \`suite.ultra\` (linux-x86_64 / macos-arm64 / wasm) | ${fmt(report.binaries.suite["linux-x86_64"].build_ms, 1)} / ${fmt(report.binaries.suite["macos-arm64"].build_ms, 1)} / ${fmt(report.binaries.suite["wasm"].build_ms, 1)} ms | ${comparison?.compile_ratio ? `${fmt(comparison.compile_ratio, 3)}x (host)` : "baseline"} |`);
  lines.push(`| \`suite.ultra\` size (linux-x86_64 / macos-arm64 / wasm) | ${report.binaries.suite["linux-x86_64"].bytes} B / ${report.binaries.suite["macos-arm64"].bytes} B / ${report.binaries.suite["wasm"].bytes} B | ${comparison ? `${fmt(comparison.suite_elf_ratio, 3)}x (ELF)` : "baseline"} |`);
  lines.push(`| \`empty.ultra\` size (linux-x86_64 / macos-arm64 / wasm) | ${report.binaries.empty["linux-x86_64"].bytes} B / ${report.binaries.empty["macos-arm64"].bytes} B / ${report.binaries.empty["wasm"].bytes} B | ${comparison ? `${fmt(comparison.empty_elf_ratio, 3)}x (ELF)` : "baseline"} |`);
  lines.push("");

  lines.push("## Per-Family Breakdown (24 Families)");
  lines.push("");
  if (report.rubric) {
    lines.push("| Family | Tasks | Index | Time | Mem | Source | Geomean Wall (ms) | Geomean RSS (KiB) | Geomean o200k |");
    lines.push("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |");
    for (const fam of report.families) {
      const fs_ = report.rubric.families[fam.name];
      lines.push(
        `| ${fam.name} | ${fam.tasks} | ${fmt(fs_.index_score, 2)} | ${fmt(fs_.time_score, 2)} | ${fmt(fs_.memory_score, 2)} | ${fmt(fs_.source_score, 2)} | ${fmt(fam.geomean_wall_ms, 3)} | ${fmt(fam.geomean_rss_kib, 1)} | ${fmt(fam.geomean_tokens_o200k, 1)} |`
      );
    }
  } else {
    lines.push("| Family | Tasks | Geomean Wall (ms) | Sum Wall (ms) | Geomean RSS (KiB) | Geomean Tokens (o200k) |");
    lines.push("| --- | ---: | ---: | ---: | ---: | ---: |");
    for (const fam of report.families) {
      lines.push(
        `| ${fam.name} | ${fam.tasks} | ${fmt(fam.geomean_wall_ms, 3)} | ${fmt(fam.sum_wall_ms, 2)} | ${fmt(fam.geomean_rss_kib, 1)} | ${fmt(fam.geomean_tokens_o200k, 1)} |`
      );
    }
  }
  lines.push("");

  lines.push("## 12 `array i64 257` Tasks (RSS Watchlist)");
  lines.push("");
  lines.push("| # | Task | Family | Wall (ms) | CPU (ms) | Peak RSS (KiB) | vs Base RSS | C RSS (KiB) | Index | Tokens (o200k) |");
  lines.push("| ---: | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |");
  for (const t of report.tasks.filter((x) => x.uses_array)) {
    const cRss = report.c_reference?.tasks?.[t.name]?.rss_kib ?? "n/a";
    const baseRss = comparison?.baseline_task_rss?.[t.name];
    const rssDeltaStr =
      baseRss !== undefined
        ? `${t.rss_kib - baseRss >= 0 ? "+" : ""}${t.rss_kib - baseRss} KiB`
        : "baseline";
    const idx = report.rubric?.tasks?.[t.name]?.index_score;
    lines.push(
      `| ${t.index} | \`${t.name}\` | ${t.family} | ${fmt(t.wall_ms, 3)} | ${fmt(t.cpu_ms, 3)} | ${t.rss_kib} | ${rssDeltaStr} | ${cRss} | ${idx !== undefined ? fmt(idx, 2) : "n/a"} | ${t.tokens.o200k_base} |`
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
  const cpus = os.cpus().length;
  const quietThreshold = Number((opts.quietLoad ?? Math.max(2.0, cpus * 0.5)).toFixed(2));
  const loadavgStart = readLoadAvg();

  const casesData = JSON.parse(fs.readFileSync(CASES_PATH, "utf8"));
  const suiteSource = fs.readFileSync(SUITE_PATH, "utf8");
  const kernelTexts = extractKernelsFromSuite(suiteSource);
  if (kernelTexts.size !== casesData.tasks.length) {
    throw new Error(`Expected ${casesData.tasks.length} kernels in suite.ultra, found ${kernelTexts.size}`);
  }

  const tokenizer = await loadTokenizers();
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), "ultra-index-bench-"));

  try {
    // 1. Build C timing/VmHWM meter tools in scratch
    const tools = buildMeterTools(scratch);

    // 2. Safety audit (ultrac check, --verify-opt, static op scan)
    const safety = runSafetyAudit(ultrac, libDir, SUITE_PATH, scratch);

    // 3. Optional tests/lang run
    const tests = opts.withTests ? runTestsSuite(ultrac, libDir) : null;

    // 4. Cross-build suite.ultra (warm median compile time) & empty.ultra
    const buildTargets = Array.from(new Set(["linux-x86_64", "macos-arm64", "wasm", hostTarget]));
    const binaries = { suite: {}, empty: {} };
    for (const tgt of buildTargets) {
      const ext = tgt === "wasm" ? ".wasm" : "";
      binaries.suite[tgt] = buildWarmMedian(
        ultrac,
        libDir,
        SUITE_PATH,
        tgt,
        path.join(scratch, `suite-${tgt}${ext}`),
        opts.compileRuns
      );
      binaries.empty[tgt] = buildOnce(ultrac, libDir, EMPTY_PATH, tgt, path.join(scratch, `empty-${tgt}${ext}`));
    }
    const hostSuiteBin = path.join(scratch, `suite-${hostTarget}`);
    const hostEmptyBin = path.join(scratch, `empty-${hostTarget}`);

    // Warm freshly emitted native binaries before timing
    if (opts.warmup > 0 && casesData.tasks.length > 0) {
      const firstBatch = buildBatch(casesData.tasks[0], casesData.copies_per_batch);
      for (let w = 0; w < 3; w++) runMetered(tools.meterBin, hostSuiteBin, firstBatch.argv, firstBatch.expected);
      for (let w = 0; w < 3; w++) runMetered(tools.meterBin, hostEmptyBin, [], "");
    }

    // 5. Measure UltraLang startup (unscored)
    const uStartWalls = [];
    const uStartCpus = [];
    let uStartRss = 0;
    for (let r = 0; r < opts.runs; r++) {
      const m = runMetered(tools.meterBin, hostEmptyBin, [], "");
      uStartWalls.push(m.wall_ns);
      uStartCpus.push(m.cpu_us);
      uStartRss = Math.max(uStartRss, m.rss_kib);
    }
    const uStartVm = measurePeakVmHwm(tools.peakBin, hostEmptyBin, [], "");
    if (uStartVm) uStartRss = uStartVm.rss_kib;

    // 6. Measure all 96 UltraLang tasks (160-input batches)
    const taskResults = [];
    let rssMethod = tools.peakBin ? "Linux VmHWM (ptrace /proc/PID/status)" : null;
    for (const task of casesData.tasks) {
      const { argv, expected } = buildBatch(task, casesData.copies_per_batch);
      for (let w = 0; w < opts.warmup; w++) runMetered(tools.meterBin, hostSuiteBin, argv, expected);
      const wallNsSamples = [];
      const cpuUsSamples = [];
      const rssSamples = [];
      for (let r = 0; r < opts.runs; r++) {
        const m = runMetered(tools.meterBin, hostSuiteBin, argv, expected);
        wallNsSamples.push(m.wall_ns);
        cpuUsSamples.push(m.cpu_us);
        rssSamples.push(m.rss_kib);
        if (!rssMethod) rssMethod = m.rss_method;
      }
      const medWallNs = Math.round(median(wallNsSamples));
      const medCpuUs = Math.max(1, Math.round(median(cpuUsSamples)));
      let rssKib = Math.round(median(rssSamples));
      const vm = measurePeakVmHwm(tools.peakBin, hostSuiteBin, argv, expected);
      if (vm) rssKib = vm.rss_kib;

      const tokens = tokenizer.count(kernelTexts.get(task.index));
      taskResults.push({
        index: task.index,
        name: task.name,
        family: task.family,
        numeric: task.numeric,
        uses_array: task.uses_array,
        wall_ns: medWallNs,
        wall_ms: Number((medWallNs / 1e6).toFixed(3)),
        cpu_us: medCpuUs,
        cpu_ms: Number((medCpuUs / 1000).toFixed(3)),
        rss_kib: rssKib,
        tokens,
      });
    }

    // 7. Build & measure same-host C reference suite + compute Edition 13 rubric
    const cRefResult = opts.skipC
      ? null
      : buildAndMeasureCReference(scratch, tools, casesData, buildBatch, opts.runs, opts.warmup);
    const rubric = computeEdition13Rubric(taskResults, cRefResult, casesData.families);
    const loadavgEnd = readLoadAvg();
    const maxLoad1m = Number(Math.max(loadavgStart[0], loadavgEnd[0]).toFixed(2));
    const hostQuiet = maxLoad1m <= quietThreshold;

    // 8. Aggregate per-family & overall summaries
    const families = casesData.families.map((famName) => {
      const members = taskResults.filter((t) => t.family === famName);
      return {
        name: famName,
        tasks: members.length,
        geomean_wall_ms: Number(geomean(members.map((m) => m.wall_ms)).toFixed(3)),
        geomean_cpu_ms: Number(geomean(members.map((m) => m.cpu_ms)).toFixed(3)),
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

    const report = {
      schema_version: 3,
      generated_at: new Date().toISOString(),
      git,
      upstream: { repo: casesData.upstream_repo, commit: casesData.upstream_commit },
      host: {
        platform: process.platform,
        arch: process.arch,
        target: hostTarget,
        cpu: os.cpus()[0]?.model || "unknown",
        cpus,
        node: process.version,
        rss_method: rssMethod || "unknown",
        loadavg_start: loadavgStart,
        loadavg_end: loadavgEnd,
        max_load_1m: maxLoad1m,
        quiet_threshold_1m: quietThreshold,
        quiet: hostQuiet,
      },
      config: {
        runs: opts.runs,
        warmup: opts.warmup,
        compile_runs: opts.compileRuns,
        copies_per_batch: casesData.copies_per_batch,
        inputs_per_task: casesData.copies_per_batch * 40,
        ultrac_sha256: sha256File(ultrac),
      },
      tokenizer: { mode: tokenizer.mode, exact: tokenizer.exact },
      safety,
      tests,
      startup: {
        ultra: {
          wall_ms: Number((median(uStartWalls) / 1e6).toFixed(3)),
          cpu_us: Math.max(1, Math.round(median(uStartCpus))),
          rss_kib: uStartRss,
        },
        c: cRefResult?.startup || null,
      },
      binaries,
      c_reference: cRefResult
        ? {
            mode: cRefResult.mode,
            suite_bytes: cRefResult.suite_bytes,
            empty_bytes: cRefResult.empty_bytes,
            build_ms: cRefResult.build_ms,
            tasks: cRefResult.tasks,
          }
        : null,
      rubric,
      summary: {
        passed: taskResults.length,
        total_tasks: casesData.tasks.length,
        total_wall_ms: totalWallMs,
        geomean_wall_ms: Number(geomean(taskResults.map((t) => t.wall_ms)).toFixed(3)),
        geomean_cpu_ms: Number(geomean(taskResults.map((t) => t.cpu_ms)).toFixed(3)),
        geomean_rss_kib: Number(geomean(taskResults.map((t) => t.rss_kib)).toFixed(1)),
        array_tasks_count: arrayTasks.length,
        array_tasks_geomean_rss_kib: Number(geomean(arrayTasks.map((t) => t.rss_kib)).toFixed(1)),
        array_tasks_max_rss_kib: Math.max(...arrayTasks.map((t) => t.rss_kib)),
        host_compile_ms: binaries.suite[hostTarget].build_ms,
        tokens_sum: tokensSum,
        suite_total_tokens: tokenizer.count(suiteSource),
      },
      families,
      tasks: taskResults,
    };

    // 9. Compare against stored baseline / score-baseline
    let baseline = null;
    let scoreBaseline = null;
    let comparison = null;
    if (!opts.updateBaseline && fs.existsSync(BASELINE_PATH)) {
      baseline = JSON.parse(fs.readFileSync(BASELINE_PATH, "utf8"));
      if (fs.existsSync(SCORE_BASELINE_PATH)) {
        scoreBaseline = JSON.parse(fs.readFileSync(SCORE_BASELINE_PATH, "utf8"));
      }
      const hostKey = `${report.host.platform}/${report.host.arch}`;
      const hostBase = scoreBaseline?.hosts?.[hostKey] || null;
      const effWallBase = hostBase?.total_wall_ms ?? baseline.summary.total_wall_ms;
      const effCompileBase =
        hostBase?.host_compile_ms ??
        baseline.summary?.host_compile_ms ??
        baseline.binaries?.suite?.[hostTarget]?.build_ms ??
        null;
      const sameMachine =
        Boolean(hostBase) ||
        (baseline.host?.platform === report.host.platform &&
          baseline.host?.arch === report.host.arch &&
          baseline.host?.cpu === report.host.cpu);
      const baseHostSuiteSha = baseline.binaries?.suite?.[hostTarget]?.sha256 || null;
      const baseHostEmptySha = baseline.binaries?.empty?.[hostTarget]?.sha256 || null;
      comparison = {
        baseline_commit: baseline.git?.short || "unknown",
        same_machine: sameMachine,
        suite_binary_identical: Boolean(baseHostSuiteSha && binaries.suite[hostTarget].sha256 === baseHostSuiteSha),
        empty_binary_identical: Boolean(baseHostEmptySha && binaries.empty[hostTarget].sha256 === baseHostEmptySha),
        total_wall_base_ms: effWallBase,
        host_compile_base_ms: effCompileBase,
        total_wall_ratio: report.summary.total_wall_ms / effWallBase,
        geomean_wall_ratio: report.summary.geomean_wall_ms / baseline.summary.geomean_wall_ms,
        geomean_rss_ratio:
          baseline.summary.geomean_rss_kib > 0
            ? report.summary.geomean_rss_kib / baseline.summary.geomean_rss_kib
            : 1,
        array_max_rss_ratio:
          baseline.summary.array_tasks_max_rss_kib > 0
            ? report.summary.array_tasks_max_rss_kib / baseline.summary.array_tasks_max_rss_kib
            : 1,
        tokens_o200k_base: baseline.summary.tokens_sum.o200k_base,
        tokens_o200k_ratio: report.summary.tokens_sum.o200k_base / baseline.summary.tokens_sum.o200k_base,
        suite_elf_ratio:
          report.binaries.suite["linux-x86_64"].bytes / baseline.binaries.suite["linux-x86_64"].bytes,
        empty_elf_ratio:
          report.binaries.empty["linux-x86_64"].bytes / baseline.binaries.empty["linux-x86_64"].bytes,
        compile_ratio: effCompileBase ? report.summary.host_compile_ms / effCompileBase : null,
        baseline_rubric_overall: scoreBaseline?.rubric?.overall || baseline.rubric?.overall || null,
        baseline_task_rss: Object.fromEntries((baseline.tasks || []).map((t) => [t.name, t.rss_kib])),
      };
    }

    // 10. Update baseline.json & score-baseline.json if requested
    if (opts.updateBaseline) {
      const darwinArrBudget =
        opts.maxArrayRssKib ?? Math.ceil((report.summary.array_tasks_max_rss_kib + 64) / 32) * 32;
      const linuxArrBudget = process.platform === "linux" ? darwinArrBudget : 1504;
      const darwinGeoRssBudget =
        opts.maxGeomeanRssKib ?? Math.ceil((report.summary.geomean_rss_kib + 64) / 32) * 32;
      const linuxGeoRssBudget = process.platform === "linux" ? darwinGeoRssBudget : 1472;
      const emptyElfBudget =
        opts.maxEmptyElfBytes ?? Math.max(2048, Math.ceil((report.binaries.empty["linux-x86_64"].bytes * 1.05) / 1024) * 1024);
      const suiteElfBudget =
        opts.maxSuiteElfBytes ?? Math.ceil((report.binaries.suite["linux-x86_64"].bytes * 1.03) / 1024) * 1024;
      const existingHosts = fs.existsSync(SCORE_BASELINE_PATH)
        ? JSON.parse(fs.readFileSync(SCORE_BASELINE_PATH, "utf8")).hosts || {}
        : {};
      const hostKey = `${report.host.platform}/${report.host.arch}`;
      const minRubricScore = report.rubric
        ? Number((report.rubric.overall.index_score - 3.0).toFixed(2))
        : 45.0;
      const budgets = {
        array_task_rss_kib: process.platform === "linux" ? linuxArrBudget : darwinArrBudget,
        darwin_array_task_rss_kib: darwinArrBudget,
        linux_array_task_rss_kib: linuxArrBudget,
        geomean_rss_kib: process.platform === "linux" ? linuxGeoRssBudget : darwinGeoRssBudget,
        darwin_geomean_rss_kib: darwinGeoRssBudget,
        linux_geomean_rss_kib: linuxGeoRssBudget,
        empty_linux_elf_bytes: emptyElfBudget,
        suite_linux_elf_bytes: suiteElfBudget,
        max_time_regress_pct: opts.maxTimeRegressPct,
        max_compile_regress_pct: opts.maxCompileRegressPct,
        min_rubric_score: minRubricScore,
      };
      const baselineObj = { ...report, budgets };
      fs.writeFileSync(BASELINE_PATH, JSON.stringify(baselineObj, null, 2) + "\n");

      const scoreBaselineObj = {
        schema_version: 2,
        generated_at: report.generated_at,
        git: report.git,
        host: report.host,
        hosts: {
          ...existingHosts,
          [hostKey]: {
            git: report.git.short,
            cpu: report.host.cpu,
            loadavg_max_1m: report.host.max_load_1m,
            total_wall_ms: report.summary.total_wall_ms,
            host_compile_ms: report.summary.host_compile_ms,
            array_tasks_max_rss_kib: report.summary.array_tasks_max_rss_kib,
            rubric_index_score: report.rubric?.overall?.index_score ?? null,
          },
        },
        tokenizer: report.tokenizer,
        safety: report.safety,
        rubric: report.rubric,
        startup: report.startup,
        summary: report.summary,
        binaries: {
          suite: report.binaries.suite,
          empty: report.binaries.empty,
        },
        budgets,
      };
      fs.writeFileSync(SCORE_BASELINE_PATH, JSON.stringify(scoreBaselineObj, null, 2) + "\n");
      console.log(`Updated ${path.relative(REPO, BASELINE_PATH)} and ${path.relative(REPO, SCORE_BASELINE_PATH)}`);
      baseline = baselineObj;
      scoreBaseline = scoreBaselineObj;
    }

    // 11. Evaluate gates (before rendering Markdown so CI summary includes advisories/verdict)
    const gateResult = evaluateGates(report, baseline, scoreBaseline, comparison, opts);
    if (gateResult) report.gate = gateResult;

    // 12. Render markdown & write outputs
    const markdown = renderMarkdown(report, comparison, gateResult);
    if (opts.writeResults || opts.outDir) {
      const targetDir = opts.outDir || RESULTS_DIR;
      fs.mkdirSync(targetDir, { recursive: true });
      const jsonOut = path.join(targetDir, `${git.short}.json`);
      const mdOut = path.join(targetDir, `${git.short}.md`);
      fs.writeFileSync(jsonOut, JSON.stringify(report, null, 2) + "\n");
      fs.writeFileSync(mdOut, markdown);
      console.log(`Wrote ${path.relative(REPO, jsonOut)} and ${path.relative(REPO, mdOut)}`);
    }
    if (opts.summaryMd) {
      fs.mkdirSync(path.dirname(opts.summaryMd), { recursive: true });
      fs.appendFileSync(opts.summaryMd, markdown + "\n");
    }

    // 13. Print concise summary line + 12 array-task RSS numbers
    const rubricStr = report.rubric
      ? `score=${fmt(report.rubric.overall.index_score, 2)} (T=${fmt(report.rubric.overall.time_score, 2)} M=${fmt(report.rubric.overall.memory_score, 2)} S=${fmt(report.rubric.overall.source_score, 2)})`
      : "score=n/a";
    const binStatus = comparison
      ? comparison.suite_binary_identical
        ? "bin=identical"
        : "bin=changed"
      : "baseline";
    const ratioStr = comparison
      ? `vs ${comparison.baseline_commit} (${binStatus}): wall=${fmt(comparison.total_wall_ratio, 3)}x compile=${comparison.compile_ratio ? fmt(comparison.compile_ratio, 3) + "x" : "n/a"} rss=${fmt(comparison.geomean_rss_ratio, 3)}x elf=${fmt(comparison.empty_elf_ratio, 3)}x`
      : "baseline";
    console.log(
      `SUMMARY ${git.short}: ${report.summary.passed}/${report.summary.total_tasks} ok | ${rubricStr} | ` +
        `load1m=${report.host.max_load_1m} (${report.host.quiet ? "quiet" : "busy"}) | ` +
        `wall=${fmt(report.summary.total_wall_ms, 1)}ms compile=${fmt(report.summary.host_compile_ms, 1)}ms | ` +
        `rss_geo=${fmt(report.summary.geomean_rss_kib, 1)}KiB array_max=${report.summary.array_tasks_max_rss_kib}KiB | ` +
        `empty_elf=${report.binaries.empty["linux-x86_64"].bytes}B suite_elf=${report.binaries.suite["linux-x86_64"].bytes}B | ` +
        `tokens=${report.summary.tokens_sum.o200k_base} | ${ratioStr}`
    );
    console.log("ARRAY_12_RSS_KIB: " + arrayTasks.map((t) => `${t.name}=${t.rss_kib}`).join(" "));

    // 14. Report gate results
    if (gateResult) {
      if (gateResult.advisories.length > 0) {
        console.log("ADVISORY WARNINGS (non-fatal):");
        for (const a of gateResult.advisories) console.log(`  - ${a}`);
      }
      if (!gateResult.passed) {
        console.error("REGRESSION GATE FAILED:");
        for (const f of gateResult.failures) console.error(`  - ${f}`);
        process.exit(1);
      }
      console.log(
        `REGRESSION GATE PASSED (mode=${gateResult.mode}, 96/96 exact, ${safety.summary}, ` +
          `rss_geo=${fmt(report.summary.geomean_rss_kib, 1)}<=${gateResult.budgets.geomean_rss_kib ?? "n/a"}KiB, ` +
          `array_max_rss=${report.summary.array_tasks_max_rss_kib}<=${gateResult.budgets.array_task_rss_kib}KiB, ` +
          `empty_elf=${report.binaries.empty["linux-x86_64"].bytes}<=${gateResult.budgets.empty_linux_elf_bytes}B, ` +
          `tokens=${report.summary.tokens_sum.o200k_base}, load1m=${report.host.max_load_1m})`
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
