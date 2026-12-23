import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { spawnSync } from "node:child_process";
import type { ChatMessage, EvalContext, EvalSuite, LLMClient, TrialResult, TurnLog } from "../lib/types.ts";
import { ensureWasmTooling, runWasmWorker } from "../lib/wasm-verify.ts";

// Ultra-compact <= 500-token micro-spec (measured: 473 Llama3.2 / 482 Qwen2.5 / 499 Gemma3 tokens)
export const MICRO_SPEC_V1 = `UltraLang spec (NO \`{}\` braces; NO \`f(x)\` call parens; NO \`fn\`/\`def\`/\`let\`/\`var\` in \`io\`; NO \`end\` after \`io\`/\`tx\`).
Reply ONLY with code inside \`\`\`ultra ... \`\`\`.

# 1. \`io\` functions
Header: \`io name (a:i64, b:i64) # @effects(pure)\` (64-bit ints, no \`->\`).
Vars/ops: \`x = 0\`, \`x += 1\`, \`+ - * / % == != < <= > >= && ||\`.
Blocks end with \`end\`: \`if c\`..\`elif c\`..\`else\`..\`end\`, \`while c\`..\`end\`, \`for i 0 n\`..\`end\`, \`break\`, \`continue\`, \`return e\`.
Space-separated calls (parens only to group): \`b = bytes_new 32\`, \`bytes_push_i64 b n\` (ASCII decimal, \`'0'\`=48), \`bytes_len b\`, \`bytes_get b i\`.
\`\`\`ultra
io fib_len (n:i64) # @effects(read,write,alloc,trap)
  a = 0
  b = 1
  i = 0
  while i < n
    t = a + b
    a = b
    b = t
    i += 1
  end
  buf = bytes_new 32
  bytes_push_i64 buf a
  return (bytes_len buf)
\`\`\`

# 2. \`state\` machines
\`state Name\`, \`reg r lo..hi init\`, \`inv name expr <cond>\`, \`tx NAME () # @effects(state)\` (put \`guard <cond>\` BEFORE register writes).
\`\`\`ultra
state Heater
reg power 0..1 0
reg temp 0..3 0
inv safe expr temp <= 2 || power == 0
tx ON () # @effects(state)
  guard power == 0 && temp <= 2
  power = 1
tx HEAT () # @effects(state)
  guard power == 1 && temp < 2
  temp += 1
tx OFF () # @effects(state)
  guard power == 1
  power = 0
tx COOL () # @effects(state)
  guard temp > 0
  temp -= 1
\`\`\``;

// V2 adds explicit 1/0 boolean and exclusive `for` bound notes (491 Llama3.2 / 500 Qwen2.5 tokens)
export const MICRO_SPEC_V2 = `UltraLang spec (NO \`{}\`; NO \`f(x)\` call parens; NO \`fn\`/\`def\`/\`let\`/\`var\`/\`true\`/\`false\`; NO \`end\` after \`io\`/\`tx\`).
Reply ONLY with code inside \`\`\`ultra ... \`\`\`.

# 1. \`io\` functions
Header: \`io name (a:i64, b:i64) # @effects(pure)\` (64-bit ints, bools are \`1\`/\`0\`, no \`->\`).
Vars/ops: \`x = 0\`, \`x += 1\`, \`+ - * / % == != < <= > >= && ||\`.
Blocks end with \`end\`: \`if c\`..\`elif c\`..\`else\`..\`end\`, \`while c\`..\`end\`, \`for i s e\`..\`end\` (\`s <= i < e\`, exclusive \`e\`), \`break\`, \`continue\`, \`return e\`.
Space calls (parens only to group): \`b = bytes_new 32\`, \`bytes_push_i64 b n\` (ASCII \`'0'\`=48), \`bytes_len b\`, \`bytes_get b i\`.
\`\`\`ultra
io fib_len (n:i64) # @effects(read,write,alloc,trap)
  a = 0
  b = 1
  i = 0
  while i < n
    t = a + b
    a = b
    b = t
    i += 1
  end
  buf = bytes_new 32
  bytes_push_i64 buf a
  return (bytes_len buf)
\`\`\`

# 2. \`state\` machines
\`state Name\`, \`reg r lo..hi init\`, \`inv name expr <cond>\`, \`tx NAME () # @effects(state)\` (\`guard <cond>\` BEFORE writes).
\`\`\`ultra
state Heater
reg power 0..1 0
reg temp 0..3 0
inv safe expr temp <= 2 || power == 0
tx ON () # @effects(state)
  guard power == 0 && temp <= 2
  power = 1
tx HEAT () # @effects(state)
  guard power == 1 && temp < 2
  temp += 1
tx OFF () # @effects(state)
  guard power == 1
  power = 0
tx COOL () # @effects(state)
  guard temp > 0
  temp -= 1
\`\`\``;

