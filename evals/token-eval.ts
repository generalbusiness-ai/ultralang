#!/usr/bin/env bun
/**
 * UltraLang Permanent Token Usage Evaluator (zero Python, zero Rust, zero C).
 *
 * Uses exact `o200k_base` tokenization (`gpt-tokenizer/encoding/o200k_base`,
 * verified 100.000% bit-exact with OpenAI `tiktoken:o200k_base`) to measure:
 *   1. Full repository `.ultra` corpus (files, LOC, code LOC, bytes, o200k_base tokens)
 *      broken down across architectural buckets (`lib/compiler/`, `lib/crypto/`,
 *      `lib/actor/`, `lib/std/`, `lib/other/`, `tools/ultraboot/`, `examples/ultra/`,
 *      `examples/ultrac/`, `examples/other/`, `tests/`, `sites/`).
 *   2. Top-N heaviest `.ultra` files by `o200k_base` tokens (default: 15).
 *   3. Canonical Agent-Task Token Suite (`evals/token-tasks/*.ultra`) tracking
 *      agent token density across RFD0020 phases A -> E.
 *   4. `--compare <baseline.json>` exact Before -> After delta reports.
 *
 * Usage:
 *   bun evals/token-eval.ts
 *   bun evals/token-eval.ts --out evals/token-baseline-v0.88.0.json
 *   bun evals/token-eval.ts --compare [evals/token-baseline-v0.88.0.json]
 *   bun evals/token-eval.ts --compare evals/token-baseline-v0.88.0.json --fail-on-regression 2
 *   bun evals/token-eval.ts --json
 */

import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";

type EncodeFn = (input: string) => number[];

async function loadEncoder(): Promise<EncodeFn> {
  try {
    const mod = await import("gpt-tokenizer/encoding/o200k_base");
    return mod.encode as EncodeFn;
  } catch (err) {
    console.error(
      "error: failed to load `gpt-tokenizer/encoding/o200k_base`.\n" +
        "Install evals dependencies once with:\n" +
        "  (cd evals && bun install)\n" +
        `Details: ${err instanceof Error ? err.message : String(err)}`
    );
    process.exit(2);
  }
}

export interface FileMetric {
  path: string;
  bucket: string;
  loc: number;
  code_loc: number;
  bytes: number;
  tokens_o200k: number;
}

export interface AggregateMetric {
  files: number;
  loc: number;
  code_loc: number;
  bytes: number;
  tokens_o200k: number;
}

export interface TokenReport {
  schema_version: number;
  generated_at: string;
  git_commit: string;
  git_branch: string;
  git_dirty: boolean;
  tokenizer: "o200k_base (gpt-tokenizer)";
  elapsed_ms: number;
  corpus: {
    totals: AggregateMetric;
    buckets: Record<string, AggregateMetric>;
    top_files: FileMetric[];
    files: FileMetric[];
  };
  canonical_tasks: {
    totals: AggregateMetric;
    tasks: FileMetric[];
  };
}

const DEFAULT_BASELINE_REL = "evals/token-baseline-v0.88.0.json";

const ORDERED_BUCKETS = [
  "lib/compiler/",
  "lib/crypto/",
  "lib/actor/",
  "lib/std/",
  "lib/other/",
  "tools/ultraboot/",
  "examples/ultra/",
  "examples/ultrac/",
  "examples/other/",
  "tests/",
  "sites/",
] as const;

const IGNORED_DIRS = new Set([
  ".git",
  "node_modules",
  "target",
  ".cache",
  "results",
  "eval-runs",
]);

function classifyBucket(rel: string): string {
  if (rel.startsWith("lib/compiler/")) return "lib/compiler/";
  if (rel.startsWith("lib/crypto/")) return "lib/crypto/";
  if (rel.startsWith("lib/actor/")) return "lib/actor/";
  if (rel.startsWith("lib/std/")) return "lib/std/";
  if (rel.startsWith("lib/")) return "lib/other/";
  if (rel.startsWith("tools/ultraboot/")) return "tools/ultraboot/";
  if (rel.startsWith("examples/ultra/")) return "examples/ultra/";
  if (rel.startsWith("examples/ultrac/")) return "examples/ultrac/";
  if (rel.startsWith("examples/")) return "examples/other/";
  if (rel.startsWith("tests/")) return "tests/";
  if (rel.startsWith("sites/")) return "sites/";
  return "other/";
}

