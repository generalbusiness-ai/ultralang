# UltraLang Reproducible Eval Harness (`./evals`)

Self-contained, reproducible evaluation suites for testing LLMs (tiny on-device 1B–4B browser models, local Ollama/vLLM/LM Studio/`llama-server` models, Cloudflare Workers AI, or `pi` providers) on real UltraLang tasks with live `ultra check`, `ultra test`, `checker.wasm`, and `ultrac_compiler.wasm` verification.

## Quickstart

### From `evals/`
```sh
cd evals
bun run evals list
bun run evals browser-llm qwen2.5-coder:1.5b --base-url http://127.0.0.1:11434/v1
bun run evals modules @cf/deepseek-ai/deepseek-v4.1-flash-1214
bun run evals all qwen2.5-coder:3b --base-url http://127.0.0.1:11434/v1
```

### From repository root
```sh
bun evals/run.ts list
bun evals/run.ts browser-llm qwen2.5-coder:1.5b --base-url http://127.0.0.1:11434/v1
bun evals/run.ts modules @cf/deepseek-ai/deepseek-v4.1-flash-1214
bun evals/run.ts all @cf/deepseek-ai/deepseek-v4.1-flash-1214
```

## Suites

1. **`browser-llm`** (`evals/suites/browser-llm.ts`) — **5 real playground tasks** using a `<= 500`-token micro-spec (`473–499` tokens across Llama/Qwen/Gemma tokenizers) in a 4K-token context budget, measuring **Pass@1 vs Pass@3** with live `ultra check`, `lib/std/checker.ultra` (`checker.wasm`), and `lib/compiler/lib.ultra` (`ultrac_compiler.wasm`) → `WebAssembly.instantiate()`:
   - `T1_collatz_steps` — `fn collatz_steps (n:i64) effects(pure)` compiled to WASM & live-executed (`27→111`, `1→0`, `6→8`, + hidden cases)
   - `T2_count_primes` — `fn count_primes (limit:i64) effects(trap)` compiled to WASM & live-executed (`100→25`, `10→4`, + hidden cases)
   - `T3_spock_door_lock` — `state DoorLock` verified by `checker.wasm` (`exhaustive:true`, `>= 3` states) + native transition behavior tests
   - `T4_spock_bug_repair` — Repair buggy `AuthProto` from exact Spock counterexample `init -> SKIP_AUTH -> ACCESS_SECRET`
   - `T5_sum_digits_bytes` — `fn sum_digits (n:i64) effects(read,write,alloc,trap)` using `bytes_new` + `bytes_push_i64` compiled LIVE by `ultrac_compiler.wasm`
2. **`modules`** (`evals/suites/modules.ts`) — **3 hierarchical module tasks** testing `lib.ultra` library directories, zero-token `_private` collision-freedom, `use ... as alias`, explicit `export` whitelists, and diamond import deduplication (`ultra check`, `ultra test`, `ultra run`, plus automated negative privacy enforcement checks).
3. **`all`** — Runs every suite and prints a combined Markdown table + writes gitignored JSON output to `evals/results/`.

## Supported Backends

| Backend | How to Invoke |
| --- | --- |
| **Local OpenAI-compatible** (Ollama, vLLM, LM Studio, `llama-server`) | `--base-url http://127.0.0.1:11434/v1` (or `EVAL_BASE_URL=...`) + optional `--api-key` |
| **Direct Local GGUF** (`llama-server` on PATH) | Pass a `.gguf` path as `<model>` or `--gguf /path/to/model.gguf` (auto-starts `-c 4096 -ngl 99` and cleans up) |
| **Cloudflare Workers AI** | Export `CF_ACCOUNT_ID` and `CF_API_TOKEN`, then pass any `@cf/...` model ID |
| **`pi` CLI provider** | Default fallback when no `--base-url` / `CF_API_TOKEN` is set (`--provider opencode-cf`) |

### Useful Flags
- `--turns <N>` — Max attempts per task (default: `3`, reporting both Pass@1 and Pass@3)
- `--repair-mode <v1|v2>` — `v2` (default) escalates repair temperature (`0.0 → 0.35 → 0.50`) + `<1 ms` generic hints to escape tiny-LLM greedy echo loops; `v1` holds `temp=0.0`
- `--tasks <id1,id2>` — Run a subset of task IDs
- `--ultra-bin <path>` — Path to `ultra` / `ultrac` CLI (auto-detects `ULTRA_BIN`, `ULTRAC_BIN`, or `PATH`)
- `--wasm-dir <path>` — Directory containing or caching `checker.wasm` and `ultrac_compiler.wasm` (defaults to `evals/.cache/`, auto-built from `lib/std/checker.ultra` and `lib/compiler/lib.ultra` via `ultrac` if available)