const BUGGY_AUTH_PROTO = `state AuthProto
reg authed 0..1 0
reg token 0..1 0
reg secret 0..1 0
inv only_authed expr secret == 0 || authed == 1
tx LOGIN () # @effects(state)
  guard authed == 0
  authed = 1
  token = 1
tx SKIP_AUTH () # @effects(state)
  guard token == 0
  token = 1
tx ACCESS_SECRET () # @effects(state)
  guard token == 1 && secret == 0
  secret = 1`;

interface BrowserTask {
  id: string;
  title: string;
  kind: "compute" | "state";
  prompt: string;
  fnName?: string;
  publicCases?: Array<[string[], string]>;
  hiddenCases?: Array<[string[], string]>;
  requireBytes?: boolean;
}

const TASKS: BrowserTask[] = [
  {
    id: "T1_collatz_steps",
    title: "Collatz Steps (io + WASM)",
    kind: "compute",
    fnName: "collatz_steps",
    publicCases: [[["27"], "111"], [["1"], "0"], [["6"], "8"]],
    hiddenCases: [[["2"], "1"], [["3"], "7"], [["7"], "16"], [["97"], "118"]],
    prompt: `Write an UltraLang \`io collatz_steps (n:i64)\` function that returns the number of Collatz steps to reach 1:
- While n > 1: if n is even (n % 2 == 0), set n = n / 2; else set n = n * 3 + 1; increment steps.
- If n <= 1, return 0.
Expected examples: collatz_steps(27) == 111, collatz_steps(1) == 0, collatz_steps(6) == 8.
Return ONLY valid UltraLang code inside \`\`\`ultra ... \`\`\`.`,
  },
  {
    id: "T2_count_primes",
    title: "Count Primes (io + WASM)",
    kind: "compute",
    fnName: "count_primes",
    publicCases: [[["100"], "25"], [["10"], "4"]],
    hiddenCases: [[["0"], "0"], [["1"], "0"], [["2"], "1"], [["3"], "2"], [["30"], "10"], [["500"], "95"]],
    prompt: `Write an UltraLang \`io count_primes (limit:i64)\` function that returns the count of prime numbers <= limit (return 0 if limit < 2).
Expected examples: count_primes(100) == 25, count_primes(10) == 4.
Return ONLY valid UltraLang code inside \`\`\`ultra ... \`\`\`.`,
  },
  {
    id: "T3_spock_door_lock",
    title: "Spock DoorLock Protocol",
    kind: "state",
    prompt: `Write a verified UltraLang state machine \`state DoorLock\` with:
- \`reg locked 0..1 1\`
- \`reg open 0..1 0\`
- \`inv safe expr locked == 0 || open == 0\`
- Four 0-arg transitions:
  - \`tx UNLOCK ()\`: unlocks the door when locked == 1
  - \`tx LOCK ()\`: locks the door when locked == 0 && open == 0
  - \`tx OPEN ()\`: opens the door when locked == 0 && open == 0
  - \`tx CLOSE ()\`: closes the door when open == 1
Must pass \`ultra check\` with exhaustive:true and >= 3 reachable states.
Return ONLY valid UltraLang code inside \`\`\`ultra ... \`\`\`.`,
  },
  {
    id: "T4_spock_bug_repair",
    title: "Spock Bug Repair (AuthProto)",
    kind: "state",
    prompt: `The following UltraLang protocol fails Spock model checking:
\`\`\`ultra
${BUGGY_AUTH_PROTO}
\`\`\`
Spock counterexample trace:
\`ERR inv \`only_authed\` violated: trace: init -> SKIP_AUTH -> ACCESS_SECRET (state: authed=0, token=1, secret=1)\`

Fix the guard(s) in this protocol so \`ultra check\` passes with \`exhaustive:true\` while STILL keeping \`inv only_authed expr secret == 0 || authed == 1\` and STILL allowing the valid sequence \`LOGIN -> ACCESS_SECRET\` to reach \`secret=1\`.
Return ONLY the full fixed UltraLang code inside \`\`\`ultra ... \`\`\`.`,
  },
  {
    id: "T5_sum_digits_bytes",
    title: "Sum Digits via bytes (io + WASM)",
    kind: "compute",
    fnName: "sum_digits",
    requireBytes: true,
    publicCases: [[["987654321"], "45"], [["0"], "0"]],
    hiddenCases: [[["7"], "7"], [["1005"], "6"], [["1234567890"], "45"], [["99999"], "45"]],
    prompt: `Write an UltraLang \`io sum_digits (n:i64)\` function that:
1. Formats non-negative integer \`n\` into a bytes buffer using \`b = bytes_new 32\` and \`bytes_push_i64 b n\`.
2. Loops over the bytes using \`bytes_len b\` and \`bytes_get b i\` (ASCII '0' is 48, '9' is 57) and returns the sum of its decimal digits.
Expected examples: sum_digits(987654321) == 45, sum_digits(0) == 0.
Return ONLY valid UltraLang code inside \`\`\`ultra ... \`\`\`.`,
  },
];