/**
 * Policy: token budgets gate ONLY program-facing `.ultra` files (final programs
 * agents read/write: `examples/**` excluding compiler drivers, `bench/**`,
 * `sites/**`, `tests/**`, `evals/token-tasks/**`, etc.).
 * Libraries (`lib/**`, including `lib/std`, `lib/ui`, `lib/compiler`) and
 * compiler/bootstrap driver source (`examples/ultrac/**`, `examples/ultra/**`,
 * `tools/ultraboot/**`) are reported separately as informational and NOT gated.
 */
export function isLibOrCompilerSource(rel: string): boolean {
  return (
    rel.startsWith("lib/") ||
    rel.startsWith("examples/ultrac/") ||
    rel.startsWith("examples/ultra/") ||
    rel.startsWith("tools/ultraboot/")
  );
}

function emptyAgg(): AggregateMetric {
  return { files: 0, loc: 0, code_loc: 0, bytes: 0, tokens_o200k: 0 };
}

function addToAgg(agg: AggregateMetric, f: FileMetric): void {
  agg.files += 1;
  agg.loc += f.loc;
  agg.code_loc += f.code_loc;
  agg.bytes += f.bytes;
  agg.tokens_o200k += f.tokens_o200k;
}

function walkUltraFiles(root: string, dir = root, out: string[] = []): string[] {
  const entries = readdirSync(dir, { withFileTypes: true });
  for (const ent of entries) {
    if (ent.isDirectory()) {
      if (IGNORED_DIRS.has(ent.name)) continue;
      walkUltraFiles(root, join(dir, ent.name), out);
    } else if (ent.isFile() && ent.name.endsWith(".ultra")) {
      out.push(join(dir, ent.name));
    }
  }
  return out;
}

function countLoc(src: string): { loc: number; code_loc: number } {
  if (src.length === 0) return { loc: 0, code_loc: 0 };
  const lines = src.split(/\r?\n/);
  // Ignore trailing empty element from final newline so count matches standard `wc -l` / Python splitlines().
  if (lines.length > 0 && lines[lines.length - 1] === "") {
    lines.pop();
  }
  let code_loc = 0;
  for (const line of lines) {
    const trimmed = line.trim();
    if (trimmed.length === 0) continue;
    if (trimmed.startsWith("#") || trimmed.startsWith("//")) continue;
    code_loc += 1;
  }
  return { loc: lines.length, code_loc };
}

function gitInfo(root: string): { commit: string; branch: string; dirty: boolean } {
  const run = (args: string[]): string => {
    try {
      return execFileSync("git", ["-C", root, ...args], {
        encoding: "utf8",
        stdio: ["ignore", "pipe", "ignore"],
      }).trim();
    } catch {
      return "";
    }
  };
  const commit = run(["rev-parse", "HEAD"]) || "unknown";
  const branch = run(["branch", "--show-current"]) || "detached";
  const dirty = run(["status", "--porcelain"]).length > 0;
  return { commit, branch, dirty };
}

function fmtInt(n: number): string {
  return n.toLocaleString("en-US");
}

function fmtSigned(n: number): string {
  if (n > 0) return `+${fmtInt(n)}`;
  if (n < 0) return `-${fmtInt(Math.abs(n))}`;
  return "0";
}

function fmtPct(num: number, den: number): string {
  if (den === 0) return "0.00%";
  return `${((100 * num) / den).toFixed(2)}%`;
}

function fmtSignedPct(delta: number, base: number): string {
  if (base === 0) return delta === 0 ? "0.00%" : "+inf%";
  const pct = (100 * delta) / base;
  const sign = pct > 0 ? "+" : "";
  return `${sign}${pct.toFixed(2)}%`;
}

function printTable(headers: string[], rows: string[][], alignRight: boolean[]): void {
  const widths = headers.map((h, i) =>
    Math.max(h.length, ...rows.map((r) => (r[i] ?? "").length))
  );
  const fmtRow = (cols: string[]) =>
    "| " +
    cols
      .map((c, i) => (alignRight[i] ? c.padStart(widths[i]) : c.padEnd(widths[i])))
      .join(" | ") +
    " |";
  const sep =
    "|-" +
    widths
      .map((w, i) => (alignRight[i] ? "-".repeat(Math.max(1, w - 1)) + ":" : "-".repeat(w)))
      .join("-|-") +
    "-|";
  console.log(fmtRow(headers));
  console.log(sep);
  for (const r of rows) console.log(fmtRow(r));
}

