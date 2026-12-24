import { existsSync, mkdirSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { join } from "node:path";

export interface WasmTooling {
  checkerWasm: string | null;
  compilerWasm: string | null;
}

/**
 * Ensures `checker.wasm` and `ultrac_compiler.wasm` are available for live
 * in-browser WASM verification. Checks `--wasm-dir` / `evals/.cache/`,
 * and auto-builds via `ultrac` (from ULTRAC_BIN, ULTRA_BIN, or PATH) if available.
 */
export function ensureWasmTooling(repoRoot: string, wasmDir: string, ultraBin?: string): WasmTooling {
  mkdirSync(wasmDir, { recursive: true });
  const searchDirs = [wasmDir];
  let checkerWasm: string | null = null;
  let compilerWasm: string | null = null;

  for (const d of searchDirs) {
    if (!checkerWasm && existsSync(join(d, "checker.wasm"))) checkerWasm = join(d, "checker.wasm");
    if (!compilerWasm && existsSync(join(d, "ultrac_compiler.wasm"))) compilerWasm = join(d, "ultrac_compiler.wasm");
  }

  if (checkerWasm && compilerWasm) return { checkerWasm, compilerWasm };

  // Auto-build using self-hosted `ultrac` (or `ultra`) from env, PATH, or `--ultra-bin`.
  const ultracCandidates = [
    process.env.ULTRAC_BIN,
    Bun.which("ultrac") ?? undefined,
    ultraBin,
    process.env.ULTRA_BIN,
    Bun.which("ultra") ?? undefined,
  ].filter(Boolean) as string[];
  const ultrac = ultracCandidates.find((p) => existsSync(p));
  const libDir = join(repoRoot, "lib");

  if (ultrac && existsSync(libDir)) {
    const env = { ...process.env, ULTRA_LIB_PATH: process.env.ULTRA_LIB_PATH ?? libDir };
    if (!checkerWasm) {
      const out = join(wasmDir, "checker.wasm");
      const r = spawnSync(
        ultrac,
        ["build", "--native", "--target", "wasm", join(libDir, "std/checker.ultra"), "-o", out, "--lib-dir", libDir],
        { encoding: "utf8", env, timeout: 30_000 },
      );
      if (r.status === 0 && existsSync(out)) checkerWasm = out;
    }
    if (!compilerWasm) {
      const out = join(wasmDir, "ultrac_compiler.wasm");
      const r = spawnSync(
        ultrac,
        ["build", "--native", "--target", "wasm", join(libDir, "compiler/lib.ultra"), "-o", out, "--lib-dir", libDir],
        { encoding: "utf8", env, timeout: 60_000 },
      );
      if (r.status === 0 && existsSync(out)) compilerWasm = out;
    }
  }

  return { checkerWasm, compilerWasm };
}

export function runWasmWorker(
  workerPath: string,
  mode: "compute" | "state",
  wasmPath: string,
  srcFile: string,
  payload: unknown,
  timeoutMs = 3000,
): { timedOut: boolean; json?: any; rawErr?: string } {
  const r = spawnSync("bun", [workerPath, mode, wasmPath, srcFile, JSON.stringify(payload)], {
    encoding: "utf8",
    timeout: timeoutMs,
  });
  if (r.signal === "SIGTERM" || r.error) {
    return { timedOut: true, rawErr: "WASM execution timed out" };
  }
  try {
    return { timedOut: false, json: JSON.parse((r.stdout ?? "").trim()) };
  } catch {
    return { timedOut: false, rawErr: (r.stderr || r.stdout || "unknown wasm worker error").trim() };
  }
}
