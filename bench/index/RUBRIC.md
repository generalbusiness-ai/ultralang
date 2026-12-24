# Language-Index Edition 13 Rubric Specification & Audit

This document pins the exact scoring rubric used in `bench/index/score.mjs` and `bench/index/run.mjs` against the upstream **Language Index** repository (`https://github.com/ParkerrDev/language-index`, `https://language-index.parkerhunt.me`).

## Upstream Provenance

- **Repository:** `https://github.com/ParkerrDev/language-index`
- **Pinned Commit:** `beebbc30d69048a65f685536baedb0df98af67cc` (**Edition 13**, `score.py` `VERSION = 1`)
- **Authoritative upstream files:**
  - Scoring formula & family aggregation: [`evaluation/matched/score.py`](https://github.com/ParkerrDev/language-index/blob/beebbc30d69048a65f685536baedb0df98af67cc/evaluation/matched/score.py)
  - Trial folding & family definitions: [`evaluation/matched/analysis.py`](https://github.com/ParkerrDev/language-index/blob/beebbc30d69048a65f685536baedb0df98af67cc/evaluation/matched/analysis.py)
  - Token counting (`o200k_base`, `cl100k_base`, `p50k_base`): [`evaluation/matched/tokens.py`](https://github.com/ParkerrDev/language-index/blob/beebbc30d69048a65f685536baedb0df98af67cc/evaluation/matched/tokens.py)
  - C reference build (`gcc -O3 Suite.c -o suite`): [`evaluation/matched/build.py`](https://github.com/ParkerrDev/language-index/blob/beebbc30d69048a65f685536baedb0df98af67cc/evaluation/matched/build.py)
  - Trial harness (`COPIES = 4`, `peak` per trial): [`evaluation/matched/run.py`](https://github.com/ParkerrDev/language-index/blob/beebbc30d69048a65f685536baedb0df98af67cc/evaluation/matched/run.py)
  - Timing & Linux `VmHWM` meters: [`evaluation/observe/meter.c`](https://github.com/ParkerrDev/language-index/blob/beebbc30d69048a65f685536baedb0df98af67cc/evaluation/observe/meter.c), [`evaluation/observe/peak.c`](https://github.com/ParkerrDev/language-index/blob/beebbc30d69048a65f685536baedb0df98af67cc/evaluation/observe/peak.c)
  - Edition notes: [`evaluation/matched/edition13.md`](https://github.com/ParkerrDev/language-index/blob/beebbc30d69048a65f685536baedb0df98af67cc/evaluation/matched/edition13.md)

## Exact Rubric Formula

Every score is computed strictly against the same-host C reference (`C = 50.00`); no other languages are needed or affect UltraLang's score.

1. **Per-task raw costs (6 strictly positive numbers):**
   - `x = [wall, cpu, rss_kib, o200k_base, cl100k_base, p50k_base]`
   - `c = [c_wall, c_cpu, c_rss_kib, c_o200k_base, c_cl100k_base, c_p50k_base]`
2. **Per-cost normalization (no caps/floors, scale-invariant):**
   - `point[i] = 100 * c[i] / (c[i] + x[i])`
   - Equal to C = `50.00`; half of C's cost = `66.67`; twice C's cost = `33.33`.
   - Missing or non-positive measures invalidate the program (weights are never renormalized).
3. **Dimensions & exact weights:**
   - **Time (`1/3`):** `fmean(wall_pt, cpu_pt)` (`1/6` wall clock via `CLOCK_MONOTONIC`, `1/6` CPU time via `wait4` `ru_utime + ru_stime`)
   - **Memory (`1/3`):** `rss_pt` (peak resident KiB: on Linux x86-64 `max(VmHWM, ru_maxrss)` via `-nostdlib` `ptrace` launcher reading `/proc/<pid>/status` at exit, sampled once per measured trial; on macOS `wait4 ru_maxrss`)
   - **Source (`1/3`):** `fmean(o200k_pt, cl100k_pt, p50k_pt)` (`1/9` each tokenizer, counted on kernel `qN` only excluding driver/`main`)
   - **Program Index:** `fmean(time_score, memory_score, source_score)`
4. **Aggregation:**
   - Arithmetic mean (`fmean`) across tasks within each of the **24 families** (8 families × 6 tasks + 16 families × 3 tasks = 96 tasks).
   - Equal-weight arithmetic mean (`fmean`) across all **24 families**.
   - Rounded to 2 decimal places only at display time.
5. **Unscored / extra dimensions (`0%` rubric weight):**
   - **Startup** (`empty.ultra` vs C `int main(void) { return 0; }`): reported separately, unscored (matches upstream).
   - **Compile time, binary size, correctness (`tests/lang`), and safety (`ultrac check` / `--verify-opt` / static audit):** UltraLang's extra engineering dimensions, reported and gated separately without altering the Edition 13 score.

## Verification Against Published Edition 13 Archive

Feeding upstream's published Edition 13 run (`data/runs/20261224T040449340009Z.json.gz`, Ultra `0.83.0` vs GCC 16.2.1 `-O3` on Linux x86-64) directly into `bench/index/score.mjs` (`computeEdition13Rubric`) reproduces upstream `score.py` with **0.00 discrepancy**:

- **Overall `[Index, Time, Memory, Source]`:** `[69.37, 56.87, 94.24, 57.01]` (exact match)
- **All 24 families (96 numbers):** `0` diffs
- **All 96 tasks (384 numbers):** `0` diffs
- **Tokenizer parity (`gpt-tokenizer` vs upstream `tiktoken 0.14.0` `encode_ordinary`):** `0` diffs across all `96 × 3 = 288` task token counts.

## Expected Host & Suite Differences

- **Linux (`ubuntu-latest`) vs macOS (`darwin/arm64`) Memory score:** On Linux x86-64, the `-nostdlib` `VmHWM` launcher resolves UltraLang's zero-libc static binary down to `~82 KiB` vs dynamically-linked `gcc -O3` (`~2,072 KiB`), producing `Memory ≈ 94` and overall `Index ≈ 69–71`. On macOS, `wait4 ru_maxrss` includes ~`1.4 MiB` of OS/dyld process floor for both UltraLang (`1,408 KiB`) and Apple `clang -O3` (`1,488 KiB`), producing `Memory ≈ 51.3` and overall `Index ≈ 52–53`.
- **Kernel source tokens (`9,590` vs upstream Ultra `0.83.0`'s `9,064`):** Upstream's Edition 13 archive predates UltraLang's mandatory `fn qN (...) effects(...)` syntax; current `bench/index/suite.ultra` carries explicit `effects(...)` contracts on all 96 kernels.
- **C compiler:** Prefers `gcc -O3` (matching upstream `evaluation/matched/build.py` on Linux CI) and falls back to `clang -O3` / `cc -O3` (on macOS `/usr/bin/gcc` invokes Apple clang).