function printReport(report: TokenReport, topN: number): void {
  const t = report.corpus.totals;
  const ct = report.canonical_tasks.totals;
  const dirtyTag = report.git_dirty ? " (dirty)" : "";
  console.log(
    `\n=== UltraLang Token Usage Eval (${report.git_commit.slice(0, 12)} on ${report.git_branch}${dirtyTag}) ===`
  );
  console.log(
    `Tokenizer: ${report.tokenizer} | Elapsed: ${report.elapsed_ms.toFixed(1)} ms\n`
  );

  console.log("## 1. Repository `.ultra` Corpus by Bucket\n");
  const bucketRows: string[][] = [];
  for (const [b, agg] of Object.entries(report.corpus.buckets)) {
    bucketRows.push([
      b,
      fmtInt(agg.files),
      fmtInt(agg.loc),
      fmtInt(agg.code_loc),
      fmtInt(agg.bytes),
      fmtInt(agg.tokens_o200k),
      fmtPct(agg.tokens_o200k, t.tokens_o200k),
    ]);
  }
  bucketRows.push([
    "TOTAL CORPUS",
    fmtInt(t.files),
    fmtInt(t.loc),
    fmtInt(t.code_loc),
    fmtInt(t.bytes),
    fmtInt(t.tokens_o200k),
    "100.00%",
  ]);
  printTable(
    ["Bucket", "Files", "LOC", "Code LOC", "Bytes", "o200k Tokens", "% Repo"],
    bucketRows,
    [false, true, true, true, true, true, true]
  );

  console.log(`\n## 2. Top-${topN} Heaviest \`.ultra\` Files (o200k_base)\n`);
  const topRows = report.corpus.top_files.slice(0, topN).map((f, idx) => [
    String(idx + 1),
    f.path,
    f.bucket,
    fmtInt(f.loc),
    fmtInt(f.bytes),
    fmtInt(f.tokens_o200k),
    fmtPct(f.tokens_o200k, t.tokens_o200k),
  ]);
  printTable(
    ["#", "File", "Bucket", "LOC", "Bytes", "o200k Tokens", "% Repo"],
    topRows,
    [true, false, false, true, true, true, true]
  );

  console.log("\n## 3. Canonical Agent-Task Token Suite (`evals/token-tasks/`)\n");
  const taskRows = report.canonical_tasks.tasks.map((f) => [
    f.path.replace(/^evals\/token-tasks\//, ""),
    fmtInt(f.loc),
    fmtInt(f.code_loc),
    fmtInt(f.bytes),
    fmtInt(f.tokens_o200k),
    f.code_loc > 0 ? (f.tokens_o200k / f.code_loc).toFixed(2) : "0.00",
  ]);
  taskRows.push([
    "TOTAL (5 TASKS)",
    fmtInt(ct.loc),
    fmtInt(ct.code_loc),
    fmtInt(ct.bytes),
    fmtInt(ct.tokens_o200k),
    ct.code_loc > 0 ? (ct.tokens_o200k / ct.code_loc).toFixed(2) : "0.00",
  ]);
  printTable(
    ["Task", "LOC", "Code LOC", "Bytes", "o200k Tokens", "Tok/CodeLOC"],
    taskRows,
    [false, true, true, true, true, true]
  );
}

export interface ComparisonSummary {
  corpusDeltaPct: number;
  programSameFilesDeltaPct: number;
  programSameFilesCount: number;
  libCompilerSameFilesDeltaPct: number;
  libCompilerSameFilesCount: number;
  libTotalTokens: number;
  sameFilesDeltaPct: number;
  sameFilesCount: number;
  tasksDeltaPct: number;
}

export function computeComparisonSummary(base: TokenReport, cur: TokenReport): ComparisonSummary {
  const bt = base.corpus.totals;
  const ct = cur.corpus.totals;
  const dTotTok = ct.tokens_o200k - bt.tokens_o200k;

  const baseFiles = new Map(base.corpus.files.map((f) => [f.path, f]));
  const curFiles = new Map(cur.corpus.files.map((f) => [f.path, f]));

  let sameFilesCount = 0;
  let sameBaseTok = 0;
  let sameCurTok = 0;

  let progSameCount = 0;
  let progSameBaseTok = 0;
  let progSameCurTok = 0;

  let libCompSameCount = 0;
  let libCompSameBaseTok = 0;
  let libCompSameCurTok = 0;

  for (const [p, bf] of baseFiles) {
    const cf = curFiles.get(p);
    if (!cf) continue;
    sameFilesCount += 1;
    sameBaseTok += bf.tokens_o200k;
    sameCurTok += cf.tokens_o200k;
    if (isLibOrCompilerSource(p)) {
      libCompSameCount += 1;
      libCompSameBaseTok += bf.tokens_o200k;
      libCompSameCurTok += cf.tokens_o200k;
    } else {
      progSameCount += 1;
      progSameBaseTok += bf.tokens_o200k;
      progSameCurTok += cf.tokens_o200k;
    }
  }

  let libTotalTokens = 0;
  for (const f of cur.corpus.files) {
    if (f.path.startsWith("lib/")) libTotalTokens += f.tokens_o200k;
  }

  const bct = base.canonical_tasks.totals;
  const cct = cur.canonical_tasks.totals;
  const dTaskTok = cct.tokens_o200k - bct.tokens_o200k;

  return {
    corpusDeltaPct: bt.tokens_o200k > 0 ? (100 * dTotTok) / bt.tokens_o200k : 0,
    programSameFilesDeltaPct:
      progSameBaseTok > 0 ? (100 * (progSameCurTok - progSameBaseTok)) / progSameBaseTok : 0,
    programSameFilesCount: progSameCount,
    libCompilerSameFilesDeltaPct:
      libCompSameBaseTok > 0
        ? (100 * (libCompSameCurTok - libCompSameBaseTok)) / libCompSameBaseTok
        : 0,
    libCompilerSameFilesCount: libCompSameCount,
    libTotalTokens,
    sameFilesDeltaPct: sameBaseTok > 0 ? (100 * (sameCurTok - sameBaseTok)) / sameBaseTok : 0,
    sameFilesCount,
    tasksDeltaPct: bct.tokens_o200k > 0 ? (100 * dTaskTok) / bct.tokens_o200k : 0,
  };
}

export function checkRegressionGate(
  summary: ComparisonSummary,
  failMaxPct: number
): { passed: boolean; message: string } {
  const failed =
    summary.tasksDeltaPct > failMaxPct || summary.programSameFilesDeltaPct > failMaxPct;
  const detail =
    `(tasks: ${summary.tasksDeltaPct.toFixed(2)}%, ` +
    `program-same-files[${summary.programSameFilesCount}]: ${summary.programSameFilesDeltaPct.toFixed(2)}%; ` +
    `info: lib/compiler-same-files[${summary.libCompilerSameFilesCount}]: ${summary.libCompilerSameFilesDeltaPct.toFixed(2)}%, ` +
    `lib/** total: ${fmtInt(summary.libTotalTokens)} tok, ` +
    `all-same-files[${summary.sameFilesCount}]: ${summary.sameFilesDeltaPct.toFixed(2)}%, ` +
    `total-corpus: ${summary.corpusDeltaPct.toFixed(2)}%)`;
  if (failed) {
    return {
      passed: false,
      message: `FAIL: token regression exceeded +${failMaxPct}% ${detail}`,
    };
  }
  return {
    passed: true,
    message: `PASS: token regression check <= +${failMaxPct}% ${detail}`,
  };
}

function printComparison(base: TokenReport, cur: TokenReport, baselinePath: string): ComparisonSummary {
  console.log(
    `\n=== Token Comparison: ${baselinePath} (${base.git_commit.slice(0, 12)}) -> CURRENT (${cur.git_commit.slice(0, 12)}) ===\n`
  );

  const allBucketKeys = Array.from(
    new Set([...Object.keys(base.corpus.buckets), ...Object.keys(cur.corpus.buckets)])
  );
  const bRows: string[][] = [];
  for (const k of allBucketKeys) {
    const ba = base.corpus.buckets[k] ?? emptyAgg();
    const ca = cur.corpus.buckets[k] ?? emptyAgg();
    const dTok = ca.tokens_o200k - ba.tokens_o200k;
    const dLoc = ca.loc - ba.loc;
    const dFiles = ca.files - ba.files;
    bRows.push([
      k,
      fmtSigned(dFiles),
      fmtSigned(dLoc),
      fmtInt(ba.tokens_o200k),
      fmtInt(ca.tokens_o200k),
      fmtSigned(dTok),
      fmtSignedPct(dTok, ba.tokens_o200k),
    ]);
  }
  const bt = base.corpus.totals;
  const ct = cur.corpus.totals;
  const dTotTok = ct.tokens_o200k - bt.tokens_o200k;
  bRows.push([
    "TOTAL CORPUS",
    fmtSigned(ct.files - bt.files),
    fmtSigned(ct.loc - bt.loc),
    fmtInt(bt.tokens_o200k),
    fmtInt(ct.tokens_o200k),
    fmtSigned(dTotTok),
    fmtSignedPct(dTotTok, bt.tokens_o200k),
  ]);

  // Same-file deltas split between GATED program-facing files and INFORMATIONAL lib/compiler files
  const baseFiles = new Map(base.corpus.files.map((f) => [f.path, f]));
  const curFiles = new Map(cur.corpus.files.map((f) => [f.path, f]));
  let sameFilesCount = 0;
  let sameBaseTok = 0;
  let sameCurTok = 0;
  let sameBaseLoc = 0;
  let sameCurLoc = 0;

  let progCount = 0;
  let progBaseTok = 0;
  let progCurTok = 0;
  let progBaseLoc = 0;
  let progCurLoc = 0;

  let libCompCount = 0;
  let libCompBaseTok = 0;
  let libCompCurTok = 0;
  let libCompBaseLoc = 0;
  let libCompCurLoc = 0;

  for (const [p, bf] of baseFiles) {
    const cf = curFiles.get(p);
    if (!cf) continue;
    sameFilesCount += 1;
    sameBaseTok += bf.tokens_o200k;
    sameCurTok += cf.tokens_o200k;
    sameBaseLoc += bf.loc;
    sameCurLoc += cf.loc;
    if (isLibOrCompilerSource(p)) {
      libCompCount += 1;
      libCompBaseTok += bf.tokens_o200k;
      libCompCurTok += cf.tokens_o200k;
      libCompBaseLoc += bf.loc;
      libCompCurLoc += cf.loc;
    } else {
      progCount += 1;
      progBaseTok += bf.tokens_o200k;
      progCurTok += cf.tokens_o200k;
      progBaseLoc += bf.loc;
      progCurLoc += cf.loc;
    }
  }
  const dProgTok = progCurTok - progBaseTok;
  const dLibCompTok = libCompCurTok - libCompBaseTok;
  const dSameTok = sameCurTok - sameBaseTok;
  bRows.push([
    `PROGRAM SAME FILES (${progCount}) [GATED]`,
    "0",
    fmtSigned(progCurLoc - progBaseLoc),
    fmtInt(progBaseTok),
    fmtInt(progCurTok),
    fmtSigned(dProgTok),
    fmtSignedPct(dProgTok, progBaseTok),
  ]);
  bRows.push([
    `LIB/COMPILER SAME FILES (${libCompCount}) [INFO]`,
    "0",
    fmtSigned(libCompCurLoc - libCompBaseLoc),
    fmtInt(libCompBaseTok),
    fmtInt(libCompCurTok),
    fmtSigned(dLibCompTok),
    fmtSignedPct(dLibCompTok, libCompBaseTok),
  ]);
  bRows.push([
    `ALL SAME FILES (${sameFilesCount}) [INFO]`,
    "0",
    fmtSigned(sameCurLoc - sameBaseLoc),
    fmtInt(sameBaseTok),
    fmtInt(sameCurTok),
    fmtSigned(dSameTok),
    fmtSignedPct(dSameTok, sameBaseTok),
  ]);
  console.log("## Corpus Bucket Deltas\n");
  printTable(
    ["Bucket", "dFiles", "dLOC", "Base Tok", "Cur Tok", "dTokens", "d%"],
    bRows,
    [false, true, true, true, true, true, true]
  );

  // Canonical task deltas
  const baseTasks = new Map(base.canonical_tasks.tasks.map((t) => [t.path, t]));
  const curTasks = new Map(cur.canonical_tasks.tasks.map((t) => [t.path, t]));
  const allTasks = Array.from(new Set([...baseTasks.keys(), ...curTasks.keys()])).sort();
  const tRows: string[][] = [];
  for (const p of allTasks) {
    const bf = baseTasks.get(p);
    const cf = curTasks.get(p);
    const bTok = bf?.tokens_o200k ?? 0;
    const cTok = cf?.tokens_o200k ?? 0;
    const bLoc = bf?.loc ?? 0;
    const cLoc = cf?.loc ?? 0;
    const dTok = cTok - bTok;
    tRows.push([
      p.replace(/^evals\/token-tasks\//, ""),
      fmtSigned(cLoc - bLoc),
      fmtInt(bTok),
      fmtInt(cTok),
      fmtSigned(dTok),
      fmtSignedPct(dTok, bTok),
    ]);
  }
  const bct = base.canonical_tasks.totals;
  const cct = cur.canonical_tasks.totals;
  const dTaskTok = cct.tokens_o200k - bct.tokens_o200k;
  tRows.push([
    "TOTAL (TASKS)",
    fmtSigned(cct.loc - bct.loc),
    fmtInt(bct.tokens_o200k),
    fmtInt(cct.tokens_o200k),
    fmtSigned(dTaskTok),
    fmtSignedPct(dTaskTok, bct.tokens_o200k),
  ]);
  console.log("\n## Canonical Agent-Task Deltas\n");
  printTable(
    ["Task", "dLOC", "Base Tok", "Cur Tok", "dTokens", "d%"],
    tRows,
    [false, true, true, true, true, true]
  );

  // File movers
  const allPaths = Array.from(new Set([...baseFiles.keys(), ...curFiles.keys()]));
  const movers = allPaths
    .map((p) => {
      const bTok = baseFiles.get(p)?.tokens_o200k ?? 0;
      const cTok = curFiles.get(p)?.tokens_o200k ?? 0;
      return { path: p, bTok, cTok, delta: cTok - bTok };
    })
    .filter((m) => m.delta !== 0);

  if (movers.length > 0) {
    const saved = [...movers].filter((m) => m.delta < 0).sort((a, b) => a.delta - b.delta).slice(0, 10);
    const grown = [...movers].filter((m) => m.delta > 0).sort((a, b) => b.delta - a.delta).slice(0, 5);
    if (saved.length > 0) {
      console.log("\n## Top Token Reductions (Files)\n");
      printTable(
        ["File", "Base Tok", "Cur Tok", "dTokens", "d%"],
        saved.map((m) => [m.path, fmtInt(m.bTok), fmtInt(m.cTok), fmtSigned(m.delta), fmtSignedPct(m.delta, m.bTok)]),
        [false, true, true, true, true]
      );
    }
    if (grown.length > 0) {
      console.log("\n## Top Token Increases (Files)\n");
      printTable(
        ["File", "Base Tok", "Cur Tok", "dTokens", "d%"],
        grown.map((m) => [m.path, fmtInt(m.bTok), fmtInt(m.cTok), fmtSigned(m.delta), fmtSignedPct(m.delta, m.bTok)]),
        [false, true, true, true, true]
      );
    }
  } else {
    console.log("\n(Zero file-level token deltas vs baseline.)");
  }

  return computeComparisonSummary(base, cur);
}

function usage(): void {
  console.log(`Usage: bun evals/token-eval.ts [options]

Options:
  --compare [baseline.json]     Compare current repo & canonical tasks against baseline JSON
                                (default: ${DEFAULT_BASELINE_REL})
  --out <path.json>             Write full JSON report to <path.json>
  --json                        Emit full JSON report to stdout (no ASCII tables)
  --quiet                       Suppress table output (use with --out)
  --top <N>                     Number of heaviest files to show (default: 15)
  --root <dir>                  Repository root directory (default: parent of evals/)
  --fail-on-regression [pct]    Exit 1 if canonical tasks or program-facing same-file tokens grow > pct% (default: 0; lib/** and compiler source are informational only)
  -h, --help                    Show this help`);
}

async function main(): Promise<void> {
  const args = process.argv.slice(2);
  let comparePath: string | null = null;
  let outPath: string | null = null;
  let emitJson = false;
  let quiet = false;
  let topN = 15;
  let rootDir = resolve(dirname(import.meta.path), "..");
  let failMaxPct: number | null = null;

  for (let i = 0; i < args.length; i++) {
    const a = args[i];
    if (a === "-h" || a === "--help") {
      usage();
      process.exit(0);
    } else if (a === "--compare") {
      const next = args[i + 1];
      if (next !== undefined && !next.startsWith("-")) {
        comparePath = args[++i];
      } else {
        comparePath = DEFAULT_BASELINE_REL;
      }
    } else if (a === "--out") {
      outPath = args[++i] ?? null;
      if (!outPath) {
        console.error("error: --out requires a path");
        process.exit(2);
      }
    } else if (a === "--json") {
      emitJson = true;
    } else if (a === "--quiet") {
      quiet = true;
    } else if (a === "--top") {
      topN = Number(args[++i] ?? "15");
      if (!Number.isFinite(topN) || topN < 1) {
        console.error("error: --top must be a positive integer");
        process.exit(2);
      }
    } else if (a === "--root") {
      rootDir = resolve(args[++i] ?? ".");
    } else if (a === "--fail-on-regression") {
      const next = args[i + 1];
      if (next !== undefined && !next.startsWith("-")) {
        failMaxPct = Number(args[++i]);
      } else {
        failMaxPct = 0;
      }
      if (!Number.isFinite(failMaxPct)) {
        console.error("error: --fail-on-regression threshold must be numeric");
        process.exit(2);
      }
    } else {
      console.error(`error: unknown argument '${a}'`);
      usage();
      process.exit(2);
    }
  }

  const encode = await loadEncoder();
  const t0 = performance.now();

  const allPaths = walkUltraFiles(rootDir).sort();
  const buckets: Record<string, AggregateMetric> = {};
  for (const b of ORDERED_BUCKETS) buckets[b] = emptyAgg();

  const corpusTotals = emptyAgg();
  const corpusFiles: FileMetric[] = [];
  const taskTotals = emptyAgg();
  const taskFiles: FileMetric[] = [];

  for (const absPath of allPaths) {
    const rel = relative(rootDir, absPath).split("\\").join("/");
    const src = readFileSync(absPath, "utf8");
    const bytes = statSync(absPath).size;
    const { loc, code_loc } = countLoc(src);
    const tokens_o200k = encode(src).length;

    if (rel.startsWith("evals/token-tasks/")) {
      const fm: FileMetric = {
        path: rel,
        bucket: "evals/token-tasks/",
        loc,
        code_loc,
        bytes,
        tokens_o200k,
      };
      taskFiles.push(fm);
      addToAgg(taskTotals, fm);
      continue;
    }

    const bucket = classifyBucket(rel);
    if (!buckets[bucket]) buckets[bucket] = emptyAgg();
    const fm: FileMetric = { path: rel, bucket, loc, code_loc, bytes, tokens_o200k };
    corpusFiles.push(fm);
    addToAgg(buckets[bucket], fm);
    addToAgg(corpusTotals, fm);
  }

  const topFiles = [...corpusFiles]
    .sort((a, b) => b.tokens_o200k - a.tokens_o200k || a.path.localeCompare(b.path))
    .slice(0, Math.max(topN, 15));

  const git = gitInfo(rootDir);
  const elapsed_ms = Number((performance.now() - t0).toFixed(1));

  const report: TokenReport = {
    schema_version: 1,
    generated_at: new Date().toISOString(),
    git_commit: git.commit,
    git_branch: git.branch,
    git_dirty: git.dirty,
    tokenizer: "o200k_base (gpt-tokenizer)",
    elapsed_ms,
    corpus: {
      totals: corpusTotals,
      buckets,
      top_files: topFiles,
      files: corpusFiles,
    },
    canonical_tasks: {
      totals: taskTotals,
      tasks: taskFiles,
    },
  };

  if (outPath) {
    const absOut = resolve(outPath);
    mkdirSync(dirname(absOut), { recursive: true });
    writeFileSync(absOut, JSON.stringify(report, null, 2) + "\n", "utf8");
  }

  if (emitJson) {
    console.log(JSON.stringify(report, null, 2));
  } else if (!quiet) {
    printReport(report, topN);
  }

  if (!comparePath && failMaxPct !== null) {
    comparePath = DEFAULT_BASELINE_REL;
  }

  if (comparePath) {
    const absBase = existsSync(resolve(comparePath))
      ? resolve(comparePath)
      : resolve(rootDir, comparePath);
    if (!existsSync(absBase)) {
      console.error(`error: baseline file not found: ${absBase}`);
      process.exit(2);
    }
    const baseline = JSON.parse(readFileSync(absBase, "utf8")) as TokenReport;
    const summary = printComparison(baseline, report, comparePath);
    if (failMaxPct !== null) {
      const verdict = checkRegressionGate(summary, failMaxPct);
      if (!verdict.passed) {
        console.error(`\n${verdict.message}`);
        process.exit(1);
      }
      console.log(`\n${verdict.message}`);
    }
  }
}

if (import.meta.main) {
  await main();
}