## Reference Browser-LLM Benchmark Results (2026-12-19, 4K Context, Q4_K_M)

| Model | Params / Size | V1 Pass@1 | V1 Pass@3 | V2 Pass@3 | Tasks `[T1 T2 T3 T4 T5]` | Avg Lat | Avg WASM |
| --- | :---: | :---: | :---: | :---: | :---: | ---: | ---: |
| **Gemma-3-1B-it (Q4_K_M)** | 1.0B / 806 MB | 0/5 (0%) | 0/5 (0%) | 0/5 (0%) | `F  F  F  F  F` | 5,193 ms | 5.5 ms |
| **Llama-3.2-1B-Instruct (Q4_K_M)** | 1.2B / 808 MB | 0/5 (0%) | 0/5 (0%) | — | `F  F  F  F  F` | 8,013 ms | 6.8 ms |
| **Qwen2.5-Coder-1.5B (Q4_K_M)** | **1.5B / 1.12 GB** | **4/5 (80%)** | **4/5 (80%)** | **4/5 (80%)** | `P1 P1 P1 F  P1` | **2,283 ms** | **12.0 ms** |
| **Llama-3.2-3B-Instruct (Q4_K_M)** | 3.2B / 1.93 GB | 2/5 (40%) | 2/5 (40%) | 2/5 (40%) | `P1 F  P1 F  F` | 6,624 ms | 6.7 ms |
| **Qwen2.5-Coder-3B (Q4_K_M)** | **3.1B / 2.10 GB** | 3/5 (60%) | 3/5 (60%) | **4/5 (80%)** | `P1 F  P1 P2 P1` | **4,792 ms** | **15.4 ms** |
| **Gemma-3-4B-it (Q4_K_M)** | 4.0B / 2.49 GB | 2/5 (40%) | 2/5 (40%) | 2/5 (40%) | `F  F  P1 P1 F` | 10,330 ms | 15.7 ms |
| *Gemini-2.5-Flash-Lite (Cloud)* | *Cloud API* | *4/5 (80%)* | *4/5 (80%)* | — | `P1 F  P1 P1 P1` | *2,295 ms* | *7.0 ms* |
| *DeepSeek-v4.1-Flash (Cloud Ref)* | *Cloud API* | *5/5 (100%)* | *5/5 (100%)* | — | `P1 P1 P1 P1 P1` | *4,101 ms* | *6.2 ms* |

## Token Usage Evaluator (`evals/token-eval.ts`, Exact `o200k_base`)

Zero-Python, zero-Rust, zero-C Bun/TypeScript evaluator measuring exact `o200k_base` token counts across the entire `.ultra` repository corpus and the 5-task canonical agent suite (`evals/token-tasks/`) on every RFD0020 language phase (`A -> E`).

```sh
# Install gpt-tokenizer once (pure JS, bit-exact with tiktoken:o200k_base)
(cd evals && bun install)

# Full repo + canonical agent-task report (~2.3s)
bun evals/token-eval.ts

# Compare current tree against the v0.88.0 baseline (default when --compare omits path)
bun evals/token-eval.ts --compare evals/token-baseline-v0.88.0.json

# CI regression gate (exit 1 if canonical tasks or same-file corpus tokens grow > 2%)
bun evals/token-eval.ts --compare evals/token-baseline-v0.88.0.json --fail-on-regression 2

# Emit or save raw JSON snapshot
bun evals/token-eval.ts --out /tmp/phase-a-tokens.json
bun evals/token-eval.ts --json
```

Baselines recorded at `evals/token-baseline-v0.88.0.json` (current `v0.88.0` release: UI parity across SW/Metal/Vulkan/WebGPU/Canvas 2D, Kit 2.0, GPU Slice 3a 2D/3D grids & 17 math intrinsics, Perf Rounds #6–#7, Adversarial Rounds 5–10, and 32-asset zero-config packaging; default `--compare` target), `evals/token-baseline-v0.87.0.json` (historical `v0.87.0` snapshot), `evals/token-baseline-v0.86.0.json` (historical post-GPU-backends snapshot), `evals/token-baseline-v0.85.0.json` (historical pre-GPU snapshot), and `evals/token-baseline-v0.84.0.json` (`36dfc4c4`, historical pre-migration snapshot).
