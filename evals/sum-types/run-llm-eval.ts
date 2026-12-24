import { spawn } from "node:child_process";
import { writeFileSync } from "node:fs";
import { encode } from "gpt-tokenizer/encoding/o200k_base";
import { DESIGN_MICRO_SPECS, EVOLUTION_PROBE, TASKS, type Design } from "./tasks.ts";
import { verifyCandidate, type VerifyResult } from "./verifier.ts";

const ULTRAC = process.env.ULTRAC_BIN ?? "/private/tmp/sum-type-eval-bin/ultrac-s2";
const LIB = process.env.ULTRAC_LIB ?? "/Users/leostera/Developer/github.com/leostera/ultralang/sum-type-eval/lib";

const MODELS = [
  "claude-sonnet-5-6",
  "gemini-3-flash-preview",
  "@cf/deepseek-ai/deepseek-v4.1-flash-1214",
];

const MAX_FIX_ITERS = 2;
const CONCURRENCY = 10;

async function callPi(model: string, prompt: string): Promise<{ text: string; ms: number; error?: string }> {
  const t0 = performance.now();
  return new Promise((resolve) => {
    const child = spawn(
      "pi",
      [
        "-p",
        "--mode",
        "json",
        "--no-session",
        "--no-mcp",
        "--no-skills",
        "--no-context-files",
        "--no-tools",
        "--provider",
        "opencode-cf",
        "--model",
        model,
        "--thinking",
        "off",
      ],
      { stdio: ["pipe", "pipe", "pipe"] },
    );

    let stdout = "";
    let stderr = "";
    const timer = setTimeout(() => {
      child.kill("SIGKILL");
      resolve({ text: "", ms: performance.now() - t0, error: "timeout" });
    }, 90_000);

    child.stdout.on("data", (d) => (stdout += d.toString()));
    child.stderr.on("data", (d) => (stderr += d.toString()));
    child.on("close", (code) => {
      clearTimeout(timer);
      const ms = performance.now() - t0;
      if (code !== 0 && !stdout.trim()) {
        resolve({ text: "", ms, error: stderr.trim() || `exit ${code}` });
        return;
      }
      // Parse JSONL events from pi --mode json
      let finalText = "";
      for (const line of stdout.split("\n")) {
        const t = line.trim();
        if (!t) continue;
        try {
          const ev = JSON.parse(t);
          if (ev.type === "message_end" && ev.message?.role === "assistant") {
            const parts = (ev.message.content ?? [])
              .filter((c: any) => c.type === "text")
              .map((c: any) => c.text);
            if (parts.length > 0) finalText = parts.join("\n");
          }
        } catch {
          // ignore non-json lines
        }
      }
      resolve({ text: finalText, ms, error: finalText ? undefined : stderr.trim() || "empty response" });
    });

    child.stdin.write(prompt);
    child.stdin.end();
  });
}

function extractCode(raw: string): string {
  const fence = raw.match(/```(?:ultra|ultralang)?\s*\n([\s\S]*?)```/i);
  if (fence) return fence[1].trim();
  const anyFence = raw.match(/```\s*\n([\s\S]*?)```/);
  if (anyFence) return anyFence[1].trim();
  return raw.trim();
}

function classifyFailure(design: Design, res: VerifyResult, code: string): string {
  if (res.testOk) return "pass";
  const err = (res.error ?? "").toLowerCase();
  if (res.exhaustivenessError || /non-exhaustive|missing variant/.test(err)) return "missing_variant";
  if (res.arityError || /arity/.test(err)) return "payload_arity_mismatch";
  if (/effect contract/.test(err)) return "effect_annotation";
  if (/design a requires a `struct\(union\)`/.test(err)) return "missing_union_decl";
  if (/unknown field|unknown member|no field/.test(err)) return "wrong_field_or_union_access";
  if (/parse error|unexpected token|unterminated|expected/.test(err)) return "syntax_error";
  if (/type error|mismatch|unknown protocol|undefined|unknown /.test(err)) return "type_or_symbol_error";
  if (res.stage === "runtime-test") {
    if (res.staticDefects.some((d) => d.startsWith("MISSING_TAG_INIT"))) return "forgotten_tag_init";
    if (design === "A" && /sigsegv|signal|segfault|exit code (139|138|134)/i.test(err)) return "unsound_union_deref";
    return "runtime_logic_or_layout_bug";
  }
  return "other_compile_error";
}

interface TrialRecord {
  model: string;
  taskId: string;
  design: Design;
  firstTryCompile: boolean;
  firstTryPass: boolean;
  finalPass: boolean;
  attemptsUsed: number;
  fixIterations: number;
  firstTryFailureMode: string;
  finalFailureMode: string;
  firstTryError?: string;
  finalError?: string;
  staticDefects: string[];
  firstCodeTokens: number;
  finalCodeTokens: number;
  totalLatencyMs: number;
}

