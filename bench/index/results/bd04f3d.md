# UltraLang Language-Index Benchmark (bd04f3d)

- **Commit:** `bd04f3d9080add6c54286aefaffd5441d71880c1`
- **Generated:** 2026-12-24T15:14:55.531Z
- **Host:** darwin/arm64 (Apple M4 Pro, 12 CPUs, Node v26.14.0)
- **Host load avg (1m/5m/15m):** start `5.72 / 5.56 / 9.02` → end `6.37 / 5.71 / 9.03` (busy — timing advisory; quiet threshold <= 6)
- **Upstream suite:** `ParkerrDev/language-index` @ `beebbc30d69048a65f685536baedb0df98af67cc` (96 tasks, 24 families, 160 inputs/task, 5 runs)
- **Rubric C baseline:** same-host (gcc -O3; Apple clang version 21.0.0 (clang-2100.5.3.3))
- **Tokenizer:** approx (regex chunks; run `(cd evals && bun install)` for exact tiktoken)
- **RSS method:** macOS wait4 ru_maxrss
- **Host `suite` binary vs baseline (`3d8619a`):** changed (`c2bceddaf000`)

## Gate Verdict & Advisories

- **Status:** PASS (mode: `local`, timing policy: busy local host: loadavg 1m=6.37 > 6 (inconclusive/advisory))

## Edition 13 Rubric Score (C = 50.00)

| Dimension | Score | vs Baseline |
| --- | ---: | ---: |
| **Index Score (overall)** | **52.37** | -0.41 |
| Time (1/3: wall + CPU) | 52.85 | +0.96 |
| Memory (1/3: peak RSS) | 51.10 | 0.00 |
| Source Tokens (1/3: o200k/cl100k/p50k) | 53.16 | -2.20 |

## Engineering Dimensions & Tradeoffs

| Metric | Value | vs Baseline |
| --- | ---: | ---: |
| Correctness | 96/96 (15,360 outputs) | exact |
| Safety | `check=PASS verify_opt=PASS raw_ptr=0 extern=0 effects=96/96` | checked |
| Total wall time (sum of 96 medians) | 267.08 ms | 0.328x |
| Geomean wall / CPU per task | 2.766 ms / 1.344 ms | 0.341x wall |
| Startup (unscored: `empty` vs C) | 2.381 ms (1408 KiB) vs 3.469 ms (1424 KiB) | unscored |
| Geomean peak RSS (all 96) | 1426.0 KiB | 1.000x |
| Max peak RSS (12 array tasks) | 1440 KiB | 1.000x |
| Kernel tokens (o200k / cl100k / p50k) | 10387 / 10387 / 10387 | 1.083x (+797) |
| Compile time `suite.ultra` (linux-x86_64 / macos-arm64 / wasm) | 11.3 / 11.3 / 11.4 ms | 0.506x (host) |
| `suite.ultra` size (linux-x86_64 / macos-arm64 / wasm) | 46944 B / 51762 B / 42508 B | 1.016x (ELF) |
| `empty.ultra` size (linux-x86_64 / macos-arm64 / wasm) | 776 B / 16722 B / 247 B | 1.000x (ELF) |

## Per-Family Breakdown (24 Families)

