import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { spawnSync } from "node:child_process";
import type { ChatMessage, EvalContext, EvalSuite, LLMClient, TrialResult, TurnLog } from "../lib/types.ts";

export const MODULES_SPEC = `UltraLang Hierarchical Module Spec (zero-ceremony modules):
- Library directory entry point: \`lib.ultra\` (\`ultra check mylib/\` and \`ultra test mylib/\` work with NO \`main.ultra\`).
- Executable directory entry point: \`main.ultra\` with \`fn main () effects(read,write,alloc,io,trap)\`.
- Every function uses \`fn name (params) effects(...)\` — NO \`io\` keyword! Pure arithmetic uses \`effects(pure)\`; reading a \`const\` array uses \`effects(read,trap)\`; \`bytes_*\` + \`io_write\` + \`exit\` uses \`effects(read,write,alloc,io,trap)\`.
- Imports:
  - \`use ./sub\` or \`use ../shared\` (relative path from importing file)
  - \`use ./mylib as ml\` or \`use std/math as m\` (aliased import: call \`ml.fn_name x\`, \`m.abs_i64 x\`)
  - Diamond imports (two modules importing the same shared module) deduplicate automatically.
- 0-token file-private visibility: ANY symbol starting with \`_\` (\`const _K = [7]\`, \`fn _f (x) effects(pure)\`, \`struct _Box\`) is file-private and mangled per file — two files can define identical \`_FACTOR\` / \`_scale\` names with different values without colliding, and external callers (\`a._scale\`) are rejected at compile time.
- Optional explicit \`export sym1\` lines restrict a file's public API exclusively to listed symbols (non-listed symbols become private to external callers, while inline \`test\` blocks in the same file can still call them).
- Syntax rules: NO \`{}\` braces; NO \`f(x)\` call parens (space-separated calls; parens only to group nested expressions like \`(run_a x) + (run_b x)\`); \`const C = [10]\` read via \`const_get C 0\`; \`test name\` blocks end with \`end\` (do NOT put \`end\` at the end of \`fn\`); \`assert_eq a b\`; \`bytes_new 32\`, \`bytes_push_i64 out v\`, \`bytes_push_u8 out '\\n'\`, \`io_write 1 (bytes_ptr out) (bytes_len out)\`, \`exit 0\`.

Output format: Return EACH file in its own fenced block with \`path=<relative/path.ultra>\`:
\`\`\`ultra path=pkg/alpha.ultra
...
\`\`\`
Reply ONLY with those fenced file blocks.`;

interface ModuleTask {
  id: string;
  title: string;
  requiredFiles: string[];
  prompt: string;
  grade(rootDir: string, files: Map<string, string>, ultraBin: string, repoRoot: string): { passed: boolean; failureMode: string | null; feedback: string; verifyMs: number };
}

function runUltra(ultraBin: string, args: string[], cwd: string, repoRoot: string) {
  const env = { ...process.env, ULTRA_LIB_PATH: process.env.ULTRA_LIB_PATH ?? join(repoRoot, "lib") };
  return spawnSync(ultraBin, args, { cwd, env, encoding: "utf8", timeout: 15_000 });
}