async function runSingleTrial(
  model: string,
  taskId: string,
  design: Design,
  basePrompt: string,
  testHarness: string,
): Promise<TrialRecord> {
  const fullPrompt = `${DESIGN_MICRO_SPECS[design]}\n\n---\nTask:\n${basePrompt}`;
  let curPrompt = fullPrompt;
  let totalMs = 0;
  let firstTryCompile = false;
  let firstTryPass = false;
  let firstTryFailureMode = "empty";
  let firstTryError: string | undefined;
  let firstCodeTokens = 0;
  let lastCode = "";
  let lastRes: VerifyResult | null = null;
  let attempts = 0;

  for (let attempt = 1; attempt <= 1 + MAX_FIX_ITERS; attempt++) {
    attempts = attempt;
    const resp = await callPi(model, curPrompt);
    totalMs += resp.ms;
    const code = extractCode(resp.text);
    lastCode = code;
    const tokCount = code ? encode(code).length : 0;
    if (attempt === 1) firstCodeTokens = tokCount;

    if (!code) {
      lastRes = {
        design,
        compileOk: false,
        testOk: false,
        stage: "frontend-check",
        error: resp.error ?? "empty model output",
        staticDefects: [],
      };
    } else {
      lastRes = verifyCandidate(design, code, testHarness, ULTRAC, LIB);
    }

    const mode = classifyFailure(design, lastRes, code);
    if (attempt === 1) {
      firstTryCompile = lastRes.compileOk;
      firstTryPass = lastRes.testOk;
      firstTryFailureMode = mode;
      firstTryError = lastRes.error;
    }
    if (lastRes.testOk) break;

    // Build focused repair prompt
    curPrompt =
      `${fullPrompt}\n\n` +
      `Your previous attempt failed at stage \`${lastRes.stage}\`:\n` +
      `\`\`\`\n${lastRes.error ?? "unknown error"}\n\`\`\`\n\n` +
      `Previous code:\n\`\`\`ultra\n${code}\n\`\`\`\n\n` +
      `Fix the issue and output the COMPLETE corrected UltraLang code in a single \`\`\`ultra block.`;
  }

  const finalMode = lastRes ? classifyFailure(design, lastRes, lastCode) : "empty";
  return {
    model,
    taskId,
    design,
    firstTryCompile,
    firstTryPass,
    finalPass: Boolean(lastRes?.testOk),
    attemptsUsed: attempts,
    fixIterations: attempts - 1,
    firstTryFailureMode,
    finalFailureMode: finalMode,
    firstTryError: firstTryError?.slice(0, 260),
    finalError: lastRes?.testOk ? undefined : lastRes?.error?.slice(0, 260),
    staticDefects: lastRes?.staticDefects ?? [],
    firstCodeTokens,
    finalCodeTokens: lastCode ? encode(lastCode).length : 0,
    totalLatencyMs: Math.round(totalMs),
  };
}

// Open-ended preference probe: give ALL 3 designs equally and see which design each model picks!
const PREFERENCE_PROMPTS = [
  {
    id: "P1_json_choice",
    title: "JSON-like Value + Renderer (sum type)",
    task: `Design and implement a JSON-like value type \`JVal\` (variants: Null, Bool(b: i64), Int(n: i64), Str(s: bytes), Pair(k: bytes, v: i64)) and \`render_val(x: JVal) -> bytes\`.`,
  },
  {
    id: "P2_ast_choice",
    title: "Recursive Expression AST Evaluator (sum type)",
    task: `Design and implement a recursive arithmetic AST \`Expr\` (variants: Lit(n: i64), Neg(x: Expr), Add(l: Expr, r: Expr), IfZero(c: Expr, t: Expr, f: Expr)) and \`eval_expr(e: Expr) -> i64\`.`,
  },
  {
    id: "P3_c_overlay_choice",
    title: "16-Byte C-ABI Hardware Register Descriptor (bit overlay)",
    task: `Design and implement a 16-byte C-ABI hardware descriptor \`Desc\` (\`kind: u32\` @ 0, \`flags: u32\` @ 4, and an 8-byte payload @ 8 that MUST be readable and writable as \`raw: u64\`, \`{ lo: u32, hi: u32 }\`, and \`[u8; 8]\` at the same memory address).`,
  },
];