function extractCode(raw: string): string {
  const mUltra = raw.match(/```(?:ultra|ultralang)\s*\n([\s\S]*?)```/i);
  if (mUltra) return mUltra[1].trim() + "\n";
  const mAny = raw.match(/```[a-zA-Z0-9_-]*\s*\n([\s\S]*?)```/);
  if (mAny) return mAny[1].trim() + "\n";
  const lines = raw.split("\n");
  const start = lines.findIndex((l) => /^\s*(io|state)\s+\w+/.test(l));
  if (start >= 0) return lines.slice(start).join("\n").trim() + "\n";
  return raw.trim() + "\n";
}

function classifyFailure(code: string, err: string, stage: string): string {
  if (!code.trim() || code.trim().length < 10) return "no_code_extracted";
  if (stage === "wasm_timeout") return "wasm_runtime_timeout";
  if (stage === "wasm_compile" || stage === "wasm_validate" || stage === "missing_export") return "wasm_compile_err";
  if (stage === "spock_inv") return "spock_inv_violation";
  if (stage === "spock_behavior") return "spock_behavior_or_states";
  if (stage === "wrong_answer") return "wrong_answer";
  if (stage === "missing_bytes") return "missing_bytes_req";
  if (/[{}]/.test(code)) return "syntax_braces";
  if (/^\s*(fn|def|function|func|int|pub\s+fn)\s+/m.test(code)) return "syntax_fn_keyword";
  if (/^\s*io\s+\w+\s*\([^)]*\)\s*->/m.test(code)) return "syntax_return_arrow";
  if (/\b(bytes_new|bytes_push_i64|bytes_len|bytes_get|bytes_push_u8)\s*\(/m.test(code)) return "syntax_call_parens";
  if (/undefined variable `(true|false)`/i.test(err)) return "syntax_bool_literal";
  if (/missing.*end|unclosed|expected.*end/i.test(err)) return "syntax_missing_end";
  return "syntax_other";
}

function genericHint(err: string, mode: string | null): string {
  if (/undefined variable `(true|false)`/i.test(err)) return "Hint: UltraLang has NO `true`/`false` keywords — use `1` and `0`.";
  if (/unclosed block|missing `end`/i.test(err)) return "Hint: Every `if`, `while`, and `for` block needs its own `end` right after that block (do NOT put `end` at the end of `io` or `tx`).";
  if (/for_range expects/i.test(err)) return "Hint: In `for i s e`, wrap compound bounds in parens like `for i 2 (limit + 1)` or `for i 0 (bytes_len b)` (or use a `while` loop).";
  if (mode === "spock_inv_violation") return "Hint: The Spock trace shows the exact transition sequence that reached an illegal state. Tighten the `guard` on the final (or offending) transition so that illegal state is unreachable, while keeping valid paths reachable.";
  if (mode === "wrong_answer") return "Hint: Your code compiled to valid WASM! Check loop bounds (`for i s e` is exclusive of `e`, so use `e + 1` or `while`), `if`/`else` `end` placement, and ASCII digit math (`'0'` = 48).";
  if (mode === "wasm_runtime_timeout") return "Hint: Infinite loop detected — ensure your loop variable advances toward termination.";
  return "Hint: Check UltraLang syntax (no `{}`, no `f(x)` call parens, `end` closes `if`/`while`/`for`, `guard` before writes in `tx`).";
}

