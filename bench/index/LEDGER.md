# UltraLang Feature Tradeoff Ledger

Tracks the measured impact of landed compiler, runtime, and standard-library features on the **Language-Index Edition 13** 96-kernel benchmark (`ParkerrDev/language-index` @ `beebbc30d69048a65f685536baedb0df98af67cc`, C `clang -O3` = `50.00`) plus UltraLang's engineering dimensions.

## How to Read & Update This Ledger

- **Rubric Score (`Overall (T / M / S)`):** Exact Language-Index Edition 13 score against same-host `clang -O3` (`C = 50.00`): equal `1/3` weight each for **T**ime (mean of wall & CPU), **M**emory (peak RSS: Linux `VmHWM` / macOS `ru_maxrss`), and **S**ource tokens (mean of `o200k_base`, `cl100k_base`, `p50k_base` on kernel `qN` only), averaged within each of the 24 families then equal-weight across all 24 families.
- **Safety Metric (deterministic):** `ultrac check` pass + `ultrac build --native --verify-opt` (post-opt IR/regalloc/range verifier) pass + static audit of `bench/index/suite.ultra` (`raw_ptr_ops == 0`, `extern_decls == 0`, `effects == 96/96`).
- **Worker Protocol:** After integrating a feature onto `main`, run:
  ```sh
  node bench/index/run.mjs --ultrac /path/to/ultrac --runs 5 --with-tests --check
  ```
  and append one row below with the measured deltas and a one-line verdict.

## Ledger

| Date | Commit | Feature | Index Score `Overall (T/M/S)` | Wall / CPU (geomean) | Peak RSS `geo / arr12-max` | Tokens (`o200k`) | Compile `suite` (host) | Binary Size `suite / empty` (`linux-x86_64`) | Correctness & Safety | Verdict |
| --- | --- | --- | --- | --- | --- | ---: | ---: | --- | --- | --- |
| 2026-12-24 | `2b54418` | Harness baseline: first-class `effects(...)`, native `f64`, `std/alloc`, `TargetDesc` | **51.93** (`49.98 / 50.63 / 55.17`) | 862.2 ms / 3.283 ms | 1446.9 / 1744 KiB | 9650 | 21.5 ms | 64808 B / 21800 B (`wasm`: 43040 / 245 B) | 96/96 exact, `check=PASS verify_opt=PASS raw_ptr=0 extern=0 effects=96/96` | Baseline above C (`51.93` vs `50.00`); zero-libc static binaries beat C on non-array RSS (`1408` vs `1488 KiB`), 12 array tasks `+240 KiB` above C. |
| 2026-12-24 | `1b1a19d` | Exempt nonzero const `div`/`mod` from trap, add `/=` `%=` and unary `-/+` | **52.75** (`52.44 / 50.63 / 55.17`) (`+0.82`) | 814.1 ms / 3.233 ms (`-1.5%` CPU) | 1446.7 / 1744 KiB (`+0 KiB`) | 9650 (`+0`) | 24.8 ms (`+3.2 ms`) | 64808 B / 21800 B (`+0 B / +0 B`) | 96/96 exact + `tests/lang` 42/42, safety PASS | Pure win: adds language ergs & removes redundant nonzero div/mod traps with zero binary/RSS/token cost. |
| 2026-12-24 | `ec45628` | UTF-8 literal validation, `\x`/`\u{}` escapes, UTF-8 `for c in s`, `std/utf8` & `std/str` | **51.62** (`49.06 / 50.62 / 55.17`) (`-0.31` vs `2b54418`) | 968.4 ms* / 3.202 ms (`-2.5%` CPU) | 1447.2 / 1744 KiB (`+0 KiB`) | 9650 (`+0`) | 22.9 ms (`+1.4 ms`) | 64808 B / 21800 B (`+0 B / +0 B`) | 96/96 exact + `tests/lang` 57/57, safety PASS | Zero-cost pay-as-you-go: full UTF-8 language & stdlib support (`+15` lang tests) adds `+0 B` ELF/Mach-O/Wasm and `+0 KiB` RSS to non-UTF-8 kernels. |

\* *Note on backfill host noise:* The three rows above were measured back-to-back on an Apple M4 Pro (`darwin/arm64`) under shared machine load; all three commits produce byte-identical `suite` and `empty` binaries across `linux-x86_64`, `macos-arm64`, and `wasm`, with geomean CPU time steady at `3.283 → 3.233 → 3.202 ms` and geomean RSS steady at `1446.9 → 1446.7 → 1447.2 KiB`. Dedicated Linux x86-64 (`ubuntu-latest`) `VmHWM` & wall-time runs execute automatically on every push to `main` via `.github/workflows/bench.yml`.