const ALL_THREE_OPTIONS_PROMPT = `UltraLang offers three data-modeling features:
1. Option A — \`struct(union)\` + explicit tag field (C-style offset-0 memory overlay, e.g. \`struct(union) C RegOverlay (...)\` or \`struct(union) Data (...)\` paired with an \`enum Tag\`).
2. Option B — Rust-style payload \`enum\` (compiler-checked discriminant + inline payload + exhaustive destructuring \`match\`, e.g. \`enum Val\\n  Null\\n  Int(n: i64)\\n  Pair(k: bytes, v: i64)\\nend\`).
3. Option C — Tag-only \`enum\` + flat side-payload \`struct\` (all variant fields laid out sequentially in one struct).

First, on line 1 write strictly: \`CHOICE: A\` or \`CHOICE: B\` or \`CHOICE: C\` (followed by one short sentence explaining why).
Then write a concise UltraLang implementation using your chosen option inside a \`\`\`ultra block.`;

async function runPool<T, R>(items: T[], concurrency: number, fn: (item: T) => Promise<R>): Promise<R[]> {
  const results: R[] = new Array(items.length);
  let idx = 0;
  async function worker() {
    while (idx < items.length) {
      const i = idx++;
      results[i] = await fn(items[i]);
    }
  }
  await Promise.all(Array.from({ length: Math.min(concurrency, items.length) }, worker));
  return results;
}

async function main() {
  // 1. Core T1..T6 x A,B,C x 3 models = 54 trials
  const coreJobs: { model: string; taskId: string; design: Design; prompt: string; harness: string }[] = [];
  for (const model of MODELS) {
    for (const task of TASKS) {
      for (const d of ["A", "B", "C"] as const) {
        coreJobs.push({
          model,
          taskId: task.id,
          design: d,
          prompt: task.promptSpec[d],
          harness: task.testHarness[d],
        });
      }
    }
  }

  // 2. Evolution probe T7 x A,B,C x 3 models = 9 trials
  for (const model of MODELS) {
    for (const d of ["A", "B", "C"] as const) {
      coreJobs.push({
        model,
        taskId: EVOLUTION_PROBE.id,
        design: d,
        prompt: EVOLUTION_PROBE.promptFor(d),
        harness: EVOLUTION_PROBE.testHarness,
      });
    }
  }

  console.error(`Running ${coreJobs.length} controlled LLM trials across ${MODELS.length} models (concurrency=${CONCURRENCY})...`);
  let done = 0;
  const trialResults = await runPool(coreJobs, CONCURRENCY, async (job) => {
    const r = await runSingleTrial(job.model, job.taskId, job.design, job.prompt, job.harness);
    done++;
    console.error(
      `[${done}/${coreJobs.length}] ${job.model.padEnd(36)} ${job.taskId.padEnd(21)} [${job.design}] ` +
        `1st=${r.firstTryPass ? "PASS" : "FAIL"} final=${r.finalPass ? "PASS" : "FAIL"} ` +
        `iters=${r.fixIterations} mode=${r.firstTryFailureMode} toks=${r.finalCodeTokens}`,
    );
    return r;
  });

  // 3. Preference probes: 3 prompts x 3 models = 9 trials
  const prefJobs: { model: string; promptId: string; title: string; task: string }[] = [];
  for (const model of MODELS) {
    for (const p of PREFERENCE_PROMPTS) {
      prefJobs.push({ model, promptId: p.id, title: p.title, task: p.task });
    }
  }
  console.error(`Running ${prefJobs.length} unconstrained agent preference probes...`);
  const prefResults = await runPool(prefJobs, CONCURRENCY, async (job) => {
    const resp = await callPi(job.model, `${ALL_THREE_OPTIONS_PROMPT}\n\nTask:\n${job.task}`);
    const m = resp.text.match(/CHOICE:\s*([ABC])\b([^\n]*)/i);
    const choice = m ? m[1].toUpperCase() : "UNKNOWN";
    const reason = m ? m[2].trim().replace(/^[-—:]\s*/, "") : resp.text.slice(0, 140);
    console.error(`[PREF] ${job.model.padEnd(36)} ${job.promptId.padEnd(20)} -> ${choice} (${reason.slice(0, 70)})`);
    return {
      model: job.model,
      promptId: job.promptId,
      title: job.title,
      choice,
      reason,
      codeTokens: encode(extractCode(resp.text)).length,
    };
  });

  const payload = {
    timestamp: new Date().toISOString(),
    models: MODELS,
    maxFixIters: MAX_FIX_ITERS,
    trials: trialResults,
    preferences: prefResults,
  };
  const outPath = "/private/tmp/sum-type-llm-results.json";
  writeFileSync(outPath, JSON.stringify(payload, null, 2));
  console.error(`Saved full LLM results to ${outPath}`);
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
