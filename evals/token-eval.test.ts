import { describe, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import {
  checkRegressionGate,
  computeComparisonSummary,
  isLibOrCompilerSource,
  type FileMetric,
  type TokenReport,
} from "./token-eval";

function makeMetric(path: string, tokens: number): FileMetric {
  return { path, bucket: "test/", loc: 10, code_loc: 10, bytes: tokens * 4, tokens_o200k: tokens };
}

function makeReport(files: FileMetric[], tasks: FileMetric[]): TokenReport {
  const sum = (xs: FileMetric[]) =>
    xs.reduce(
      (a, f) => ({
        files: a.files + 1,
        loc: a.loc + f.loc,
        code_loc: a.code_loc + f.code_loc,
        bytes: a.bytes + f.bytes,
        tokens_o200k: a.tokens_o200k + f.tokens_o200k,
      }),
      { files: 0, loc: 0, code_loc: 0, bytes: 0, tokens_o200k: 0 }
    );
  return {
    schema_version: 1,
    generated_at: "2026-12-25T00:00:00Z",
    git_commit: "000000000000",
    git_branch: "test",
    git_dirty: false,
    tokenizer: "o200k_base (gpt-tokenizer)",
    elapsed_ms: 1,
    corpus: { totals: sum(files), buckets: {}, top_files: files, files },
    canonical_tasks: { totals: sum(tasks), tasks },
  };
}

describe("token-eval program-facing gate policy", () => {
  test("classifies lib/** and compiler source as non-gated, keeping all program-facing files gated", () => {
    expect(isLibOrCompilerSource("lib/std/str.ultra")).toBe(true);
    expect(isLibOrCompilerSource("lib/ui/facade.ultra")).toBe(true);
    expect(isLibOrCompilerSource("lib/compiler/arm64.ultra")).toBe(true);
    expect(isLibOrCompilerSource("examples/ultrac/main.ultra")).toBe(true);
    expect(isLibOrCompilerSource("examples/ultra/main.ultra")).toBe(true);
    expect(isLibOrCompilerSource("tools/ultraboot/main.ultra")).toBe(true);

    expect(isLibOrCompilerSource("examples/ui_todo/main.ultra")).toBe(false);
    expect(isLibOrCompilerSource("examples/ultrasort/main.ultra")).toBe(false);
    expect(isLibOrCompilerSource("bench/index/main.ultra")).toBe(false);
    expect(isLibOrCompilerSource("sites/ultra.leostera.dev/src/site_gen.ultra")).toBe(false);
    expect(isLibOrCompilerSource("tests/lang/utf8_test.ultra")).toBe(false);
  });

  test("synthetic lib/** and compiler growth passes while program-facing or task growth fails", () => {
    const base = makeReport(
      [
        makeMetric("lib/ui/facade.ultra", 1000),
        makeMetric("lib/compiler/arm64.ultra", 2000),
        makeMetric("examples/ultrac/main.ultra", 500),
        makeMetric("examples/ui_todo/main.ultra", 1000),
        makeMetric("bench/index/main.ultra", 1000),
      ],
      [makeMetric("evals/token-tasks/t1.ultra", 500)]
    );

    // 1. Massive lib/** & compiler growth (+100%) with 0% program-facing growth -> PASS
    const libGrowth = makeReport(
      [
        makeMetric("lib/ui/facade.ultra", 2500),
        makeMetric("lib/compiler/arm64.ultra", 4000),
        makeMetric("examples/ultrac/main.ultra", 1200),
        makeMetric("examples/ui_todo/main.ultra", 1000),
        makeMetric("bench/index/main.ultra", 1000),
      ],
      [makeMetric("evals/token-tasks/t1.ultra", 500)]
    );
    const libSum = computeComparisonSummary(base, libGrowth);
    expect(libSum.programSameFilesCount).toBe(2);
    expect(libSum.libCompilerSameFilesCount).toBe(3);
    expect(libSum.programSameFilesDeltaPct).toBe(0);
    expect(libSum.libTotalTokens).toBe(6500);
    expect(checkRegressionGate(libSum, 2).passed).toBe(true);

    // 2. Program-facing growth (+5%) even with shrinking lib/** -> FAIL
    const progGrowth = makeReport(
      [
        makeMetric("lib/ui/facade.ultra", 500),
        makeMetric("lib/compiler/arm64.ultra", 1000),
        makeMetric("examples/ultrac/main.ultra", 400),
        makeMetric("examples/ui_todo/main.ultra", 1100),
        makeMetric("bench/index/main.ultra", 1000),
      ],
      [makeMetric("evals/token-tasks/t1.ultra", 500)]
    );
    const progSum = computeComparisonSummary(base, progGrowth);
    expect(progSum.programSameFilesDeltaPct).toBe(5);
    expect(checkRegressionGate(progSum, 2).passed).toBe(false);

    // 3. Canonical task growth (+4%) -> FAIL
    const taskGrowth = makeReport(base.corpus.files, [
      makeMetric("evals/token-tasks/t1.ultra", 520),
    ]);
    const taskSum = computeComparisonSummary(base, taskGrowth);
    expect(taskSum.tasksDeltaPct).toBe(4);
    expect(checkRegressionGate(taskSum, 2).passed).toBe(false);
  });

  test("CLI --fail-on-regression passes on synthetic lib/** growth and fails on program-facing growth", () => {
    const dir = mkdtempSync(join(tmpdir(), "ultra-tok-eval-"));
    const scriptPath = resolve(import.meta.dir, "token-eval.ts");
    try {
      mkdirSync(join(dir, "lib/ui"), { recursive: true });
      mkdirSync(join(dir, "examples/app"), { recursive: true });
      mkdirSync(join(dir, "evals/token-tasks"), { recursive: true });

      const libFile = join(dir, "lib/ui/widget.ultra");
      const appFile = join(dir, "examples/app/main.ultra");
      const taskFile = join(dir, "evals/token-tasks/t1.ultra");
      const baseJson = join(dir, "baseline.json");

      const baseLib = "fn helper (x: i64) -> i64\n  return x + 1\nend\n";
      const baseApp = "fn main () -> i64\n  a = 1 + 2 + 3\n  return a\nend\n";
      const baseTask = "fn task () -> i64\n  return 42\nend\n";

      writeFileSync(libFile, baseLib);
      writeFileSync(appFile, baseApp);
      writeFileSync(taskFile, baseTask);

      // Record baseline
      const r0 = spawnSync("bun", [scriptPath, "--root", dir, "--quiet", "--out", baseJson], {
        encoding: "utf8",
      });
      expect(r0.status).toBe(0);

      // Grow lib/** by ~10x -> CLI gate must PASS
      writeFileSync(libFile, baseLib + "\n".repeat(1) + "fn extra_lib_fn (x: i64) -> i64\n  return x * 2\nend\n".repeat(12));
      const rLib = spawnSync(
        "bun",
        [scriptPath, "--root", dir, "--quiet", "--compare", baseJson, "--fail-on-regression", "2"],
        { encoding: "utf8" }
      );
      expect(rLib.status).toBe(0);
      expect(rLib.stdout).toContain("PASS: token regression check <= +2%");
      expect(rLib.stdout).toContain("program-same-files[1]: 0.00%");

      // Grow program-facing examples/app/main.ultra -> CLI gate must FAIL
      writeFileSync(appFile, baseApp + "fn bloat (x: i64) -> i64\n  return x + 99\nend\n".repeat(4));
      const rApp = spawnSync(
        "bun",
        [scriptPath, "--root", dir, "--quiet", "--compare", baseJson, "--fail-on-regression", "2"],
        { encoding: "utf8" }
      );
      expect(rApp.status).toBe(1);
      expect(rApp.stderr).toContain("FAIL: token regression exceeded +2%");
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
