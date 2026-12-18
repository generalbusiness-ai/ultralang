#!/usr/bin/env bun
/**
 * Double-blinded eval harness: ultralang vs. C11 (clang -O2 -fsanitize=address,undefined)
 * Driven through the installed `pi` CLI against smaller LLMs (e.g. DeepSeek, Qwen).
 *
 * Fairness guarantees:
 * - Identical problem specs and public examples for both arms.
 * - Pre-built C I/O driver (`driver.c`) so C spends 0 tokens on JSON parsing.
 * - Spec tokens for ultralang are honestly counted in input token totals.
 * - Both arms are graded automatically by the exact same hidden executable test + fuzz suite.
 */

import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const ULTRA_BIN = process.env.ULTRA_BIN ?? "/tmp/ultra-bin/ultra";
const PROVIDER = process.env.EVAL_PROVIDER ?? "opencode-cf";
const MODEL = process.env.EVAL_MODEL ?? "@cf/deepseek-ai/deepseek-v4.1-flash-1214";
const THINKING = process.env.EVAL_THINKING ?? "off";
const TASK_FILTER = process.env.EVAL_TASKS?.split(",").filter(Boolean) ?? null;
const ARMS: Array<"c" | "ultra"> = (process.env.EVAL_ARMS?.split(",").filter(Boolean) as Array<
  "c" | "ultra"
>) ?? ["c", "ultra"];

interface TaskSpec {
  id: string;
  description: string;
  cHeader: string;
  cDriver: string;
  cTemplate: string;
  ultraSignatureHint: string;
  gradeC: (workdir: string) => GradeResult;
  gradeUltra: (workdir: string) => GradeResult;
}

interface GradeResult {
  passed: boolean;
  testsPassed: number;
  testsTotal: number;
  execUs: number;
  sanitizerError: boolean;
  error?: string;
}

interface TrialResult {
  task: string;
  arm: "c" | "ultra";
  model: string;
  passed: boolean;
  testsPassed: number;
  testsTotal: number;
  sanitizerError: boolean;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  totalTokens: number;
  turns: number;
  toolCalls: number;
  wallMs: number;
  codeBytes: number;
  codeLines: number;
  execUs: number;
  solution?: string;
  error?: string;
}

