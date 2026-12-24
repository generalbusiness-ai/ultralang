# UltraLang Language-Index Benchmark (d09fb5a)

- **Commit:** `d09fb5adb76b281a71bdfac092b629b0faf0347c`
- **Generated:** 2026-12-24T21:09:04.965Z
- **Host:** darwin/arm64 (Apple M4 Pro, 12 CPUs, Node v26.14.0)
- **Host load avg (1m/5m/15m):** start `10.87 / 20.01 / 14.3` → end `10.48 / 19.77 / 14.25` (busy — timing advisory; quiet threshold <= 6)
- **Upstream suite:** `ParkerrDev/language-index` @ `beebbc30d69048a65f685536baedb0df98af67cc` (96 tasks, 24 families, 160 inputs/task, 5 runs)
- **Rubric C baseline:** same-host (gcc -O3; Apple clang version 21.0.0 (clang-2100.5.3.3))
- **Tokenizer:** approx (regex chunks; run `(cd evals && bun install)` for exact tiktoken)
- **RSS method:** macOS wait4 ru_maxrss
- **Host `suite` binary vs baseline (`3d8619a`):** changed (`cd561c9bd800`)

## Gate Verdict & Advisories

- **Status:** PASS (mode: `local`, timing policy: busy local host: loadavg 1m=10.87 > 6 (inconclusive/advisory))

## Edition 13 Rubric Score (C = 50.00)

| Dimension | Score | vs Baseline |
| --- | ---: | ---: |
| **Index Score (overall)** | **51.84** | -0.94 |
| Time (1/3: wall + CPU) | 50.98 | -0.91 |
| Memory (1/3: peak RSS) | 51.38 | +0.28 |
| Source Tokens (1/3: o200k/cl100k/p50k) | 53.16 | -2.20 |

## Engineering Dimensions & Tradeoffs

| Metric | Value | vs Baseline |
| --- | ---: | ---: |
| Correctness | 96/96 (15,360 outputs) | exact |
| Safety | `check=PASS verify_opt=PASS raw_ptr=0 extern=0 effects=96/96` | checked |
| Total wall time (sum of 96 medians) | 225.96 ms | 0.278x |
| Geomean wall / CPU per task | 2.347 ms / 1.093 ms | 0.290x wall |
| Startup (unscored: `empty` vs C) | 2.688 ms (1424 KiB) vs 3.565 ms (1424 KiB) | unscored |
| Geomean peak RSS (all 96) | 1410.0 KiB | 0.989x |
| Max peak RSS (12 array tasks) | 1424 KiB | 0.989x |
| Kernel tokens (o200k / cl100k / p50k) | 10387 / 10387 / 10387 | 1.083x (+797) |
| Compile time `suite.ultra` (linux-x86_64 / macos-arm64 / wasm) | 7.5 / 7.8 / 7.5 ms | 0.346x (host) |
| `suite.ultra` size (linux-x86_64 / macos-arm64 / wasm) | 46080 B / 51762 B / 42595 B | 0.997x (ELF) |
| `empty.ultra` size (linux-x86_64 / macos-arm64 / wasm) | 776 B / 16722 B / 248 B | 1.000x (ELF) |

## Per-Family Breakdown (24 Families)

