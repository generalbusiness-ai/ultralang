# UltraLang Language-Index Benchmark (53fae9f — published v0.83.0 S0)

- **Commit:** `53fae9faa2dcff69c7b78df326841ebe537624a0` (published `v0.83.0` `macos-arm64` S0 binary compiling pre-`861b3b6` v0.83-syntax `suite.ultra`/`empty.ultra` from `a3320cf`)
- **Generated:** 2026-12-24T14:24:30.316Z
- **Host:** darwin/arm64 (Apple M4 Pro, 12 CPUs, Node v26.14.0)
- **Host load avg (1m/5m/15m):** start `4.52 / 6.23 / 13.47` → end `4.24 / 6.14 / 13.4` (quiet; quiet threshold <= 6)
- **Upstream suite:** `ParkerrDev/language-index` @ `beebbc30d69048a65f685536baedb0df98af67cc` (96 tasks, 24 families, 160 inputs/task, 5 runs)
- **Rubric C baseline:** same-host (gcc -O3; Apple clang version 21.0.0 (clang-2100.5.3.3))
- **Tokenizer:** exact (gpt-tokenizer: o200k_base, cl100k_base, p50k_base)
- **RSS method:** macOS wait4 ru_maxrss
- **Host `suite` binary vs baseline (`3d8619a`):** changed (`bdf374615eef`)

## Edition 13 Rubric Score (C = 50.00)

| Dimension | Score | vs Baseline |
| --- | ---: | ---: |
| **Index Score (overall)** | **51.25** | -1.53 |
| Time (1/3: wall + CPU) | 48.19 | -3.70 |
| Memory (1/3: peak RSS) | 50.38 | -0.72 |
| Source Tokens (1/3: o200k/cl100k/p50k) | 55.17 | -0.19 |

## Engineering Dimensions & Tradeoffs

| Metric | Value | vs Baseline |
| --- | ---: | ---: |
| Correctness | 96/96 (15,360 outputs) | exact |
| Safety | `check=FAIL verify_opt=FAIL raw_ptr=0 extern=0 effects=96/96` | checked |
| Total wall time (sum of 96 medians) | 250.53 ms | 0.308x |
| Geomean wall / CPU per task | 2.599 ms / 1.282 ms | 0.321x wall |
| Startup (unscored: `empty` vs C) | 2.470 ms (1424 KiB) vs 2.658 ms (1424 KiB) | unscored |
| Geomean peak RSS (all 96) | 1460.5 KiB | 1.024x |
| Max peak RSS (12 array tasks) | 1744 KiB | 1.211x |
| Kernel tokens (o200k / cl100k / p50k) | 9650 / 9536 / 9834 | 1.006x (+60) |
| Compile time `suite.ultra` (linux-x86_64 / macos-arm64 / wasm) | 5.5 / 6.5 / 5.8 ms | 0.291x (host) |
| `suite.ultra` size (linux-x86_64 / macos-arm64 / wasm) | 60312 B / 68274 B / 46209 B | 1.305x (ELF) |
| `empty.ultra` size (linux-x86_64 / macos-arm64 / wasm) | 14240 B / 16722 B / 171 B | 18.351x (ELF) |

## Per-Family Breakdown (24 Families)

