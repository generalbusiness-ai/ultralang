# UltraLang Language-Index Benchmark Suite (Edition 13 Rubric)

In-repo benchmark, **Language-Index Edition 13** scorer, and CI regression gate derived from `ParkerrDev/language-index` (`language-index.parkerhunt.me`), pinned at upstream commit **`beebbc30d69048a65f685536baedb0df98af67cc`**.

## What Is Measured

- **96 kernels across 24 families** (`bench/index/suite.ultra`), ported from upstream `evaluation/matched/catalogue/ultra.py` to current UltraLang syntax (`fn qN (...) effects(...)`, no legacy `io`).
- **40 canonical inputs × 4 copies = 160 inputs per task** (`bench/index/cases.json`, 15,360 verified outputs total), deterministically shuffled per task.
- **Edition 13 Rubric Score (`bench/index/score.mjs` + `bench/index/c-reference.json`):**
  - Builds and runs the pinned upstream C suite (`clang -O3`, identical 160-input batches, identical `wait4`/`clock_gettime` + Linux `VmHWM` measurement) on the **same host** to obtain C's baseline cost `c` per task.
  - Per task, scores each raw cost `x` against C's cost `c` via **`100 * c / (c + x)`** (so C = `50.00`; higher is better).
  - Three equal-weight (`1/3` each) dimensions:
    1. **Time (`1/3`):** arithmetic mean of wall-clock (`CLOCK_MONOTONIC`) and CPU-time (`wait4` `ru_utime + ru_stime`) scores.
    2. **Memory (`1/3`):** peak RSS (`max(VmHWM, ru_maxrss)` via `ptrace /proc/PID/status` on Linux x86-64; `wait4 ru_maxrss` elsewhere).
    3. **Source tokens (`1/3`):** arithmetic mean of `o200k_base`, `cl100k_base`, and `p50k_base` token counts on kernel `qN` only (excluding harness/main).
  - Aggregates by arithmetic mean within each of the 24 families, then equal-weight arithmetic mean across all 24 families.
  - **Startup** (`bench/index/empty.ultra` vs C `int main(void) { return 0; }`) is measured and reported unscored.
- **Extra Engineering Dimensions (reported & gated):**
  - **Compile time:** warm median of 7 builds (after 2 warmups) of `suite.ultra` per target (`linux-x86_64`, `macos-arm64`, `wasm`).
  - **Binary sizes & SHA-256s:** `suite.ultra` and `empty.ultra` sizes and deterministic SHA-256 digests across `linux-x86_64`, `macos-arm64`, and `wasm` (identifies bit-identical codegen vs baseline).
  - **Host load average:** recorded at start and end of every run (`os.loadavg()`) in JSON and Markdown so humans and gates can distinguish real regressions from host contention.
  - **Correctness:** 96/96 exact outputs (15,360/15,360) plus `ultrac test --native tests/lang` when `--with-tests` is passed.
  - **Safety (deterministic):** `ultrac check` pass + `ultrac build --native --verify-opt` (post-opt IR/regalloc/range verifier) pass + static audit (`raw_ptr_ops == 0`, `extern_decls == 0`, explicit `effects(...)` on `96/96` kernels).

## Files

| File | Purpose |
| --- | --- |
| `suite.ultra` | 96-kernel single-file benchmark suite with CLI batch dispatcher (`fn q0`–`fn q95`, `fn main`) |
| `empty.ultra` | Empty `fn main() -> i64` program for startup & binary-size floor tracking |
| `cases.json` | 96 tasks × 40 canonical `(input, expected)` pairs + family/array metadata |
| `c-reference.json` | Pinned upstream C suite + empty C program + `-O3` flags + C per-task token counts (`o200k`/`cl100k`/`p50k`) |
| `score.mjs` | Same-host C builder (`gcc -O3` / `clang -O3`), `wait4`/`VmHWM` meter, Edition 13 rubric formula, and safety audit |
| `RUBRIC.md` | Auditable Edition 13 rubric specification, upstream commit/URLs, weights & golden-archive verification |
| `run.mjs` | Benchmark runner, Markdown/JSON reporter, and `--check` regression gate |
| `baseline.json` | Full reference measurement + budgets |
| `score-baseline.json` | Compact committed rubric score & per-host baseline used by CI |
| `results/<sha>.{json,md}` | Per-commit standalone benchmark snapshots (rubric score + compile time, binary size, correctness, safety) |