const TASKS: ModuleTask[] = [
  {
    id: "M1_lib_private_alias_4file",
    title: "4-file lib.ultra + _private collision-freedom + as alias",
    requiredFiles: ["pkg/alpha.ultra", "pkg/beta.ultra", "pkg/lib.ultra", "app/main.ultra"],
    prompt: `Build a 4-file hierarchical UltraLang project:
1. \`pkg/alpha.ultra\`:
   - File-private \`const _FACTOR = [3]\` and file-private \`fn _scale (x) effects(read,trap)\` returning \`x * (const_get _FACTOR 0)\`.
   - Public \`fn alpha_val (x) effects(read,trap)\` returning \`(_scale x) + 10\`.
2. \`pkg/beta.ultra\`:
   - Identical file-private names \`const _FACTOR = [7]\` and \`fn _scale (x) effects(read,trap)\` returning \`x * (const_get _FACTOR 0)\` (must NOT collide with \`pkg/alpha.ultra\`!).
   - Public \`fn beta_val (x) effects(read,trap)\` returning \`(_scale x) + 100\`.
3. \`pkg/lib.ultra\`:
   - Imports \`use ./alpha\` and \`use ./beta\`.
   - Defines \`fn total (x) effects(read,trap)\` returning \`(alpha_val x) + (beta_val x)\`.
   - Includes an inline \`test pkg_smoke\` asserting \`assert_eq (alpha_val 5) 25\`, \`assert_eq (beta_val 5) 135\`, and \`assert_eq (total 5) 160\`.
4. \`app/main.ultra\`:
   - Imports \`use ../pkg as p\`.
   - \`fn main () effects(read,write,alloc,io,trap)\` computes \`res = p.total 5\`, prints \`160\` followed by \`'\\n'\` to fd 1 using \`bytes_new\` + \`bytes_push_i64\` + \`bytes_push_u8\` + \`io_write 1\`, and calls \`exit 0\`.

Return ONLY the 4 fenced blocks with \`path=...\`.`,
    grade(rootDir, files, ultraBin, repoRoot) {
      const t0 = performance.now();
      for (const req of this.requiredFiles) {
        if (!files.has(req)) {
          return { passed: false, failureMode: "missing_file", feedback: `Missing required file \`${req}\`. Got: ${[...files.keys()].join(", ")}`, verifyMs: +(performance.now() - t0).toFixed(2) };
        }
      }
      // Ensure both alpha and beta actually define _FACTOR and _scale
      const alphaSrc = files.get("pkg/alpha.ultra")!;
      const betaSrc = files.get("pkg/beta.ultra")!;
      const appSrc = files.get("app/main.ultra")!;
      if (!/\b_FACTOR\b/.test(alphaSrc) || !/\b_scale\b/.test(alphaSrc) || !/\b_FACTOR\b/.test(betaSrc) || !/\b_scale\b/.test(betaSrc)) {
        return { passed: false, failureMode: "missing_private_req", feedback: "Both pkg/alpha.ultra and pkg/beta.ultra must define file-private `_FACTOR` and `_scale`.", verifyMs: +(performance.now() - t0).toFixed(2) };
      }
      if (!/use\s+\.\.\/pkg\s+as\s+p\b/.test(appSrc) || !/\bp\.total\b/.test(appSrc)) {
        return { passed: false, failureMode: "missing_alias_req", feedback: "app/main.ultra must import `use ../pkg as p` and call `p.total`.", verifyMs: +(performance.now() - t0).toFixed(2) };
      }

      // 1. `ultra check pkg/`
      const cPkg = runUltra(ultraBin, ["check", join(rootDir, "pkg")], rootDir, repoRoot);
      if (cPkg.status !== 0) {
        return { passed: false, failureMode: "check_lib_failed", feedback: `ultra check pkg/ failed:\n${(cPkg.stderr || cPkg.stdout).trim().slice(0, 500)}`, verifyMs: +(performance.now() - t0).toFixed(2) };
      }
      // 2. `ultra test pkg/`
      const tPkg = runUltra(ultraBin, ["test", join(rootDir, "pkg")], rootDir, repoRoot);
      if (tPkg.status !== 0) {
        return { passed: false, failureMode: "test_lib_failed", feedback: `ultra test pkg/ failed:\n${(tPkg.stderr || tPkg.stdout).trim().slice(0, 500)}`, verifyMs: +(performance.now() - t0).toFixed(2) };
      }
      // 3. `ultra check app/` + `ultra run app/`
      const cApp = runUltra(ultraBin, ["check", join(rootDir, "app")], rootDir, repoRoot);
      if (cApp.status !== 0) {
        return { passed: false, failureMode: "check_app_failed", feedback: `ultra check app/ failed:\n${(cApp.stderr || cApp.stdout).trim().slice(0, 500)}`, verifyMs: +(performance.now() - t0).toFixed(2) };
      }
      const rApp = runUltra(ultraBin, ["run", join(rootDir, "app")], rootDir, repoRoot);
      const out = (rApp.stdout ?? "").trim();
      if (rApp.status !== 0 || out !== "160") {
        return { passed: false, failureMode: "wrong_output", feedback: `ultra run app/ expected stdout "160" (rc=0), got rc=${rApp.status}, stdout="${out}", stderr="${(rApp.stderr ?? "").trim().slice(0, 200)}"`, verifyMs: +(performance.now() - t0).toFixed(2) };
      }
      // 4. Negative privacy check: external caller accessing `a._scale` MUST be rejected
      const probePath = join(rootDir, "privacy_probe.ultra");
      writeFileSync(probePath, "use ./pkg/alpha as a\nfn main () effects(read,write,alloc,io,trap)\n  x = a._scale 5\n  exit 0\n");
      const neg = runUltra(ultraBin, ["check", probePath], rootDir, repoRoot);
      const negErr = `${neg.stdout}\n${neg.stderr}`;
      if (neg.status === 0 || !/(?:does not export `_scale`|cannot access private symbol:\s*_scale)/.test(negErr)) {
        return { passed: false, failureMode: "privacy_not_enforced", feedback: `Expected external access to a._scale to fail as private, got rc=${neg.status}: ${negErr.slice(0, 200)}`, verifyMs: +(performance.now() - t0).toFixed(2) };
      }
      return { passed: true, failureMode: null, feedback: "OK", verifyMs: +(performance.now() - t0).toFixed(2) };
    },
  },
  {
    id: "M2_export_whitelist_and_std_alias",
    title: "Explicit export whitelist + std/math alias",
    requiredFiles: ["calc/lib.ultra", "app/main.ultra"],
    prompt: `Build a 2-file UltraLang project using explicit \`export\` whitelisting and an aliased \`std/math\` import:
1. \`calc/lib.ultra\`:
   - Imports \`use std/math as m\`.
   - Declares \`export score\` (so ONLY \`score\` is exported!).
   - Defines an internal helper \`fn internal_bonus (x) effects(pure)\` returning \`(m.abs_i64 x) * 2\`.
   - Defines exported \`fn score (x) effects(pure)\` returning \`(internal_bonus x) + 1\`.
   - Includes an inline \`test calc_internal\` that tests BOTH \`assert_eq (internal_bonus -4) 8\` and \`assert_eq (score -4) 9\`.
2. \`app/main.ultra\`:
   - Imports \`use ../calc as c\`.
   - \`fn main () effects(read,write,alloc,io,trap)\` calls \`c.score -10\`, prints \`21\` + \`'\\n'\` to fd 1, and exits 0.

Return ONLY the 2 fenced blocks with \`path=...\`.`,
    grade(rootDir, files, ultraBin, repoRoot) {
      const t0 = performance.now();
      for (const req of this.requiredFiles) {
        if (!files.has(req)) {
          return { passed: false, failureMode: "missing_file", feedback: `Missing \`${req}\`.`, verifyMs: +(performance.now() - t0).toFixed(2) };
        }
      }
      const libSrc = files.get("calc/lib.ultra")!;
      if (!/use\s+std\/math\s+as\s+m\b/.test(libSrc) || !/^\s*export\s+score\b/m.test(libSrc)) {
        return { passed: false, failureMode: "missing_export_req", feedback: "calc/lib.ultra must use `use std/math as m` and `export score`.", verifyMs: +(performance.now() - t0).toFixed(2) };
      }
      const cLib = runUltra(ultraBin, ["check", join(rootDir, "calc")], rootDir, repoRoot);
      if (cLib.status !== 0) {
        return { passed: false, failureMode: "check_lib_failed", feedback: `ultra check calc/ failed:\n${(cLib.stderr || cLib.stdout).trim().slice(0, 500)}`, verifyMs: +(performance.now() - t0).toFixed(2) };
      }
      const tLib = runUltra(ultraBin, ["test", join(rootDir, "calc")], rootDir, repoRoot);
      if (tLib.status !== 0) {
        return { passed: false, failureMode: "test_lib_failed", feedback: `ultra test calc/ failed:\n${(tLib.stderr || tLib.stdout).trim().slice(0, 500)}`, verifyMs: +(performance.now() - t0).toFixed(2) };
      }
      const rApp = runUltra(ultraBin, ["run", join(rootDir, "app")], rootDir, repoRoot);
      const out = (rApp.stdout ?? "").trim();
      if (rApp.status !== 0 || out !== "21") {
        return { passed: false, failureMode: "wrong_output", feedback: `ultra run app/ expected "21", got rc=${rApp.status}, stdout="${out}", stderr="${(rApp.stderr ?? "").trim().slice(0, 200)}"`, verifyMs: +(performance.now() - t0).toFixed(2) };
      }
      // Negative export whitelist check
      const probePath = join(rootDir, "export_probe.ultra");
      writeFileSync(probePath, "use ./calc as c\nfn main () effects(read,write,alloc,io,trap)\n  x = c.internal_bonus 3\n  exit 0\n");
      const neg = runUltra(ultraBin, ["check", probePath], rootDir, repoRoot);
      const negErr = `${neg.stdout}\n${neg.stderr}`;
      if (neg.status === 0 || !/(?:does not export `internal_bonus`|symbol not exported:\s*internal_bonus)/.test(negErr)) {
        return { passed: false, failureMode: "export_whitelist_not_enforced", feedback: `Expected c.internal_bonus to be rejected, got rc=${neg.status}: ${negErr.slice(0, 200)}`, verifyMs: +(performance.now() - t0).toFixed(2) };
      }
      return { passed: true, failureMode: null, feedback: "OK", verifyMs: +(performance.now() - t0).toFixed(2) };
    },
  },
  {
    id: "M3_diamond_import_dedup_4file",
    title: "4-file diamond import deduplication + aliases",
    requiredFiles: ["shared/core.ultra", "left/lib.ultra", "right/lib.ultra", "app/main.ultra"],
    prompt: `Build a 4-file diamond-import UltraLang project:
1. \`shared/core.ultra\`: defines \`fn base_val (x) effects(pure)\` returning \`x + 1\`.
2. \`left/lib.ultra\`: imports \`use ../shared/core as c\`, defines \`fn left_fn (x) effects(pure)\` returning \`(c.base_val x) * 2\`.
3. \`right/lib.ultra\`: imports \`use ../shared/core as c\`, defines \`fn right_fn (x) effects(pure)\` returning \`(c.base_val x) * 3\`.
4. \`app/main.ultra\`: imports \`use ../left as l\` and \`use ../right as r\`, defines \`fn main () effects(read,write,alloc,io,trap)\` that computes \`res = (l.left_fn 9) + (r.right_fn 9)\` (= 20 + 30 = 50), prints \`50\` + \`'\\n'\` to fd 1, and exits 0.

Return ONLY the 4 fenced blocks with \`path=...\`.`,
    grade(rootDir, files, ultraBin, repoRoot) {
      const t0 = performance.now();
      for (const req of this.requiredFiles) {
        if (!files.has(req)) {
          return { passed: false, failureMode: "missing_file", feedback: `Missing \`${req}\`.`, verifyMs: +(performance.now() - t0).toFixed(2) };
        }
      }
      const cApp = runUltra(ultraBin, ["check", join(rootDir, "app")], rootDir, repoRoot);
      if (cApp.status !== 0) {
        return { passed: false, failureMode: "check_app_failed", feedback: `ultra check app/ failed:\n${(cApp.stderr || cApp.stdout).trim().slice(0, 500)}`, verifyMs: +(performance.now() - t0).toFixed(2) };
      }
      const rApp = runUltra(ultraBin, ["run", join(rootDir, "app")], rootDir, repoRoot);
      const out = (rApp.stdout ?? "").trim();
      if (rApp.status !== 0 || out !== "50") {
        return { passed: false, failureMode: "wrong_output", feedback: `ultra run app/ expected "50", got rc=${rApp.status}, stdout="${out}", stderr="${(rApp.stderr ?? "").trim().slice(0, 200)}"`, verifyMs: +(performance.now() - t0).toFixed(2) };
      }
      return { passed: true, failureMode: null, feedback: "OK", verifyMs: +(performance.now() - t0).toFixed(2) };
    },
  },
];

