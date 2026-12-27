# Can Studio keep an unsaved edit across 100 code changes?

Each invocation runs one continuous session in one process. Starting from Meridian, the driver drags the selected object's key from frame 30 to 41 without saving it. It then submits 100 changes to an interpreted ruler style function. The [short evolution trial](../evolution/) uses the same Studio timeline, mouse gesture and offscreen pixel checks.

- Steps ending in 5 insert a clock read into a pure function. Both compilers must report the effect violation.
- Steps ending in 0 change the existing Ruler.Paint protocol variant by adding a field. A live swap must reject the modified variant. A fresh compile alone can accept that source, so the restart arm explicitly enforces the original protocol hash before installing a candidate.
- The other 80 steps alternate between two tick palettes. The entire sequence is fixed in advance. Both rejected edits propose a different appearance so an accidental activation is visible.

`retain-swap` invokes `ultra_swap` on the same environment throughout. `restart-replay` compiles each candidate in a fresh environment. Only on acceptance does it recreate the editor workspace and replay the same mouse events. It reuses the headless drawing host. This is a workspace restart, with no process launch, native rebuild, Metal viewport or on-screen presentation.

The [retained](../results/retain-swap.jsonl) and [replayed](../results/restart-replay.jsonl) journals were recorded at commit `3fd543f72e8ae2615696bdc791b266a712cb10b6` on the same M1 Ultra with the same native CLI and S3 as the [main run](../results/manifest.json).

## Run

Use the verified macOS ARM64 toolchain and an absolute scratch path outside the checkout. Run from the repository root.

```sh
export ULTRA="$T/ultra" ULTRA_ULTRAC="$T/S3" ULTRA_LIB_PATH="$PWD/lib"
export BENCH_WORK="$B/continuity"
mkdir -p "$BENCH_WORK"
bench/macos.sh "$ULTRA" test bench/continuity/main.ultra
bench/macos.sh "$ULTRA" build bench/continuity/main.ultra -o "$BENCH_WORK/continuity"
bench/macos.sh "$BENCH_WORK/continuity" retain-swap > "$BENCH_WORK/retain-swap.jsonl"
bench/macos.sh "$BENCH_WORK/continuity" restart-replay > "$BENCH_WORK/restart-replay.jsonl"
```

The fixed 100-step limit bounds allocations for a run. The host closes at the end and process exit releases the remaining workspace and compiler allocations. No constant-memory or indefinite uptime claim follows from this test.

## Interpret the journal

Require a successful exit and 100 consecutive records, each with `ok`, `stateAndPixels` and `navigationAndUndo` equal to 1. `elapsedNs` measures dispatch through compilation or swap, any required replay, the unsaved-state check and the verified timeline draw. Epoch, history and protocol checks, right/left navigation, Command-Z and Shift-Command-Z follow the timer. A rejected edit must leave the previous palette, epoch, editor revision and rollback availability unchanged. The next step inherits the resulting workspace.

`version` counts accepted changes. A retained environment advances from epoch 1 to 81. Each replacement environment starts at epoch 1. Compare latency by edit type and step within the session. An expected rejection is a successful test. A single scripted session tests continuity and cannot establish agent productivity or predict a long project's distribution of edits.
