# UltraLang Language-Index Benchmark (d0bcb6f)

- **Commit:** `d0bcb6fecd953980bb84cc6b858b7e9fd6fb9866`
- **Generated:** 2026-12-24T21:15:37.368Z
- **Host:** darwin/arm64 (Apple M4 Pro, 12 CPUs, Node v26.14.0)
- **Host load avg (1m/5m/15m):** start `6.09 / 9.84 / 11.19` → end `5.92 / 9.74 / 11.15` (busy — timing advisory; quiet threshold <= 6)
- **Upstream suite:** `ParkerrDev/language-index` @ `beebbc30d69048a65f685536baedb0df98af67cc` (96 tasks, 24 families, 160 inputs/task, 5 runs)
- **Rubric C baseline:** same-host (gcc -O3; Apple clang version 21.0.0 (clang-2100.5.3.3))
- **Tokenizer:** approx (regex chunks; run `(cd evals && bun install)` for exact tiktoken)
- **RSS method:** macOS wait4 ru_maxrss
- **Host `suite` binary vs baseline (`3d8619a`):** changed (`b47120faf005`)

## Gate Verdict & Advisories

- **Status:** PASS (mode: `local`, timing policy: busy local host: loadavg 1m=6.09 > 6 (inconclusive/advisory))

## Edition 13 Rubric Score (C = 50.00)

| Dimension | Score | vs Baseline |
| --- | ---: | ---: |
| **Index Score (overall)** | **51.89** | -0.89 |
| Time (1/3: wall + CPU) | 51.13 | -0.76 |
| Memory (1/3: peak RSS) | 51.38 | +0.28 |
| Source Tokens (1/3: o200k/cl100k/p50k) | 53.16 | -2.20 |

## Engineering Dimensions & Tradeoffs

| Metric | Value | vs Baseline |
| --- | ---: | ---: |
| Correctness | 96/96 (15,360 outputs) | exact |
| Safety | `check=PASS verify_opt=PASS raw_ptr=0 extern=0 effects=96/96` | checked |
| Total wall time (sum of 96 medians) | 227.76 ms | 0.280x |
| Geomean wall / CPU per task | 2.363 ms / 1.104 ms | 0.292x wall |
| Startup (unscored: `empty` vs C) | 3.486 ms (1408 KiB) vs 3.843 ms (1424 KiB) | unscored |
| Geomean peak RSS (all 96) | 1410.0 KiB | 0.989x |
| Max peak RSS (12 array tasks) | 1424 KiB | 0.989x |
| Kernel tokens (o200k / cl100k / p50k) | 10387 / 10387 / 10387 | 1.083x (+797) |
| Compile time `suite.ultra` (linux-x86_64 / macos-arm64 / wasm) | 7.9 / 7.9 / 8.0 ms | 0.353x (host) |
| `suite.ultra` size (linux-x86_64 / macos-arm64 / wasm) | 46080 B / 51762 B / 42598 B | 0.997x (ELF) |
| `empty.ultra` size (linux-x86_64 / macos-arm64 / wasm) | 776 B / 16722 B / 251 B | 1.000x (ELF) |

## Per-Family Breakdown (24 Families)