function extractFiles(raw: string): Map<string, string> {
  const files = new Map<string, string>();
  const re = /```(?:ultra|ultralang)?\s+(?:path=|file=)?([^\s`]+\.ultra)\s*\n([\s\S]*?)```/gi;
  let m: RegExpExecArray | null;
  while ((m = re.exec(raw)) !== null) {
    const rel = m[1].replace(/^\.\//, "").trim();
    files.set(rel, m[2].trim() + "\n");
  }
  return files;
}

export const modulesSuite: EvalSuite = {
  id: "modules",
  name: "Hierarchical Modules (`lib.ultra` + `_private` + `as alias`)",
  description: "3 multi-file tasks (4-file `_private` collision-freedom, `export` whitelist + `std/math as m`, 4-file diamond dedup) graded with `ultra check`, `ultra test`, `ultra run`, and negative privacy proofs.",
  tasks: TASKS.map((t) => ({ id: t.id, title: t.title })),
  async run(client: LLMClient, ctx: EvalContext): Promise<TrialResult[]> {
    const activeTasks = TASKS.filter((t) => !ctx.taskFilter || ctx.taskFilter.includes(t.id));
    const results: TrialResult[] = [];

    for (const task of activeTasks) {
      const messages: ChatMessage[] = [
        { role: "system", content: MODULES_SPEC },
        { role: "user", content: task.prompt },
      ];
      const turns: TurnLog[] = [];

      for (let turn = 1; turn <= ctx.maxTurns; turn++) {
        const temperature =
          ctx.repairMode === "v1"
            ? ctx.baseTemp
            : turn === 1
              ? ctx.baseTemp
              : turn === 2
                ? Math.max(0.35, ctx.baseTemp)
                : Math.max(0.5, ctx.baseTemp);
        const resp = await client.complete({
          messages,
          temperature,
          maxTokens: 1024,
          seed: 42 + turn,
        });

        const files = extractFiles(resp.content);
        const workdir = mkdtempSync(join(tmpdir(), `ultra-eval-mod-${task.id}-`));
        let v: { passed: boolean; failureMode: string | null; feedback: string; verifyMs: number };
        try {
          for (const [rel, body] of files) {
            const abs = resolve(workdir, rel);
            if (!abs.startsWith(workdir)) continue;
            mkdirSync(dirname(abs), { recursive: true });
            writeFileSync(abs, body);
          }
          v = task.grade(workdir, files, ctx.ultraBin, ctx.repoRoot);
        } finally {
          rmSync(workdir, { recursive: true, force: true });
        }

        turns.push({
          turn,
          temperature,
          passed: v.passed,
          latencyMs: resp.latencyMs,
          promptTokens: resp.promptTokens,
          outputTokens: resp.outputTokens,
          tokPerSec: resp.tokPerSec,
          verifyMs: v.verifyMs,
          failureMode: v.failureMode,
          feedback: v.feedback,
          artifact: resp.content,
        });
        if (v.passed) break;
        messages.push({ role: "assistant", content: resp.content });
        messages.push({
          role: "user",
          content: `Verification failed:\n${v.feedback}\n\nFix the issue and return ALL required files in \`\`\`ultra path=<rel/path.ultra> ... \`\`\` blocks.`,
        });
      }

      const passAt1 = turns[0]?.passed ?? false;
      const passAt3 = turns.some((t) => t.passed);
      const rec: TrialResult = {
        suite: "modules",
        model: client.model,
        backend: client.backend,
        taskId: task.id,
        taskTitle: task.title,
        passAt1,
        passAt3,
        turnsUsed: turns.length,
        totalLatencyMs: turns.reduce((a, b) => a + b.latencyMs, 0),
        turn1LatencyMs: turns[0]?.latencyMs ?? 0,
        totalOutputTokens: turns.reduce((a, b) => a + b.outputTokens, 0),
        totalPromptTokens: turns.reduce((a, b) => a + b.promptTokens, 0),
        avgVerifyMs: +(turns.reduce((a, b) => a + b.verifyMs, 0) / Math.max(1, turns.length)).toFixed(2),
        firstFailureMode: turns[0]?.failureMode ?? null,
        finalFailureMode: turns[turns.length - 1]?.failureMode ?? null,
        turns,
      };
      results.push(rec);
      const badge = rec.passAt1 ? "PASS@1" : rec.passAt3 ? `PASS@${rec.turnsUsed}` : `FAIL@${rec.turnsUsed}`;
      console.error(
        `  [${task.id.padEnd(32)}] ${badge.padEnd(6)} | turns=${rec.turnsUsed} | lat=${String(rec.totalLatencyMs).padStart(5)}ms | out_tok=${String(rec.totalOutputTokens).padStart(4)} | check=${String(rec.avgVerifyMs).padStart(6)}ms${rec.firstFailureMode ? ` | err=${rec.firstFailureMode}` : ""}`,
      );
    }

    return results;
  },
};