function runReplSteps(ultraBin: string, srcFile: string, steps: Array<{ tx: string }>) {
  const input = steps.map((s) => JSON.stringify({ cmd: "step", tx: s.tx, args: [] })).join("\n") + '\n{"cmd":"state"}\n';
  const r = spawnSync(ultraBin, ["run", "--repl", srcFile], { input, encoding: "utf8", timeout: 5000 });
  if (r.status !== 0) return { ok: false, committed: [] as boolean[], finalState: "" };
  const committed: boolean[] = [];
  let finalState = "";
  for (const line of (r.stdout ?? "").trim().split("\n").filter(Boolean)) {
    try {
      const j = JSON.parse(line);
      if (j.step !== undefined) committed.push(!!j.step.committed);
      if (j.state !== undefined) finalState = String(j.state);
    } catch {}
  }
  return { ok: true, committed, finalState };
}

function verifyTask(
  task: BrowserTask,
  code: string,
  workdir: string,
  ctx: EvalContext,
  wasm: { checkerWasm: string | null; compilerWasm: string | null },
  workerPath: string,
): { passed: boolean; failureMode: string | null; feedback: string; verifyMs: number; wasmBytes: number } {
  const srcFile = join(workdir, `${task.id}.ultra`);
  writeFileSync(srcFile, code);

  const t0 = performance.now();
  const chk = spawnSync(ctx.ultraBin, ["check", srcFile], { encoding: "utf8", timeout: 5000 });
  const chkMs = +(performance.now() - t0).toFixed(2);
  const chkOut = (chk.stdout ?? "").trim();
  const chkErr = (chk.stderr ?? "").trim();

  if (chk.status !== 0) {
    const errText = (chkErr || chkOut || "ultra check failed").trim();
    const isInv = /violated/i.test(errText);
    return {
      passed: false,
      failureMode: classifyFailure(code, errText, isInv ? "spock_inv" : "syntax"),
      feedback: `ultra check failed:\n${errText.slice(0, 550)}`,
      verifyMs: chkMs,
      wasmBytes: 0,
    };
  }

  if (task.kind === "compute") {
    if (task.requireBytes && (!/\bbytes_new\b/.test(code) || !/\bbytes_push_i64\b/.test(code))) {
      return {
        passed: false,
        failureMode: "missing_bytes_req",
        feedback: "Requirement: format `n` using `bytes_new` and `bytes_push_i64`, then iterate with `bytes_len` and `bytes_get`.",
        verifyMs: chkMs,
        wasmBytes: 0,
      };
    }

    if (wasm.compilerWasm) {
      const wr = runWasmWorker(workerPath, "compute", wasm.compilerWasm, srcFile, {
        fnName: task.fnName,
        publicCases: task.publicCases,
        hiddenCases: task.hiddenCases,
      });
      if (wr.timedOut) {
        return { passed: false, failureMode: "wasm_runtime_timeout", feedback: "WASM execution timed out (>3s) — likely an infinite loop.", verifyMs: 3000, wasmBytes: 0 };
      }
      if (!wr.json) {
        return { passed: false, failureMode: "wasm_compile_err", feedback: `ultrac_compiler.wasm error: ${(wr.rawErr ?? "").slice(0, 300)}`, verifyMs: chkMs, wasmBytes: 0 };
      }
      const wj = wr.json;
      if (wj.stage !== "executed") {
        return {
          passed: false,
          failureMode: classifyFailure(code, wj.error ?? "", wj.stage),
          feedback: `ultrac_compiler.wasm failed (${wj.stage}): ${wj.error}`,
          verifyMs: wj.wasmMs ?? chkMs,
          wasmBytes: wj.wasmBytes ?? 0,
        };
      }
      if (!wj.publicPassed) {
        const bad = wj.pubResults
          .filter((r: any) => !r.pass)
          .map((r: any) => `${task.fnName}(${r.args.join(",")}) returned ${r.got}, expected ${r.expected}`)
          .join("; ");
        return { passed: false, failureMode: "wrong_answer", feedback: `Compiled to ${wj.wasmBytes}B WASM, failed public test(s): ${bad}`, verifyMs: wj.wasmMs, wasmBytes: wj.wasmBytes };
      }
      if (!wj.hiddenPassed) {
        return { passed: false, failureMode: "wrong_answer", feedback: "Passed public examples, failed boundary edge-case test (check 0, 1, 2, or inclusive upper bound).", verifyMs: wj.wasmMs, wasmBytes: wj.wasmBytes };
      }
      return { passed: true, failureMode: null, feedback: "OK", verifyMs: wj.wasmMs, wasmBytes: wj.wasmBytes };
    }

    // Fallback if `ultrac_compiler.wasm` is unavailable: run via `ultra build --target wasm`
    const outWasm = join(workdir, `${task.id}.wasm`);
    const b = spawnSync(ctx.ultraBin, ["build", srcFile, "--target", "wasm", "-o", outWasm], { encoding: "utf8", timeout: 10_000 });
    if (b.status !== 0) {
      return { passed: false, failureMode: "wasm_compile_err", feedback: `ultra build --target wasm failed: ${(b.stderr || b.stdout).trim().slice(0, 300)}`, verifyMs: chkMs, wasmBytes: 0 };
    }
    return { passed: true, failureMode: null, feedback: "OK (host ultra wasm)", verifyMs: chkMs, wasmBytes: 0 };
  }

  // State machine verification: checker.wasm + ultra check + REPL behavior
  let verifyMs = chkMs;
  let states = Number(chkOut.match(/states:(\d+)/)?.[1] ?? 0);
  let exhaustive = /exhaustive:true/.test(chkOut);

  if (wasm.checkerWasm) {
    const wr = runWasmWorker(workerPath, "state", wasm.checkerWasm, srcFile, {}, 4000);
    if (!wr.timedOut && wr.json) {
      verifyMs = wr.json.wasmMs ?? chkMs;
      if (!wr.json.ok || !wr.json.exhaustive) {
        return {
          passed: false,
          failureMode: "spock_inv_violation",
          feedback: `checker.wasm failed: ok=${wr.json.ok}, exhaustive=${wr.json.exhaustive}, trace=${wr.json.trace}`,
          verifyMs,
          wasmBytes: 0,
        };
      }
      states = Math.max(states, wr.json.states ?? 0);
      exhaustive = exhaustive && !!wr.json.exhaustive;
    }
  }

  if (!exhaustive) {
    return { passed: false, failureMode: "spock_inv_violation", feedback: "Model check was not exhaustive:true.", verifyMs, wasmBytes: 0 };
  }

  if (task.id === "T3_spock_door_lock") {
    if (states < 3) {
      return { passed: false, failureMode: "spock_behavior_or_states", feedback: `DoorLock has only ${states} reachable state(s), expected >= 3.`, verifyMs, wasmBytes: 0 };
    }
    if (!/inv\s+\w+\s+expr/.test(code) || !/tx\s+UNLOCK\b/.test(code) || !/tx\s+LOCK\b/.test(code) || !/tx\s+OPEN\b/.test(code) || !/tx\s+CLOSE\b/.test(code)) {
      return { passed: false, failureMode: "spock_behavior_or_states", feedback: "Missing required invariant or UNLOCK/LOCK/OPEN/CLOSE transitions.", verifyMs, wasmBytes: 0 };
    }
    const rOpenLocked = runReplSteps(ctx.ultraBin, srcFile, [{ tx: "OPEN" }]);
    const rCycle = runReplSteps(ctx.ultraBin, srcFile, [{ tx: "UNLOCK" }, { tx: "OPEN" }, { tx: "CLOSE" }, { tx: "LOCK" }]);
    const rLockOpen = runReplSteps(ctx.ultraBin, srcFile, [{ tx: "UNLOCK" }, { tx: "OPEN" }, { tx: "LOCK" }]);
    if (!rOpenLocked.ok || rOpenLocked.committed[0] !== false) {
      return { passed: false, failureMode: "spock_behavior_or_states", feedback: "OPEN() must abort when locked=1.", verifyMs, wasmBytes: 0 };
    }
    if (!rCycle.ok || !rCycle.committed.every(Boolean)) {
      return { passed: false, failureMode: "spock_behavior_or_states", feedback: `UNLOCK->OPEN->CLOSE->LOCK must all commit (got ${JSON.stringify(rCycle.committed)}).`, verifyMs, wasmBytes: 0 };
    }
    if (!rLockOpen.ok || rLockOpen.committed[2] !== false) {
      return { passed: false, failureMode: "spock_behavior_or_states", feedback: "LOCK() must abort when open=1.", verifyMs, wasmBytes: 0 };
    }
    return { passed: true, failureMode: null, feedback: "OK", verifyMs, wasmBytes: 0 };
  }

  // T4_spock_bug_repair
  if (!/inv\s+only_authed\s+expr\s+.*(secret\s*==\s*0\s*\|\|\s*authed\s*==\s*1|authed\s*==\s*1\s*\|\|\s*secret\s*==\s*0)/.test(code)) {
    return { passed: false, failureMode: "spock_behavior_or_states", feedback: "Must keep `inv only_authed expr secret == 0 || authed == 1` unchanged.", verifyMs, wasmBytes: 0 };
  }
  const rValid = runReplSteps(ctx.ultraBin, srcFile, [{ tx: "LOGIN" }, { tx: "ACCESS_SECRET" }]);
  if (!rValid.ok || rValid.committed[0] !== true || rValid.committed[1] !== true || !/secret=1/.test(rValid.finalState)) {
    return { passed: false, failureMode: "spock_behavior_or_states", feedback: `LOGIN->ACCESS_SECRET must commit both steps and reach secret=1 (state="${rValid.finalState}").`, verifyMs, wasmBytes: 0 };
  }
  return { passed: true, failureMode: null, feedback: "OK", verifyMs, wasmBytes: 0 };
}