| Family | Tasks | Index | Time | Mem | Source | Geomean Wall (ms) | Geomean RSS (KiB) | Geomean o200k |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Number theory | 6 | 53.33 | 55.48 | 51.38 | 53.13 | 2.521 | 1408.0 | 85.8 |
| Recurrences | 6 | 51.37 | 50.86 | 51.38 | 51.87 | 2.595 | 1408.0 | 73.9 |
| Text | 6 | 52.41 | 50.79 | 51.37 | 55.06 | 2.270 | 1418.6 | 96.1 |
| Validation | 6 | 51.90 | 50.45 | 51.37 | 53.88 | 2.384 | 1418.6 | 132.8 |
| Signals | 6 | 51.83 | 49.94 | 51.38 | 54.18 | 2.462 | 1410.7 | 115.6 |
| Subarrays | 6 | 52.30 | 50.06 | 51.38 | 55.46 | 2.304 | 1410.7 | 115.8 |
| Strings | 6 | 51.91 | 50.58 | 51.38 | 53.77 | 2.302 | 1410.7 | 130.6 |
| Dynamic programming | 6 | 51.23 | 49.94 | 51.38 | 52.37 | 2.477 | 1410.7 | 162.4 |
| Checksums | 3 | 51.47 | 51.98 | 51.38 | 51.04 | 2.170 | 1408.0 | 96.0 |
| Bit operations | 3 | 51.34 | 49.27 | 51.38 | 53.38 | 2.392 | 1408.0 | 60.0 |
| Ordering | 3 | 50.89 | 48.89 | 51.38 | 52.42 | 2.384 | 1408.0 | 138.4 |
| Search | 3 | 51.65 | 50.92 | 51.38 | 52.65 | 2.237 | 1408.0 | 85.5 |
| Geometry | 3 | 52.05 | 51.98 | 51.38 | 52.80 | 2.360 | 1408.0 | 120.2 |
| Finance | 3 | 52.21 | 51.70 | 51.38 | 53.55 | 2.360 | 1408.0 | 87.2 |
| Graphs | 3 | 51.62 | 51.63 | 51.38 | 51.86 | 2.414 | 1408.0 | 163.6 |
| Scheduling | 3 | 52.19 | 49.89 | 51.38 | 55.30 | 2.406 | 1408.0 | 91.5 |
| Statistics | 3 | 50.78 | 47.99 | 51.38 | 52.97 | 2.524 | 1408.0 | 83.4 |
| Encoding | 3 | 52.34 | 51.91 | 51.38 | 53.73 | 2.235 | 1408.0 | 83.3 |
| Combinatorics | 3 | 50.95 | 51.65 | 51.38 | 49.83 | 2.277 | 1408.0 | 90.0 |
| Modular arithmetic | 3 | 51.76 | 51.23 | 51.38 | 52.65 | 2.280 | 1408.0 | 57.2 |
| Letters | 3 | 52.03 | 51.63 | 51.38 | 53.07 | 2.188 | 1408.0 | 93.3 |
| State machines | 3 | 53.73 | 53.41 | 51.38 | 56.40 | 2.248 | 1408.0 | 86.2 |
| Filtering | 3 | 51.86 | 51.84 | 51.38 | 52.36 | 2.289 | 1408.0 | 88.7 |
| Histograms | 3 | 52.22 | 53.20 | 51.38 | 52.09 | 2.316 | 1408.0 | 142.8 |

## 12 `array i64 257` Tasks (RSS Watchlist)

| # | Task | Family | Wall (ms) | CPU (ms) | Peak RSS (KiB) | vs Base RSS | C RSS (KiB) | Index | Tokens (o200k) |
| ---: | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 42 | `lis` | Dynamic programming | 2.360 | 1.146 | 1408 | -16 KiB | 1488 | 52.07 | 161 |
| 44 | `coins` | Dynamic programming | 2.377 | 1.231 | 1408 | -16 KiB | 1488 | 49.13 | 182 |
| 47 | `edit` | Dynamic programming | 2.473 | 1.233 | 1424 | -16 KiB | 1504 | 51.49 | 282 |
| 54 | `insertion` | Ordering | 2.459 | 1.132 | 1408 | -16 KiB | 1488 | 50.42 | 167 |
| 56 | `select_k` | Ordering | 2.245 | 1.065 | 1408 | -16 KiB | 1488 | 50.73 | 162 |
| 66 | `components` | Graphs | 2.202 | 1.057 | 1408 | -16 KiB | 1488 | 52.53 | 189 |
| 67 | `reach` | Graphs | 2.704 | 1.020 | 1408 | -16 KiB | 1488 | 51.40 | 161 |
| 68 | `max_degree` | Graphs | 2.362 | 1.023 | 1408 | -16 KiB | 1488 | 50.94 | 144 |
| 80 | `partition` | Combinatorics | 2.564 | 1.385 | 1408 | -16 KiB | 1488 | 50.74 | 145 |
| 93 | `unique` | Histograms | 2.246 | 1.067 | 1408 | -16 KiB | 1488 | 51.58 | 134 |
| 94 | `mode` | Histograms | 2.348 | 1.051 | 1408 | -16 KiB | 1488 | 52.87 | 166 |
| 95 | `collisions` | Histograms | 2.355 | 1.024 | 1408 | -16 KiB | 1488 | 52.22 | 131 |