| Family | Tasks | Index | Time | Mem | Source | Geomean Wall (ms) | Geomean RSS (KiB) | Geomean o200k |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Number theory | 6 | 50.74 | 46.66 | 51.10 | 54.46 | 2.793 | 1424.0 | 78.2 |
| Recurrences | 6 | 50.97 | 48.22 | 51.10 | 53.59 | 2.781 | 1424.0 | 66.9 |
| Text | 6 | 52.45 | 49.64 | 51.28 | 56.42 | 2.518 | 1424.0 | 92.0 |
| Validation | 6 | 51.63 | 47.99 | 51.28 | 55.63 | 2.553 | 1424.0 | 125.7 |
| Signals | 6 | 52.27 | 49.67 | 51.14 | 55.99 | 2.469 | 1424.0 | 106.9 |
| Subarrays | 6 | 51.92 | 48.35 | 51.14 | 56.27 | 2.558 | 1424.0 | 112.8 |
| Strings | 6 | 52.01 | 49.12 | 51.14 | 55.75 | 2.673 | 1424.0 | 119.8 |
| Dynamic programming | 6 | 50.13 | 47.92 | 48.61 | 53.87 | 2.627 | 1575.9 | 152.9 |
| Checksums | 3 | 50.85 | 46.75 | 51.10 | 54.70 | 2.667 | 1424.0 | 83.3 |
| Bit operations | 3 | 51.08 | 48.05 | 51.10 | 54.11 | 2.535 | 1424.0 | 56.5 |
| Ordering | 3 | 49.64 | 47.24 | 47.73 | 53.96 | 2.622 | 1630.1 | 130.0 |
| Search | 3 | 51.58 | 47.53 | 51.10 | 56.12 | 2.603 | 1424.0 | 75.2 |
| Geometry | 3 | 52.39 | 50.08 | 51.10 | 55.98 | 2.463 | 1424.0 | 104.0 |
| Finance | 3 | 52.23 | 49.78 | 51.10 | 55.80 | 2.496 | 1424.0 | 80.3 |
| Graphs | 3 | 48.87 | 47.79 | 46.04 | 52.78 | 2.551 | 1744.0 | 159.8 |
| Scheduling | 3 | 51.40 | 46.38 | 51.10 | 56.71 | 2.878 | 1424.0 | 86.5 |
| Statistics | 3 | 52.65 | 50.04 | 51.10 | 56.82 | 2.519 | 1424.0 | 70.5 |
| Encoding | 3 | 50.27 | 44.40 | 51.10 | 55.32 | 2.854 | 1424.0 | 76.5 |
| Combinatorics | 3 | 49.42 | 46.27 | 49.41 | 52.57 | 2.776 | 1523.5 | 79.9 |
| Modular arithmetic | 3 | 51.06 | 47.54 | 51.10 | 54.56 | 2.587 | 1424.0 | 52.2 |
| Letters | 3 | 52.39 | 50.27 | 51.10 | 55.79 | 2.379 | 1424.0 | 83.8 |
| State machines | 3 | 52.65 | 49.22 | 51.10 | 57.61 | 2.398 | 1424.0 | 82.3 |
| Filtering | 3 | 52.02 | 48.74 | 51.10 | 56.23 | 2.427 | 1424.0 | 76.5 |
| Histograms | 3 | 49.33 | 48.87 | 46.04 | 53.09 | 2.571 | 1744.0 | 138.7 |

## 12 `array i64 257` Tasks (RSS Watchlist)

| # | Task | Family | Wall (ms) | CPU (ms) | Peak RSS (KiB) | vs Base RSS | C RSS (KiB) | Index | Tokens (o200k) |
| ---: | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 42 | `lis` | Dynamic programming | 2.946 | 1.657 | 1744 | +320 KiB | 1488 | 48.45 | 157 |
| 44 | `coins` | Dynamic programming | 2.421 | 1.219 | 1744 | +320 KiB | 1488 | 49.19 | 163 |
| 47 | `edit` | Dynamic programming | 3.089 | 1.807 | 1744 | +304 KiB | 1504 | 47.44 | 274 |
| 54 | `insertion` | Ordering | 2.549 | 1.253 | 1744 | +320 KiB | 1488 | 49.04 | 154 |
| 56 | `select_k` | Ordering | 2.662 | 1.354 | 1744 | +320 KiB | 1488 | 48.23 | 155 |
| 66 | `components` | Graphs | 2.493 | 1.218 | 1744 | +320 KiB | 1488 | 48.93 | 182 |
| 67 | `reach` | Graphs | 2.448 | 1.159 | 1744 | +320 KiB | 1488 | 49.13 | 158 |
| 68 | `max_degree` | Graphs | 2.720 | 1.148 | 1744 | +320 KiB | 1488 | 48.56 | 142 |
| 80 | `partition` | Combinatorics | 3.085 | 1.785 | 1744 | +320 KiB | 1488 | 47.27 | 144 |
| 93 | `unique` | Histograms | 2.641 | 1.251 | 1744 | +320 KiB | 1488 | 49.30 | 131 |
| 94 | `mode` | Histograms | 2.646 | 1.296 | 1744 | +320 KiB | 1488 | 49.39 | 163 |
| 95 | `collisions` | Histograms | 2.432 | 1.172 | 1744 | +320 KiB | 1488 | 49.31 | 125 |
