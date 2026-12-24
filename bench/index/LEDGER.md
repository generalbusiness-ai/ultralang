# Language-Index Benchmark Ledger (`bench/index/`)

Tracks `node bench/index/run.mjs --check` across integrations into `main` (96 kernels, 24 families, 15,360 outputs; baseline `2b54418`).

| Commit | Feature | Correctness | Wall Time (sum / geomean) | Memory / RSS (geomean / array max) | Tokens (o200k) | Compile Time (`suite` macos-arm64) | Binary Size (`suite` ELF / Mach-O / Wasm; `empty` ELF / Wasm) | Verdict |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `2b54418` | baseline (`baseline.json`) | 96/96 (15,360/15,360) | 233.2 ms / 2.410 ms | 1462.2 KiB / 1760 KiB | 9650 (exact) | 15.06 ms | 64808 B / 68274 B / 43039 B; 21800 B / 244 B | Baseline reference. |
| `ec45628` (`36969d8`..`ec45628`) | Stage 1 UTF-8 literals, `\x`/`\u{}` escapes, `for [i,] c in s`, `std/utf8` + `std/str` | 96/96 (15,360/15,360) | 715.6 ms / 7.042 ms (shared host load ~55; bit-identical binaries to parent `1b1a19d`) | 1448.4 KiB (-13.8 KiB, 0.991x) / 1744 KiB (-16 KiB, 0.991x) | +0 delta (`suite.ultra` unchanged; 10470 approx w/o tiktoken) | 26.60 ms vs 26.43 ms parent `1b1a19d` (+0.17 ms / +0.7% interleaved A/B) | 64808 B (0 B) / 68274 B (0 B) / 43038 B (-1 B); 21792 B (-8 B) / 243 B (-1 B); bit-identical to `1b1a19d` across all 3 targets | Zero codegen/size/RSS/token cost; compile-time overhead +0.7% noise; wall-time gate noisy under host load ~55. |