// Deterministic PRNG for reproducible hidden fuzz tests.
function mulberry32(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a |= 0;
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

// ---------- Reference Implementations for Hidden Test Oracles ----------

function refLife(grid: number[][]): number[][] {
  const h = grid.length;
  const w = grid[0]?.length ?? 0;
  const out: number[][] = Array.from({ length: h }, () => Array(w).fill(0));
  for (let r = 0; r < h; r++) {
    for (let c = 0; c < w; c++) {
      let n = 0;
      for (let dr = -1; dr <= 1; dr++) {
        for (let dc = -1; dc <= 1; dc++) {
          if (dr === 0 && dc === 0) continue;
          const nr = r + dr;
          const nc = c + dc;
          if (nr >= 0 && nr < h && nc >= 0 && nc < w) n += grid[nr][nc];
        }
      }
      out[r][c] = n === 3 || (grid[r][c] === 1 && n === 2) ? 1 : 0;
    }
  }
  return out;
}

function refTrappedWater(h: number[]): number {
  const n = h.length;
  if (n === 0) return 0;
  const left = new Array<number>(n);
  const right = new Array<number>(n);
  let mx = 0;
  for (let i = 0; i < n; i++) {
    mx = Math.max(mx, h[i]);
    left[i] = mx;
  }
  mx = 0;
  for (let i = n - 1; i >= 0; i--) {
    mx = Math.max(mx, h[i]);
    right[i] = mx;
  }
  let total = 0;
  for (let i = 0; i < n; i++) total += Math.min(left[i], right[i]) - h[i];
  return total;
}

function refKadane(a: number[]): number {
  let best = 0;
  let cur = 0;
  for (const x of a) {
    cur = Math.max(0, cur + x);
    best = Math.max(best, cur);
  }
  return best;
}

function refBalancedParens(bytes: number[]): number {
  let depth = 0;
  for (const b of bytes) {
    if (b === 40) depth++;
    else if (b === 41) {
      depth--;
      if (depth < 0) return 0;
    }
  }
  return depth === 0 ? 1 : 0;
}

interface IrcStep {
  op: "CONNECT" | "AUTH" | "JOIN" | "LEAVE" | "DROP" | "IS_MEMBER";
  a: number;
  b?: number;
}

function refIrcRun(steps: IrcStep[]): { queries: number[] } {
  const clients = new Map<number, number>(); // cid -> phase (0 or 1)
  const members = new Set<string>();
  const queries: number[] = [];
  for (const s of steps) {
    const cid = s.a;
    const ch = s.b ?? 0;
    if (s.op === "CONNECT") {
      if (cid >= 0 && cid < 16 && !clients.has(cid)) {
        clients.set(cid, 0);
      }
    } else if (s.op === "AUTH") {
      if (clients.has(cid)) clients.set(cid, 1);
    } else if (s.op === "JOIN") {
      if (clients.get(cid) === 1 && ch >= 0 && ch < 8 && members.size < 64) {
        members.add(`${cid}:${ch}`);
      }
    } else if (s.op === "LEAVE") {
      members.delete(`${cid}:${ch}`);
    } else if (s.op === "DROP") {
      clients.delete(cid);
      for (const k of [...members]) {
        if (k.startsWith(`${cid}:`)) members.delete(k);
      }
    } else if (s.op === "IS_MEMBER") {
      queries.push(members.has(`${cid}:${ch}`) ? 1 : 0);
    }
  }
  return { queries };
}

// ---------- Helpers for Compiling & Grading ----------

function compileC(workdir: string): { ok: boolean; bin: string; stderr: string } {
  const bin = join(workdir, "eval_bin");
  const res = spawnSync(
    "clang",
    [
      "-O2",
      "-std=c11",
      "-Wall",
      "-Wextra",
      "-fsanitize=address,undefined",
      "-fno-omit-frame-pointer",
      join(workdir, "driver.c"),
      join(workdir, "solution.c"),
      "-o",
      bin,
    ],
    { encoding: "utf8", timeout: 20_000 },
  );
  return { ok: res.status === 0, bin, stderr: res.stderr ?? "" };
}

function runUltraFn(
  workdir: string,
  fnName: string,
  args: unknown[],
): { ok: boolean; result?: unknown; execUs: number; error?: string } {
  const res = spawnSync(
    ULTRA_BIN,
    ["run", join(workdir, "solution.ultra"), fnName, JSON.stringify(args)],
    { encoding: "utf8", timeout: 10_000 },
  );
  if (res.status !== 0) {
    return { ok: false, execUs: 0, error: (res.stderr || res.stdout).trim() };
  }
  try {
    const parsed = JSON.parse(res.stdout.trim());
    return { ok: true, result: parsed.result, execUs: parsed.exec_us ?? 0 };
  } catch (e) {
    return { ok: false, execUs: 0, error: `bad json: ${e}` };
  }
}

// ---------- 5 Balanced Tasks ----------

function buildTasks(): TaskSpec[] {
  const rng = mulberry32(42);

  // Task 1: Game of Life
  const lifeCases: number[][][] = [
    [[0]],
    [[1]],
    [[1, 1, 1]],
    [
      [0, 1, 0],
      [0, 1, 0],
      [0, 1, 0],
    ],
    [
      [1, 1, 0, 0],
      [1, 1, 0, 0],
      [0, 0, 1, 1],
      [0, 0, 1, 1],
    ],
    [
      [0, 1, 0, 0, 0],
      [0, 0, 1, 0, 0],
      [1, 1, 1, 0, 0],
      [0, 0, 0, 0, 0],
      [0, 0, 0, 0, 0],
    ],
    Array.from({ length: 4 }, () => Array(4).fill(1)),
    Array.from({ length: 4 }, () => Array(4).fill(0)),
  ];
  for (let t = 0; t < 4; t++) {
    const h = 5 + Math.floor(rng() * 10);
    const w = 5 + Math.floor(rng() * 10);
    lifeCases.push(
      Array.from({ length: h }, () => Array.from({ length: w }, () => (rng() < 0.4 ? 1 : 0))),
    );
  }

  // Task 2: Trapped Rain Water
  const waterCases: number[][] = [
    [],
    [5],
    [5, 2],
    [1, 2, 3, 4, 5],
    [5, 4, 3, 2, 1],
    [0, 1, 0, 2, 1, 0, 1, 3, 2, 1, 2, 1],
    [4, 2, 0, 3, 2, 5],
    [3, 0, 0, 2, 0, 4],
    [1_000_000_000, 0, 1_000_000_000, 0, 1_000_000_000],
  ];
  for (let t = 0; t < 6; t++) {
    const n = 20 + Math.floor(rng() * 80);
    waterCases.push(Array.from({ length: n }, () => Math.floor(rng() * 50)));
  }

  // Task 3: Kadane
  const kadaneCases: number[][] = [
    [],
    [-5],
    [-5, -2, -9],
    [7],
    [-2, 1, -3, 4, -1, 2, 1, -5, 4],
    [1, 2, 3, 4, 5],
    [10, -3, -2, 8, -100, 12, 1],
    [1_000_000_000, 1_000_000_000, 1_000_000_000],
  ];
  for (let t = 0; t < 7; t++) {
    const n = 15 + Math.floor(rng() * 85);
    kadaneCases.push(Array.from({ length: n }, () => Math.floor(rng() * 41) - 20));
  }

  // Task 4: Balanced Parens
  const strToBytes = (s: string) => [...s].map((c) => c.charCodeAt(0));
  const parenCases: number[][] = [
    strToBytes(""),
    strToBytes("()"),
    strToBytes(")("),
    strToBytes("(()"),
    strToBytes("())"),
    strToBytes("((()))"),
    strToBytes("()()()"),
    strToBytes("())(()"),
    strToBytes("(a+(b*c)-d)"),
    strToBytes("hello world"),
    strToBytes("((a)(b(c)))"),
    strToBytes("((a)(b(c))"),
    strToBytes("(".repeat(50) + ")".repeat(50)),
    strToBytes("(".repeat(50) + ")".repeat(49)),
    strToBytes("()".repeat(40) + ")("),
  ];

  // Task 5: IRC Room State Machine (adversarial traces!)
  const ircTraces: IrcStep[][] = [
    // Unauthenticated client cannot join
    [
      { op: "CONNECT", a: 0 },
      { op: "JOIN", a: 0, b: 1 },
      { op: "IS_MEMBER", a: 0, b: 1 },
      { op: "AUTH", a: 0 },
      { op: "JOIN", a: 0, b: 1 },
      { op: "IS_MEMBER", a: 0, b: 1 },
    ],
    // DROP must remove client from ALL channels
    [
      { op: "CONNECT", a: 2 },
      { op: "AUTH", a: 2 },
      { op: "JOIN", a: 2, b: 0 },
      { op: "JOIN", a: 2, b: 3 },
      { op: "JOIN", a: 2, b: 7 },
      { op: "DROP", a: 2 },
      { op: "IS_MEMBER", a: 2, b: 0 },
      { op: "IS_MEMBER", a: 2, b: 3 },
      { op: "IS_MEMBER", a: 2, b: 7 },
    ],
    // Re-CONNECT on already-connected authed client must NOT break auth/membership invariant!
    [
      { op: "CONNECT", a: 1 },
      { op: "AUTH", a: 1 },
      { op: "JOIN", a: 1, b: 2 },
      { op: "CONNECT", a: 1 },
      { op: "IS_MEMBER", a: 1, b: 2 },
      { op: "JOIN", a: 1, b: 4 },
      { op: "IS_MEMBER", a: 1, b: 4 },
    ],
    // DROP then reconnect starts unauthenticated again
    [
      { op: "CONNECT", a: 3 },
      { op: "AUTH", a: 3 },
      { op: "JOIN", a: 3, b: 5 },
      { op: "DROP", a: 3 },
      { op: "CONNECT", a: 3 },
      { op: "JOIN", a: 3, b: 5 },
      { op: "IS_MEMBER", a: 3, b: 5 },
    ],
    // LEAVE single channel leaves others intact
    [
      { op: "CONNECT", a: 4 },
      { op: "AUTH", a: 4 },
      { op: "JOIN", a: 4, b: 1 },
      { op: "JOIN", a: 4, b: 2 },
      { op: "LEAVE", a: 4, b: 1 },
      { op: "IS_MEMBER", a: 4, b: 1 },
      { op: "IS_MEMBER", a: 4, b: 2 },
    ],
    // Out-of-bounds and unknown IDs must not crash or corrupt
    [
      { op: "AUTH", a: 5 },
      { op: "JOIN", a: 5, b: 0 },
      { op: "IS_MEMBER", a: 5, b: 0 },
      { op: "DROP", a: 5 },
      { op: "LEAVE", a: 5, b: 0 },
      { op: "IS_MEMBER", a: 5, b: 0 },
    ],
  ];
  // Add 4 randomized multi-client traces
  for (let t = 0; t < 4; t++) {
    const trace: IrcStep[] = [];
    for (let i = 0; i < 30; i++) {
      const r = rng();
      const cid = Math.floor(rng() * 6);
      const ch = Math.floor(rng() * 4);
      if (r < 0.2) trace.push({ op: "CONNECT", a: cid });
      else if (r < 0.38) trace.push({ op: "AUTH", a: cid });
      else if (r < 0.62) trace.push({ op: "JOIN", a: cid, b: ch });
      else if (r < 0.75) trace.push({ op: "LEAVE", a: cid, b: ch });
      else if (r < 0.88) trace.push({ op: "DROP", a: cid });
      else trace.push({ op: "IS_MEMBER", a: cid, b: ch });
    }
    for (let cid = 0; cid < 6; cid++) {
      for (let ch = 0; ch < 4; ch++) trace.push({ op: "IS_MEMBER", a: cid, b: ch });
    }
    ircTraces.push(trace);
  }

  return [
    {
      id: "life",
      description: [
        "Implement 1 step of Conway's Game of Life on an HxW binary grid (elements are 0 or 1).",
        "Cells outside the grid boundary are treated as 0 (dead).",
        "Rule: a live cell survives iff it has 2 or 3 live 8-neighbors; a dead cell becomes live iff it has exactly 3 live 8-neighbors.",
        "Public examples:",
        "- [[0,1,0],[0,1,0],[0,1,0]] -> [[0,0,0],[1,1,1],[0,0,0]]",
        "- [[1,1],[1,0]] -> [[1,1],[1,1]]",
      ].join("\n"),
      cHeader: `#pragma once\n#include <stdint.h>\nvoid life(int H, int W, const int64_t *grid, int64_t *out);\n`,
      cTemplate: `#include "solution.h"\n\nvoid life(int H, int W, const int64_t *grid, int64_t *out) {\n    // TODO: implement\n    (void)H; (void)W; (void)grid; (void)out;\n}\n`,
      cDriver: `
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include "solution.h"
int main(void) {
    int H, W;
    if (scanf("%d %d", &H, &W) != 2) return 2;
    size_t n = (size_t)H * (size_t)W;
    int64_t *g = calloc(n ? n : 1, sizeof(int64_t));
    int64_t *o = calloc(n ? n : 1, sizeof(int64_t));
    for (size_t i = 0; i < n; i++) if (scanf("%lld", (long long*)&g[i]) != 1) return 2;
    life(H, W, g, o);
    for (size_t i = 0; i < n; i++) printf("%lld%c", (long long)o[i], i + 1 == n ? '\\n' : ' ');
    free(g); free(o);
    return 0;
}`,
      ultraSignatureHint: "Define `fn life ([H,W]0..1) -> [H,W]0..1` in `solution.ultra`.",
      gradeC(workdir) {
        const comp = compileC(workdir);
        if (!comp.ok) {
          return { passed: false, testsPassed: 0, testsTotal: lifeCases.length, execUs: 0, sanitizerError: false, error: comp.stderr };
        }
        let passed = 0;
        let execUs = 0;
        let sanitizerError = false;
        let lastErr: string | undefined;
        for (const g of lifeCases) {
          const h = g.length;
          const w = g[0].length;
          const stdin = `${h} ${w}\n${g.flat().join(" ")}\n`;
          const t0 = performance.now();
          const res = spawnSync(comp.bin, [], { input: stdin, encoding: "utf8", timeout: 5000 });
          execUs += Math.round((performance.now() - t0) * 1000);
          if (res.status !== 0) {
            if (/AddressSanitizer|UndefinedBehaviorSanitizer|runtime error/.test(res.stderr ?? "")) sanitizerError = true;
            lastErr = (res.stderr ?? "").slice(0, 300);
            continue;
          }
          const got = res.stdout.trim().split(/\s+/).map(Number);
          const exp = refLife(g).flat();
          if (JSON.stringify(got) === JSON.stringify(exp)) passed++;
          else lastErr = `mismatch on ${h}x${w}`;
        }
        return { passed: passed === lifeCases.length && !sanitizerError, testsPassed: passed, testsTotal: lifeCases.length, execUs, sanitizerError, error: lastErr };
      },
      gradeUltra(workdir) {
        let passed = 0;
        let execUs = 0;
        let lastErr: string | undefined;
        for (const g of lifeCases) {
          const r = runUltraFn(workdir, "life", [g]);
          execUs += r.execUs;
          if (!r.ok) { lastErr = r.error; continue; }
          if (JSON.stringify(r.result) === JSON.stringify(refLife(g))) passed++;
          else lastErr = `mismatch on ${g.length}x${g[0].length}`;
        }
        return { passed: passed === lifeCases.length, testsPassed: passed, testsTotal: lifeCases.length, execUs, sanitizerError: false, error: lastErr };
      },
    },
    {
      id: "trapped_water",
      description: [
        "Given a 1D array of non-negative integers representing an elevation map where the width of each bar is 1,",
        "compute how much water it can trap after raining. Handle empty arrays (return 0) and large values up to 10^9 without 32-bit overflow.",
        "Public examples:",
        "- [0,1,0,2,1,0,1,3,2,1,2,1] -> 6",
        "- [4,2,0,3,2,5] -> 9",
      ].join("\n"),
      cHeader: `#pragma once\n#include <stdint.h>\nint64_t trapped_water(int N, const int64_t *h);\n`,
      cTemplate: `#include "solution.h"\n\nint64_t trapped_water(int N, const int64_t *h) {\n    // TODO: implement\n    (void)N; (void)h;\n    return 0;\n}\n`,
      cDriver: `
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include "solution.h"
int main(void) {
    int N;
    if (scanf("%d", &N) != 1) return 2;
    int64_t *h = calloc(N > 0 ? (size_t)N : 1, sizeof(int64_t));
    for (int i = 0; i < N; i++) if (scanf("%lld", (long long*)&h[i]) != 1) return 2;
    printf("%lld\\n", (long long)trapped_water(N, h));
    free(h);
    return 0;
}`,
      ultraSignatureHint: "Define `fn trapped_water ([N]i64) -> i64` in `solution.ultra`.",
      gradeC(workdir) {
        return grade1dScalarC(workdir, waterCases, refTrappedWater);
      },
      gradeUltra(workdir) {
        return grade1dScalarUltra(workdir, "trapped_water", waterCases, refTrappedWater);
      },
    },
    {
      id: "kadane",
      description: [
        "Given a 1D array of signed 64-bit integers (may be empty or all negative),",
        "return the maximum sum of any contiguous subarray, where the empty subarray is allowed (so the result is always >= 0).",
        "Handle large 64-bit sums without 32-bit overflow.",
        "Public examples:",
        "- [-2,1,-3,4,-1,2,1,-5,4] -> 6",
        "- [-5,-2,-9] -> 0",
      ].join("\n"),
      cHeader: `#pragma once\n#include <stdint.h>\nint64_t kadane(int N, const int64_t *a);\n`,
      cTemplate: `#include "solution.h"\n\nint64_t kadane(int N, const int64_t *a) {\n    // TODO: implement\n    (void)N; (void)a;\n    return 0;\n}\n`,
      cDriver: `
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include "solution.h"
int main(void) {
    int N;
    if (scanf("%d", &N) != 1) return 2;
    int64_t *a = calloc(N > 0 ? (size_t)N : 1, sizeof(int64_t));
    for (int i = 0; i < N; i++) if (scanf("%lld", (long long*)&a[i]) != 1) return 2;
    printf("%lld\\n", (long long)kadane(N, a));
    free(a);
    return 0;
}`,
      ultraSignatureHint: "Define `fn kadane ([N]i64) -> i64` in `solution.ultra`.",
      gradeC(workdir) {
        return grade1dScalarC(workdir, kadaneCases, refKadane);
      },
      gradeUltra(workdir) {
        return grade1dScalarUltra(workdir, "kadane", kadaneCases, refKadane);
      },
    },
    {
      id: "balanced_parens",
      description: [
        "Given a 1D array of ASCII byte integers, return 1 if parentheses are balanced and 0 otherwise.",
        "40 is '(' and 41 is ')'. All other byte values are ignored. Empty array is balanced (returns 1).",
        "Public examples:",
        "- [40, 41] -> 1",
        "- [41, 40] -> 0",
        "- [40, 97, 41] -> 1",
      ].join("\n"),
      cHeader: `#pragma once\n#include <stdint.h>\nint64_t balanced_parens(int N, const int64_t *bytes);\n`,
      cTemplate: `#include "solution.h"\n\nint64_t balanced_parens(int N, const int64_t *bytes) {\n    // TODO: implement\n    (void)N; (void)bytes;\n    return 0;\n}\n`,
      cDriver: `
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include "solution.h"
int main(void) {
    int N;
    if (scanf("%d", &N) != 1) return 2;
    int64_t *b = calloc(N > 0 ? (size_t)N : 1, sizeof(int64_t));
    for (int i = 0; i < N; i++) if (scanf("%lld", (long long*)&b[i]) != 1) return 2;
    printf("%lld\\n", (long long)balanced_parens(N, b));
    free(b);
    return 0;
}`,
      ultraSignatureHint: "Define `fn balanced_parens ([N]i64) -> 0..1` in `solution.ultra`.",
      gradeC(workdir) {
        return grade1dScalarC(workdir, parenCases, refBalancedParens);
      },
      gradeUltra(workdir) {
        return grade1dScalarUltra(workdir, "balanced_parens", parenCases, refBalancedParens);
      },
    },
    {
      id: "irc_room",
      description: [
        "Implement a bounded IRC room state machine with up to 16 clients (cid in 0..15), 8 channels (ch in 0..7), and up to 64 memberships:",
        "- CONNECT(cid): if cid is not already connected (and 0<=cid<16), register cid with phase=0 (unauthenticated). If cid is already connected, do nothing (keep its current phase & memberships!).",
        "- AUTH(cid): if cid is connected, set its phase=1 (authenticated).",
        "- JOIN(cid, ch): ONLY if cid is connected AND phase==1 (and 0<=ch<8), add (cid, ch) to members.",
        "- LEAVE(cid, ch): remove (cid, ch) from members if present.",
        "- DROP(cid): disconnect cid and remove ALL memberships (cid, *) so zero ghost memberships remain.",
        "- IS_MEMBER(cid, ch): return 1 if (cid, ch) is currently in members, else 0.",
        "Safety invariants that MUST always hold:",
        "1. Every (cid, ch) in members belongs to a currently connected client.",
        "2. No client with phase==0 ever appears in members.",
      ].join("\n"),
      cHeader: `#pragma once
#include <stdint.h>
typedef struct IrcState IrcState;
IrcState *irc_new(void);
void irc_free(IrcState *s);
void irc_connect(IrcState *s, int64_t cid);
void irc_auth(IrcState *s, int64_t cid);
void irc_join(IrcState *s, int64_t cid, int64_t ch);
void irc_leave(IrcState *s, int64_t cid, int64_t ch);
void irc_drop(IrcState *s, int64_t cid);
int64_t irc_is_member(const IrcState *s, int64_t cid, int64_t ch);
`,
      cTemplate: `#include "solution.h"
#include <stdlib.h>
#include <string.h>

struct IrcState {
    int dummy;
};

IrcState *irc_new(void) { return calloc(1, sizeof(IrcState)); }
void irc_free(IrcState *s) { free(s); }
void irc_connect(IrcState *s, int64_t cid) { (void)s; (void)cid; }
void irc_auth(IrcState *s, int64_t cid) { (void)s; (void)cid; }
void irc_join(IrcState *s, int64_t cid, int64_t ch) { (void)s; (void)cid; (void)ch; }
void irc_leave(IrcState *s, int64_t cid, int64_t ch) { (void)s; (void)cid; (void)ch; }
void irc_drop(IrcState *s, int64_t cid) { (void)s; (void)cid; }
int64_t irc_is_member(const IrcState *s, int64_t cid, int64_t ch) { (void)s; (void)cid; (void)ch; return 0; }
`,
      cDriver: `
#include <stdio.h>
#include <string.h>
#include <stdint.h>
#include "solution.h"
int main(void) {
    IrcState *s = irc_new();
    char cmd[32];
    long long a, b;
    while (scanf("%31s", cmd) == 1) {
        if (strcmp(cmd, "CONNECT") == 0 && scanf("%lld", &a) == 1) irc_connect(s, a);
        else if (strcmp(cmd, "AUTH") == 0 && scanf("%lld", &a) == 1) irc_auth(s, a);
        else if (strcmp(cmd, "JOIN") == 0 && scanf("%lld %lld", &a, &b) == 2) irc_join(s, a, b);
        else if (strcmp(cmd, "LEAVE") == 0 && scanf("%lld %lld", &a, &b) == 2) irc_leave(s, a, b);
        else if (strcmp(cmd, "DROP") == 0 && scanf("%lld", &a) == 1) irc_drop(s, a);
        else if (strcmp(cmd, "IS_MEMBER") == 0 && scanf("%lld %lld", &a, &b) == 2) printf("%lld\\n", (long long)irc_is_member(s, a, b));
    }
    irc_free(s);
    return 0;
}`,
      ultraSignatureHint: [
        "Define `state IRC` with `tbl clients cap 16 cols 1` (col 0 = phase 0|1) and `rel members cap 64 arity 2`,",
        "transactions `CONNECT (cid:0..15)`, `AUTH (cid:0..15)`, `JOIN (cid:0..15, ch:0..7)`, `LEAVE (cid:0..15, ch:0..7)`, `DROP (cid:0..15)`, `IS_MEMBER (cid:0..15, ch:0..7)` (returning 0 or 1),",
        "and BOTH invariants (`no_dangling members 0 clients` and `col_implies_no_rel clients 0 0 members 0`) in `solution.ultra`.",
      ].join("\n"),
      gradeC(workdir) {
        const comp = compileC(workdir);
        if (!comp.ok) {
          return { passed: false, testsPassed: 0, testsTotal: ircTraces.length, execUs: 0, sanitizerError: false, error: comp.stderr };
        }
        let passed = 0;
        let execUs = 0;
        let sanitizerError = false;
        let lastErr: string | undefined;
        for (const trace of ircTraces) {
          const stdin = trace
            .map((s) => (s.b !== undefined ? `${s.op} ${s.a} ${s.b}` : `${s.op} ${s.a}`))
            .join("\n") + "\n";
          const t0 = performance.now();
          const res = spawnSync(comp.bin, [], { input: stdin, encoding: "utf8", timeout: 5000 });
          execUs += Math.round((performance.now() - t0) * 1000);
          if (res.status !== 0) {
            if (/AddressSanitizer|UndefinedBehaviorSanitizer|runtime error/.test(res.stderr ?? "")) sanitizerError = true;
            lastErr = (res.stderr ?? "").slice(0, 300);
            continue;
          }
          const got = res.stdout.trim() === "" ? [] : res.stdout.trim().split(/\s+/).map(Number);
          const exp = refIrcRun(trace).queries;
          if (JSON.stringify(got) === JSON.stringify(exp)) passed++;
          else lastErr = `trace mismatch: got ${JSON.stringify(got.slice(0, 10))} exp ${JSON.stringify(exp.slice(0, 10))}`;
        }
        return { passed: passed === ircTraces.length && !sanitizerError, testsPassed: passed, testsTotal: ircTraces.length, execUs, sanitizerError, error: lastErr };
      },
      gradeUltra(workdir) {
        // First verify `ultra check` passes (includes full bounded model checking of invariants!).
        const chk = spawnSync(ULTRA_BIN, ["check", join(workdir, "solution.ultra")], {
          encoding: "utf8",
          timeout: 10_000,
        });
        if (chk.status !== 0) {
          return {
            passed: false,
            testsPassed: 0,
            testsTotal: ircTraces.length,
            execUs: 0,
            sanitizerError: false,
            error: (chk.stderr || chk.stdout).trim(),
          };
        }
        let passed = 0;
        let execUs = 0;
        let lastErr: string | undefined;
        for (const trace of ircTraces) {
          const cmds = trace
            .map((s) =>
              JSON.stringify({
                cmd: "step",
                tx: s.op,
                args: s.b !== undefined ? [s.a, s.b] : [s.a],
              }),
            )
            .join("\n") + "\n";
          const t0 = performance.now();
          const res = spawnSync(ULTRA_BIN, ["run", "--repl", join(workdir, "solution.ultra")], {
            input: cmds,
            encoding: "utf8",
            timeout: 5000,
          });
          execUs += Math.round((performance.now() - t0) * 1000);
          if (res.status !== 0) {
            lastErr = (res.stderr || res.stdout).trim().slice(0, 300);
            continue;
          }
          const lines = res.stdout.trim().split("\n").slice(1); // skip boot line
          const got: number[] = [];
          for (let i = 0; i < trace.length; i++) {
            if (trace[i].op === "IS_MEMBER") {
              try {
                const obj = JSON.parse(lines[i] ?? "{}");
                got.push(obj?.step?.return_val ?? -1);
              } catch {
                got.push(-1);
              }
            }
          }
          const exp = refIrcRun(trace).queries;
          if (JSON.stringify(got) === JSON.stringify(exp)) passed++;
          else lastErr = `trace mismatch: got ${JSON.stringify(got.slice(0, 10))} exp ${JSON.stringify(exp.slice(0, 10))}`;
        }
        return { passed: passed === ircTraces.length, testsPassed: passed, testsTotal: ircTraces.length, execUs, sanitizerError: false, error: lastErr };
      },
    },
  ];
}

function grade1dScalarC(
  workdir: string,
  cases: number[][],
  oracle: (xs: number[]) => number,
): GradeResult {
  const comp = compileC(workdir);
  if (!comp.ok) {
    return { passed: false, testsPassed: 0, testsTotal: cases.length, execUs: 0, sanitizerError: false, error: comp.stderr };
  }
  let passed = 0;
  let execUs = 0;
  let sanitizerError = false;
  let lastErr: string | undefined;
  for (const xs of cases) {
    const stdin = `${xs.length}\n${xs.join(" ")}\n`;
    const t0 = performance.now();
    const res = spawnSync(comp.bin, [], { input: stdin, encoding: "utf8", timeout: 5000 });
    execUs += Math.round((performance.now() - t0) * 1000);
    if (res.status !== 0) {
      if (/AddressSanitizer|UndefinedBehaviorSanitizer|runtime error/.test(res.stderr ?? "")) sanitizerError = true;
      lastErr = (res.stderr ?? "").slice(0, 300);
      continue;
    }
    const got = Number(res.stdout.trim());
    const exp = oracle(xs);
    if (got === exp) passed++;
    else lastErr = `expected ${exp}, got ${got} on len=${xs.length}`;
  }
  return { passed: passed === cases.length && !sanitizerError, testsPassed: passed, testsTotal: cases.length, execUs, sanitizerError, error: lastErr };
}

function grade1dScalarUltra(
  workdir: string,
  fnName: string,
  cases: number[][],
  oracle: (xs: number[]) => number,
): GradeResult {
  let passed = 0;
  let execUs = 0;
  let lastErr: string | undefined;
  for (const xs of cases) {
    const r = runUltraFn(workdir, fnName, [xs]);
    execUs += r.execUs;
    if (!r.ok) { lastErr = r.error; continue; }
    const exp = oracle(xs);
    if (r.result === exp) passed++;
    else lastErr = `expected ${exp}, got ${JSON.stringify(r.result)} on len=${xs.length}`;
  }
  return { passed: passed === cases.length, testsPassed: passed, testsTotal: cases.length, execUs, sanitizerError: false, error: lastErr };
}

// ---------- Run One Trial Through `pi` ----------

function runTrial(task: TaskSpec, arm: "c" | "ultra", ultraSpec: string): TrialResult {
  const workdir = mkdtempSync(join(tmpdir(), `ultra-eval-${task.id}-${arm}-`));
  try {
    let prompt: string;
    if (arm === "c") {
      writeFileSync(join(workdir, "solution.h"), task.cHeader);
      writeFileSync(join(workdir, "solution.c"), task.cTemplate);
      writeFileSync(join(workdir, "driver.c"), task.cDriver);
      prompt = [
        `Solve the following task in C11 by editing \`solution.c\` (header is \`solution.h\`, test driver is \`driver.c\`).`,
        `Compile & test with: \`clang -O2 -std=c11 -Wall -Wextra -fsanitize=address,undefined driver.c solution.c -o test_bin\`.`,
        `Only edit \`solution.c\`. Be concise and finish once tests pass.`,
        "",
        "## Task",
        task.description,
      ].join("\n");
    } else {
      writeFileSync(join(workdir, "solution.ultra"), "");
      prompt = [
        `Solve the following task in \`ultralang\` by writing \`solution.ultra\`.`,
        `Verify with: \`${ULTRA_BIN} check solution.ultra\` and test with \`${ULTRA_BIN} run solution.ultra <fn> '<json_args>'\` (or \`${ULTRA_BIN} live solution.ultra\` for state machines).`,
        `Be concise and finish once verified.`,
        "",
        "## ultralang Spec",
        ultraSpec,
        "",
        "## Task",
        task.description,
        "",
        "## Required Interface",
        task.ultraSignatureHint,
      ].join("\n");
    }

    const t0 = performance.now();
    const piRes = spawnSync(
      "pi",
      [
        "-p",
        "--mode",
        "json",
        "--no-session",
        "--no-mcp",
        "--no-skills",
        "--no-context-files",
        "--tools",
        "bash,read,write,edit",
        "--provider",
        PROVIDER,
        "--model",
        MODEL,
        "--thinking",
        THINKING,
      ],
      {
        cwd: workdir,
        input: prompt,
        encoding: "utf8",
        timeout: 180_000,
        maxBuffer: 20 * 1024 * 1024,
      },
    );
    const wallMs = Math.round(performance.now() - t0);

    let inputTokens = 0;
    let outputTokens = 0;
    let cacheReadTokens = 0;
    let totalTokens = 0;
    let turns = 0;
    let toolCalls = 0;

    for (const line of (piRes.stdout ?? "").split("\n")) {
      if (!line.startsWith("{")) continue;
      try {
        const ev = JSON.parse(line);
        if (ev.type === "turn_end") {
          turns++;
          const u = ev.message?.usage;
          if (u) {
            inputTokens += u.input ?? 0;
            outputTokens += u.output ?? 0;
            cacheReadTokens += u.cacheRead ?? 0;
            totalTokens += u.totalTokens ?? 0;
          }
          toolCalls += (ev.toolResults ?? []).length;
        }
      } catch {
        // ignore non-json lines
      }
    }

    const solPath = join(workdir, arm === "c" ? "solution.c" : "solution.ultra");
    const solText = readFileSync(solPath, "utf8");
    const codeBytes = Buffer.byteLength(solText, "utf8");
    const codeLines = solText
      .split("\n")
      .map((l) => l.trim())
      .filter((l) => l.length > 0 && !l.startsWith("//") && !l.startsWith("#")).length;

    const grade = arm === "c" ? task.gradeC(workdir) : task.gradeUltra(workdir);

    return {
      task: task.id,
      arm,
      model: `${PROVIDER}/${MODEL}`,
      passed: grade.passed,
      testsPassed: grade.testsPassed,
      testsTotal: grade.testsTotal,
      sanitizerError: grade.sanitizerError,
      inputTokens,
      outputTokens,
      cacheReadTokens,
      totalTokens,
      turns,
      toolCalls,
      wallMs,
      codeBytes,
      codeLines,
      execUs: grade.execUs,
      solution: solText,
      error: grade.error,
    };
  } finally {
    rmSync(workdir, { recursive: true, force: true });
  }
}

// ---------- Main ----------

const ultraSpec = spawnSync(ULTRA_BIN, ["spec"], { encoding: "utf8" }).stdout;
if (!ultraSpec || ultraSpec.length < 100) {
  console.error(`Failed to run ${ULTRA_BIN} spec`);
  process.exit(1);
}

const tasks = buildTasks().filter((t) => !TASK_FILTER || TASK_FILTER.includes(t.id));
const results: TrialResult[] = [];

console.error(`Running eval: model=${PROVIDER}/${MODEL} thinking=${THINKING} tasks=${tasks.map((t) => t.id).join(",")} arms=${ARMS.join(",")}`);

for (const task of tasks) {
  for (const arm of ARMS) {
    console.error(`  -> [${task.id}] arm=${arm} ...`);
    const r = runTrial(task, arm, ultraSpec);
    results.push(r);
    console.error(
      `     ${r.passed ? "PASS" : "FAIL"} (${r.testsPassed}/${r.testsTotal}) | out_tok=${r.outputTokens} total_tok=${r.totalTokens} | lines=${r.codeLines} bytes=${r.codeBytes} | turns=${r.turns} wall=${r.wallMs}ms${r.error ? ` | err=${r.error.slice(0, 120)}` : ""}`,
    );
  }
}

const outDir = resolve(import.meta.dir, "results");
mkdirSync(outDir, { recursive: true });
const outFile = join(outDir, `eval-${Date.now()}.json`);
writeFileSync(outFile, JSON.stringify({ model: `${PROVIDER}/${MODEL}`, thinking: THINKING, results }, null, 2));

// Print concise comparison table
console.log("\n=== SUMMARY ===");
console.log(`Model: ${PROVIDER}/${MODEL} (thinking=${THINKING})`);
console.log(`Saved: ${outFile}\n`);
console.log("Task             | Arm   | Pass    | OutTok | TotalTok | Lines | Bytes | Turns | Wall(ms)");
console.log("-----------------+-------+---------+--------+----------+-------+-------+-------+---------");
for (const r of results) {
  console.log(
    `${r.task.padEnd(16)} | ${r.arm.padEnd(5)} | ${(r.passed ? "PASS" : "FAIL").padEnd(4)} ${String(r.testsPassed).padStart(2)}/${String(r.testsTotal).padEnd(2)} | ${String(r.outputTokens).padStart(6)} | ${String(r.totalTokens).padStart(8)} | ${String(r.codeLines).padStart(5)} | ${String(r.codeBytes).padStart(5)} | ${String(r.turns).padStart(5)} | ${String(r.wallMs).padStart(8)}`,
  );
}
for (const arm of ARMS) {
  const sub = results.filter((r) => r.arm === arm);
  const p = sub.filter((r) => r.passed).length;
  const outSum = sub.reduce((a, b) => a + b.outputTokens, 0);
  const totSum = sub.reduce((a, b) => a + b.totalTokens, 0);
  const linesSum = sub.reduce((a, b) => a + b.codeLines, 0);
  const bytesSum = sub.reduce((a, b) => a + b.codeBytes, 0);
  const wallSum = sub.reduce((a, b) => a + b.wallMs, 0);
  console.log(
    `${`TOTAL (${arm})`.padEnd(16)} | ${arm.padEnd(5)} | ${p}/${sub.length}     | ${String(outSum).padStart(6)} | ${String(totSum).padStart(8)} | ${String(linesSum).padStart(5)} | ${String(bytesSum).padStart(5)} |       | ${String(wallSum).padStart(8)}`,
  );
}