## Running Locally

```sh
# Standard run + Edition 13 score (writes bench/index/results/<sha>.{json,md})
node bench/index/run.mjs --ultrac /path/to/ultrac --runs 5

# Full regression gate (including tests/lang)
node bench/index/run.mjs --ultrac /path/to/ultrac --runs 5 --with-tests --check

# Exact tiktoken counts (if evals/node_modules/gpt-tokenizer is installed elsewhere)
GPT_TOKENIZER_DIR=/path/to/gpt-tokenizer \
  node bench/index/run.mjs --ultrac /path/to/ultrac --runs 5 --check

# Allow an intentional kernel token count increase with a stated reason
node bench/index/run.mjs --ultrac /path/to/ultrac --runs 5 --check \
  --allow-token-delta "explicit reason for source change"

# Intentionally update baseline.json and score-baseline.json
node bench/index/run.mjs --ultrac /path/to/ultrac --runs 5 --with-tests --update-baseline
```

## CI Workflow (`.github/workflows/bench.yml`)

Runs automatically on every `push` to `main` (and `workflow_dispatch`) on `ubuntu-latest` (Linux x86-64):

1. Enforces `tools/ultraboot/ci/check-source.sh`.
2. Bootstraps a self-hosted S2 `ultrac` from the authenticated S0 seed (`tools/ultraboot/ci/fetch-seed.sh`).
3. Runs `bench/index/run.mjs --runs 5 --with-tests --ci --check` with exact `gpt-tokenizer@4.1.2` and same-host `clang -O3`.
4. Writes the Edition 13 score table, host load average, binary bit-identity status, per-family breakdown, 12 array-task RSS watchlist, compile time, binary sizes, tokens, correctness, safety summary, and any advisory timing warnings to `$GITHUB_STEP_SUMMARY`.
5. Uploads the raw JSON and Markdown reports as workflow artifacts (`retention-days: 30`).
6. **Hard gates (always fail on CI and local `--check` — 100% deterministic):**
   - Any correctness mismatch (`< 96/96` or `tests/lang` failure)
   - Any safety failure (`ultrac check`, `--verify-opt`, raw ptr ops, extern decls)
   - Any of the 12 `array i64 257` tasks exceeding the tightened platform RSS budget (`1504 KiB` Linux `VmHWM` / `1504 KiB` macOS `ru_maxrss`)
   - 96-task geomean peak RSS exceeding the platform budget (`1472 KiB` Linux / `1504 KiB` macOS)
   - `empty.ultra` or `suite.ultra` Linux x86-64 ELF exceeding committed size budgets
   - Kernel `o200k_base` token count increasing without `--allow-token-delta "<reason>"`
7. **Timing / compile / rubric-score gates (noise-robust):**
   - **On CI (`--ci` or `CI=true`):** advisory only — prints warnings in logs and `$GITHUB_STEP_SUMMARY` with the runner's load average without failing on shared-runner CPU noise.
   - **On local `--check`:** keeps the **10% hard gate** on same-machine wall time and warm compile time (and `min_rubric_score` floor) when the host is quiet (`load1m <= max(2.0, cpus * 0.5)`) and the host `suite` binary changed. If the host `suite` binary is bit-identical to baseline (`sha256` match) or the host is busy, timing deltas are marked no-op / inconclusive (advisory) rather than false-failing (override with `--strict-timing`).

## Checking Integrations

After landing a feature onto `main`, you can run the regression gate locally against the freshly bootstrapped S2 `ultrac` (CI also runs this automatically on every push to `main` and publishes the full standalone Markdown table to `$GITHUB_STEP_SUMMARY`):

```sh
node bench/index/run.mjs --ultrac /path/to/ultrac --runs 5 --with-tests --check
```

Only run `--update-baseline` when an intentional improvement lowers budgets or establishes a new host baseline (and note the change in the commit message).