| Family | Tasks | Index | Time | Mem | Source | Geomean Wall (ms) | Geomean RSS (KiB) | Geomean o200k |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Number theory | 6 | 52.46 | 53.16 | 51.10 | 53.13 | 2.698 | 1424.0 | 85.8 |
| Recurrences | 6 | 52.73 | 55.22 | 51.10 | 51.87 | 2.925 | 1424.0 | 73.9 |
| Text | 6 | 52.02 | 49.90 | 51.09 | 55.06 | 2.851 | 1434.6 | 96.1 |
| Validation | 6 | 52.47 | 52.43 | 51.09 | 53.88 | 2.729 | 1434.6 | 132.8 |
| Signals | 6 | 51.89 | 50.40 | 51.10 | 54.18 | 2.619 | 1426.7 | 115.6 |
| Subarrays | 6 | 52.39 | 50.62 | 51.10 | 55.46 | 2.600 | 1426.7 | 115.8 |
| Strings | 6 | 52.32 | 52.09 | 51.10 | 53.77 | 2.684 | 1426.7 | 130.6 |
| Dynamic programming | 6 | 50.05 | 46.68 | 51.10 | 52.37 | 3.124 | 1426.7 | 162.4 |
| Checksums | 3 | 51.28 | 51.71 | 51.10 | 51.04 | 2.619 | 1424.0 | 96.0 |
| Bit operations | 3 | 51.83 | 51.02 | 51.10 | 53.38 | 2.640 | 1424.0 | 60.0 |
| Ordering | 3 | 49.58 | 45.23 | 51.10 | 52.42 | 3.354 | 1424.0 | 138.4 |
| Search | 3 | 50.38 | 47.39 | 51.10 | 52.65 | 2.907 | 1424.0 | 85.5 |
| Geometry | 3 | 50.03 | 46.19 | 51.10 | 52.80 | 3.185 | 1424.0 | 120.2 |
| Finance | 3 | 51.09 | 48.61 | 51.10 | 53.55 | 2.756 | 1424.0 | 87.2 |
| Graphs | 3 | 51.27 | 50.84 | 51.10 | 51.86 | 2.594 | 1424.0 | 163.6 |
| Scheduling | 3 | 52.05 | 49.74 | 51.10 | 55.30 | 2.710 | 1424.0 | 91.5 |
| Statistics | 3 | 51.65 | 50.89 | 51.10 | 52.97 | 2.919 | 1424.0 | 83.4 |
| Encoding | 3 | 52.90 | 53.86 | 51.10 | 53.73 | 2.611 | 1424.0 | 83.3 |
| Combinatorics | 3 | 52.26 | 55.86 | 51.10 | 49.83 | 2.759 | 1424.0 | 90.0 |
| Modular arithmetic | 3 | 53.50 | 56.75 | 51.10 | 52.65 | 2.766 | 1424.0 | 57.2 |
| Letters | 3 | 52.86 | 54.40 | 51.10 | 53.07 | 2.696 | 1424.0 | 93.3 |
| State machines | 3 | 54.53 | 56.09 | 51.10 | 56.40 | 2.693 | 1424.0 | 86.2 |
| Filtering | 3 | 57.44 | 68.86 | 51.10 | 52.36 | 2.516 | 1424.0 | 88.7 |
| Histograms | 3 | 57.85 | 70.36 | 51.10 | 52.09 | 2.531 | 1424.0 | 142.8 |

## 12 `array i64 257` Tasks (RSS Watchlist)

| # | Task | Family | Wall (ms) | CPU (ms) | Peak RSS (KiB) | vs Base RSS | C RSS (KiB) | Index | Tokens (o200k) |
| ---: | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 42 | `lis` | Dynamic programming | 3.338 | 1.654 | 1424 | +0 KiB | 1488 | 50.21 | 161 |
| 44 | `coins` | Dynamic programming | 2.810 | 1.359 | 1424 | +0 KiB | 1488 | 49.39 | 182 |
| 47 | `edit` | Dynamic programming | 2.829 | 1.663 | 1440 | +0 KiB | 1504 | 51.16 | 282 |
| 54 | `insertion` | Ordering | 2.842 | 1.422 | 1424 | +0 KiB | 1488 | 49.80 | 167 |
| 56 | `select_k` | Ordering | 3.125 | 1.475 | 1424 | +0 KiB | 1488 | 49.96 | 162 |
| 66 | `components` | Graphs | 2.629 | 1.299 | 1424 | +0 KiB | 1488 | 50.82 | 189 |
| 67 | `reach` | Graphs | 2.612 | 1.214 | 1424 | +0 KiB | 1488 | 51.92 | 161 |
| 68 | `max_degree` | Graphs | 2.542 | 1.200 | 1424 | +0 KiB | 1488 | 51.05 | 144 |
| 80 | `partition` | Combinatorics | 2.954 | 1.647 | 1424 | +0 KiB | 1488 | 52.44 | 145 |
| 93 | `unique` | Histograms | 2.553 | 1.332 | 1424 | +0 KiB | 1488 | 57.51 | 134 |
| 94 | `mode` | Histograms | 2.625 | 1.341 | 1424 | +0 KiB | 1488 | 58.49 | 166 |
| 95 | `collisions` | Histograms | 2.418 | 1.224 | 1424 | +0 KiB | 1488 | 57.55 | 131 |