| Family | Tasks | Index | Time | Mem | Source | Geomean Wall (ms) | Geomean RSS (KiB) | Geomean o200k |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Number theory | 6 | 51.77 | 50.80 | 51.38 | 53.13 | 2.323 | 1408.0 | 85.8 |
| Recurrences | 6 | 51.83 | 52.25 | 51.38 | 51.87 | 2.413 | 1408.0 | 73.9 |
| Text | 6 | 52.31 | 50.51 | 51.37 | 55.06 | 2.385 | 1418.6 | 96.1 |
| Validation | 6 | 52.47 | 52.16 | 51.37 | 53.88 | 2.351 | 1418.6 | 132.8 |
| Signals | 6 | 51.73 | 49.63 | 51.38 | 54.18 | 2.484 | 1410.7 | 115.6 |
| Subarrays | 6 | 52.62 | 51.01 | 51.38 | 55.46 | 2.378 | 1410.7 | 115.8 |
| Strings | 6 | 52.19 | 51.42 | 51.38 | 53.77 | 2.372 | 1410.7 | 130.6 |
| Dynamic programming | 6 | 51.51 | 50.79 | 51.38 | 52.37 | 2.382 | 1410.7 | 162.4 |
| Checksums | 3 | 51.51 | 52.10 | 51.38 | 51.04 | 2.211 | 1408.0 | 96.0 |
| Bit operations | 3 | 52.73 | 53.42 | 51.38 | 53.38 | 2.181 | 1408.0 | 60.0 |
| Ordering | 3 | 51.90 | 51.91 | 51.38 | 52.42 | 2.158 | 1408.0 | 138.4 |
| Search | 3 | 50.90 | 48.68 | 51.38 | 52.65 | 2.410 | 1408.0 | 85.5 |
| Geometry | 3 | 51.06 | 48.99 | 51.38 | 52.80 | 2.351 | 1408.0 | 120.2 |
| Finance | 3 | 51.21 | 48.70 | 51.38 | 53.55 | 2.370 | 1408.0 | 87.2 |
| Graphs | 3 | 51.56 | 51.44 | 51.38 | 51.86 | 2.396 | 1408.0 | 163.6 |
| Scheduling | 3 | 52.35 | 50.38 | 51.38 | 55.30 | 2.251 | 1408.0 | 91.5 |
| Statistics | 3 | 51.72 | 50.82 | 51.38 | 52.97 | 2.227 | 1408.0 | 83.4 |
| Encoding | 3 | 52.57 | 52.61 | 51.38 | 53.73 | 2.189 | 1408.0 | 83.3 |
| Combinatorics | 3 | 50.60 | 50.60 | 51.38 | 49.83 | 2.343 | 1408.0 | 90.0 |
| Modular arithmetic | 3 | 51.74 | 51.18 | 51.38 | 52.65 | 2.405 | 1408.0 | 57.2 |
| Letters | 3 | 51.67 | 50.55 | 51.38 | 53.07 | 2.314 | 1408.0 | 93.3 |
| State machines | 3 | 52.74 | 50.44 | 51.38 | 56.40 | 2.350 | 1408.0 | 86.2 |
| Filtering | 3 | 51.71 | 51.37 | 51.38 | 52.36 | 2.408 | 1408.0 | 88.7 |
| Histograms | 3 | 51.71 | 51.66 | 51.38 | 52.09 | 2.428 | 1408.0 | 142.8 |

## 12 `array i64 257` Tasks (RSS Watchlist)

| # | Task | Family | Wall (ms) | CPU (ms) | Peak RSS (KiB) | vs Base RSS | C RSS (KiB) | Index | Tokens (o200k) |
| ---: | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 42 | `lis` | Dynamic programming | 3.029 | 1.416 | 1408 | -16 KiB | 1488 | 49.75 | 161 |
| 44 | `coins` | Dynamic programming | 2.171 | 1.044 | 1408 | -16 KiB | 1488 | 50.13 | 182 |
| 47 | `edit` | Dynamic programming | 2.345 | 1.156 | 1424 | -16 KiB | 1504 | 52.07 | 282 |
| 54 | `insertion` | Ordering | 2.250 | 1.054 | 1408 | -16 KiB | 1488 | 51.33 | 167 |
| 56 | `select_k` | Ordering | 2.151 | 1.026 | 1408 | -16 KiB | 1488 | 51.65 | 162 |
| 66 | `components` | Graphs | 2.313 | 1.073 | 1408 | -16 KiB | 1488 | 51.71 | 189 |
| 67 | `reach` | Graphs | 2.396 | 1.151 | 1408 | -16 KiB | 1488 | 51.67 | 161 |
| 68 | `max_degree` | Graphs | 2.482 | 1.097 | 1408 | -16 KiB | 1488 | 51.30 | 144 |
| 80 | `partition` | Combinatorics | 2.564 | 1.417 | 1408 | -16 KiB | 1488 | 50.81 | 145 |
| 93 | `unique` | Histograms | 2.195 | 1.042 | 1408 | -16 KiB | 1488 | 51.92 | 134 |
| 94 | `mode` | Histograms | 2.629 | 0.965 | 1408 | -16 KiB | 1488 | 52.24 | 166 |
| 95 | `collisions` | Histograms | 2.480 | 1.145 | 1408 | -16 KiB | 1488 | 50.97 | 131 |
