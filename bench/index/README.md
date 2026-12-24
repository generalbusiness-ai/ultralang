# Language-Index Benchmark & Regression Harness (`bench/index/`)

In-repo benchmark and opt-in regression gate tracking the **96-kernel, 24-family** workload from [`ParkerrDev/language-index`](https://github.com/ParkerrDev/language-index) (pinned at upstream commit `beebbc30d69048a65f685536baedb0df98af67cc`, `evaluation/matched/catalogue/ultra.py` + `evaluation/matched/cases.py` + `evaluation/field/cases.py`).

## Files

| Path | Purpose |
| --- | --- |
| `suite.ultra` | All 96 kernels (`fn q0`..`fn q95`) + shared `run`/`main` driver, algorithmically identical to upstream `ultra.py`, updated to first-class `fn ... effects(...)` for current `main` |
| `empty.ultra` | Minimal `io main () effects(pure)` binary for tracking the Linux x86-64 ELF / native floor |
| `cases.json` | All 96 tasks, family assignments, `uses_array` markers (12 `array i64 257` tasks), and all 40 canonical `(input, expected)` pairs per task |
| `run.mjs` | Zero-dependency Node.js runner: cross-builds `linux-x86_64`, `macos-arm64`, and `wasm`; runs 160-input batches (`40 × 4`) `N` times natively; verifies all 15,360 outputs; measures wall/CPU/peak RSS/binary sizes/tokens; writes `results/<sha>.{json,md}`; optional `--check` regression gate |
| `baseline.json` | Committed baseline measurements and explicit regression budgets |
| `results/<sha>.{md,json}` | Rendered per-family, 12-array-task, and per-task reports |

## How This Maps to `language-index.parkerhunt.me` Scoring

Upstream `evaluation/matched/score.py` scores every task against C across **6 costs** in **3 equal-weight categories**:

1. **Time (1/3):** mean of wall-time and CPU-time scores (`100 * c / (c + x)`), measured on 160-input batches (`40 cases × 4 copies`) on Linux x86-64.
2. **Memory (1/3):** peak RSS (`VmHWM` on Linux; `ru_maxrss` via `/usr/bin/time -l` on macOS or `/usr/bin/time -v` on Linux here). The **12 `array i64 257` tasks** (`lis`, `coins`, `edit`, `insertion`, `select_k`, `components`, `reach`, `max_degree`, `partition`, `unique`, `mode`, `collisions`) are tracked explicitly because each allocates a 2,064 B array per input (160 × 2,064 B ≈ +322 KiB if not reclaimed per call).
3. **Source tokens (1/3):** mean of `o200k_base`, `cl100k_base`, and `p50k_base` tiktoken counts of each kernel function. `run.mjs` uses exact `gpt-tokenizer` encoders when installed in `evals/node_modules` (`(cd evals && bun install)`) and falls back to a documented regex approximation otherwise.

Binary sizes (`suite.ultra` and `empty.ultra` for `linux-x86_64`, `macos-arm64`, and `wasm`) are also recorded every run to track dead-stripping and runtime bloat.

## Reproducing & Running the Opt-In Regression Gate

First build an up-to-date `ultrac` (or pass any verified S2/S3 `ultrac` via `--ultrac` / `ULTRA_ULTRAC`):

```sh
# Run benchmark and emit bench/index/results/<sha>.{json,md}
node bench/index/run.mjs --ultrac /path/to/ultrac --runs 5

# Run the opt-in regression gate against bench/index/baseline.json (no files written)
node bench/index/run.mjs --ultrac /path/to/ultrac --runs 5 --check --no-write

# Exact tiktoken counts (optional; installs gpt-tokenizer in gitignored evals/node_modules)
(cd evals && bun install)
node bench/index/run.mjs --ultrac /path/to/ultrac --runs 5 --check
```

### Regression Gate Criteria (`--check`)

Exits non-zero if any of the following fail:

1. **Correctness:** any of the 96 × 160 = 15,360 outputs differs from `cases.json`.
2. **Array-task RSS budget:** any of the 12 `array i64 257` tasks exceeds `budgets.array_task_rss_kib` (on matching host OS).
3. **Empty Linux x86-64 ELF budget:** `empty.ultra` compiled for `linux-x86_64` exceeds `budgets.empty_linux_elf_bytes`.
4. **Wall-time regression:** total median wall time across all 96 tasks regresses **> 10%** vs `baseline.json` on the same machine (`platform`/`arch`/`cpu` match; skipped with a notice on different hardware).

To refresh `baseline.json` after an intentional compiler improvement:

```sh
node bench/index/run.mjs --ultrac /path/to/ultrac --runs 5 --update-baseline
```
