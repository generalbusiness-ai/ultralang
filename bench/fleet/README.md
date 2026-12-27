# Rebuild the application set

This opt-in run measures the wall time for many independent compiler processes. [targets.json](targets.json) freezes 194 artifacts from [56d8dfe2](https://github.com/leostera/ultralang/tree/56d8dfe24b36426a76a2d1a7baac9d4d014f4530). The runner verifies the manifest digest before using the source paths and flags from it. The files compiled come from the current checkout. Newly added programs do not enter the comparison automatically.

## Run on macOS ARM64

Start at the repository root with an empty absolute scratch directory `OUT` inside the native proof's allowed paths. Use the verified `ULTRA` and `RUN_NATIVE` launchers. `CLI` and `S3` are the corresponding absolute verified binary paths. The native launcher must preserve `XDG_CACHE_HOME` and allow the runner to execute both binaries within confinement.

```sh
set -eu
test -z "$(git status --porcelain)"
export ULTRA_LIB_PATH="$PWD/lib"
export XDG_CACHE_HOME="$OUT/cache"
mkdir "$XDG_CACHE_HOME"
"$ULTRA" test bench/fleet/main.ultra
"$ULTRA" build bench/fleet/main.ultra -o "$OUT/fleet"
REV=$(git rev-parse HEAD)
"$RUN_NATIVE" "$OUT/fleet" "$CLI" "$S3" "$OUT/smoke" "$REV" matrix 100 --smoke
"$RUN_NATIVE" "$OUT/fleet" "$CLI" "$S3" "$OUT/full" "$REV" matrix 100
```

The smoke checks two native builds, one board and one Wasm module. Its four tasks can occupy at most four workers. The full run needs roughly 25 GB of scratch space. Supply a new output path for every invocation. Replace `matrix` with an integer from 1 to 64 to measure a single concurrency level.

## Read the records

`results.jsonl` in each run directory contains a manifest, a job per target and a batch summary after each pass. Record the machine, OS, date and concurrent load alongside this file. Round zero warms the filesystem using four jobs. Later rounds schedule the slowest warmup targets first. The 100-round matrix interleaves 1, 4, 10 and 20 workers. Use batch `elapsedNs` for wall time. Job intervals overlap.

The timer spans worker creation through the last process exit and thread join. It excludes command preparation and result checks. Require successful runner exit, all expected rows, empty package cache and `ok` equal to 1. The runner rejects missing, empty or byte-different artifacts using a SHA-256 comparison with the warmup. It keeps the outputs for separate validation. It does not run binaries or test Wasm module validity.

The original audit created one sandbox and fresh cache directory per invocation. Here the entire runner and its children share one sandbox. They share one cache directory checked for emptiness before and after every pass. Treat this as a new timing series.

## Summarize a complete matrix

Run [report.ultra](report.ultra) from the repository root. Its first argument is the raw journal. Use `--smoke` only for the four-target run with 100 rounds per worker count.

```sh
"$ULTRA" test bench/fleet/report.ultra
"$ULTRA" build bench/fleet/report.ultra -o "$OUT/report"
"$RUN_NATIVE" "$OUT/report" "$OUT/smoke/results.jsonl" --smoke
"$RUN_NATIVE" "$OUT/report" "$OUT/full/results.jsonl"
```

The default report requires the pinned manifest, one warmup and at least 100 complete interleaved rounds per worker count. It checks every job identity, output size and digest against the warmup, rejects failed or duplicate jobs and checks the batch totals, time bounds and worker order. The summary reports one row per worker count. Each observation measures wall time for all 194 outputs. The current cohort has 100 wall-time observations per width, with one common four-worker warmup. Smoke summaries use a separate task name and four units.