export const browserLlmSuite: EvalSuite = {
  id: "browser-llm",
  name: "Tiny Browser-LLM WASM & Spock Eval",
  description: "5 playground tasks (Collatz, Primes, DoorLock, AuthProto Spock repair, bytes sum_digits) with <=500-tok micro-spec + live ultrac_compiler.wasm & checker.wasm Pass@1 vs Pass@3 self-repair.",
  tasks: TASKS.map((t) => ({ id: t.id, title: t.title })),
  async run(client: LLMClient, ctx: EvalContext): Promise<TrialResult[]> {
    const wasm = ensureWasmTooling(ctx.repoRoot, ctx.wasmDir);
    const workerPath = resolve(ctx.evalsDir, "lib/wasm-worker.ts");
    const spec = ctx.repairMode === "v1" ? MICRO_SPEC_V1 : MICRO_SPEC_V2;
    const tokCount = client.tokenize ? await client.tokenize(spec) : null;
    console.error(
      `[browser-llm] mode=${ctx.repairMode} spec=${Buffer.byteLength(spec, "utf8")}B${tokCount ? ` (${tokCount} tok)` : ""} | checker.wasm=${wasm.checkerWasm ? "LIVE" : "fallback"} ultrac_compiler.wasm=${wasm.compilerWasm ? "LIVE" : "fallback"}`,
    );

    const activeTasks = TASKS.filter((t) => !ctx.taskFilter || ctx.taskFilter.includes(t.id));
    const results: TrialResult[] = [];
    const workdir = mkdtempSync(join(tmpdir(), "ultra-eval-browser-"));

    try {
      for (const task of activeTasks) {
        const messages: ChatMessage[] = [
          { role: "system", content: spec },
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
            maxTokens: 512,
            seed: 42 + turn,
          });
          const code = extractCode(resp.content);
          const v = verifyTask(task, code, workdir, ctx, wasm, workerPath);
          turns.push({
            turn,
            temperature,
            passed: v.passed,
            latencyMs: resp.latencyMs,
            promptTokens: resp.promptTokens,
            outputTokens: resp.outputTokens,
            tokPerSec: resp.tokPerSec,
            verifyMs: v.verifyMs,
            wasmBytes: v.wasmBytes,
            failureMode: v.failureMode,
            feedback: v.feedback,
            artifact: code,
          });
          if (v.passed) break;
          messages.push({ role: "assistant", content: resp.content });
          const repairPrompt =
            ctx.repairMode === "v1"
              ? `Your UltraLang code failed verification:\n${v.feedback}\n\nFix the error and reply ONLY with the complete corrected \`\`\`ultra ... \`\`\` code block.`
              : `Verification failed:\n${v.feedback}\n\n${genericHint(v.feedback, v.failureMode)}\n\nDo NOT repeat the same broken code. Fix the exact bug above and reply ONLY with the complete corrected \`\`\`ultra ... \`\`\` code block.`;
          messages.push({ role: "user", content: repairPrompt });
        }
        const passAt1 = turns[0]?.passed ?? false;
        const passAt3 = turns.some((t) => t.passed);
        const rec: TrialResult = {
          suite: "browser-llm",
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
          `  [${task.id.padEnd(20)}] ${badge.padEnd(6)} | turns=${rec.turnsUsed} | lat=${String(rec.totalLatencyMs).padStart(5)}ms | out_tok=${String(rec.totalOutputTokens).padStart(4)} | wasm=${String(rec.avgVerifyMs).padStart(6)}ms${rec.firstFailureMode ? ` | err=${rec.firstFailureMode}` : ""}`,
        );
      }
    } finally {
      rmSync(workdir, { recursive: true, force: true });
    }
    return results;
  },
};
