# Can Studio keep an unsaved edit across 100 code changes?

Each invocation runs one continuous session in one process. Starting from Meridian, the driver drags the selected object's key from frame 30 to 41 without saving it. It then submits 100 changes to an interpreted ruler style function. The [short evolution trial](../evolution/) uses the same Studio timeline, mouse gesture and offscreen pixel checks.

- Steps ending in 5 insert a clock read into a pure function. Both compilers must report the effect violation.
- Steps ending in 0 change the existing Ruler.Paint protocol variant by adding a field. A live swap must reject the modified variant. A fresh compile alone can accept that source, so the restart arm explicitly enforces the original protocol hash before installing a candidate.
- The other 80 steps alternate between two tick palettes. The entire sequence is fixed in advance. Both rejected edits propose a different appearance so an accidental activation is visible.

`retain-swap` invokes `ultra_swap` on the same environment throughout. `restart-replay` compiles each candidate in a fresh environment. Only on acceptance does it recreate the editor workspace and replay the same mouse events. It reuses the headless drawing host. This is a workspace restart, with no process launch, native rebuild, Metal viewport or on-screen presentation.

## Collect the 100 pairs

Run from a clean checkout on macOS ARM64 with `T` pointing to verified native tools and `B` to an absolute scratch directory outside the checkout. Each call to the driver starts a fresh process, creates one editor and performs all 100 steps without a process reset. The optional session number accepts 1 through 1000 and defaults to 1. For the published comparison run exactly the paired IDs 1 through 100, alternating which method goes first.

```sh
set -eu
export ULTRA="$T/ultra" ULTRA_ULTRAC="$T/S3" ULTRA_LIB_PATH="$PWD/lib"
export BENCH_WORK="$B/continuity"
mkdir "$BENCH_WORK"
bench/macos.sh "$ULTRA" test bench/continuity/main.ultra
bench/macos.sh "$ULTRA" test bench/lab/continuity.ultra
bench/macos.sh "$ULTRA" build bench/continuity/main.ultra -o "$BENCH_WORK/continuity"
for session in $(seq 1 100); do
  if [ "$((session % 2))" = 1 ]; then
    set -- retain-swap restart-replay
  else
    set -- restart-replay retain-swap
  fi
  for method in "$@"; do
    bench/macos.sh "$BENCH_WORK/continuity" "$method" "$session" >> "$BENCH_WORK/$method.jsonl"
  done
done
```

The [retained](../results/retain-swap.jsonl) and [replayed](../results/restart-replay.jsonl) journals each contain 10,000 ordered observations. Keep each method in its own file. The [report validator](../lab/continuity.ultra) requires complete consecutive sessions, including rejected edits. A missing session, duplicate ID, malformed row, incorrect transition or failed check invalidates the run.

## Interpret the journal

Each session must exit successfully with 100 consecutive records, each with `ok`, `stateAndPixels` and `navigationAndUndo` equal to 1. `elapsedNs` measures dispatch through compilation or swap, any required replay, the unsaved-state check and the verified timeline draw. Epoch, history and protocol checks, right/left navigation, Command-Z and Shift-Command-Z follow the timer. A rejected edit must leave the previous palette, epoch, editor revision and rollback availability unchanged. The next step inherits the resulting workspace.

Within each session, `version` counts accepted changes. A retained environment advances from epoch 1 to 81. Each replacement environment starts at epoch 1. The next process resets the editor, compiler and rollback history. OS caches and machine load can persist between processes. The fixed session limit bounds allocations for each invocation and leaves indefinite uptime untested.

For each method the report pools the 8,000 accepted edits for latency percentiles. The 2,000 expected rejections count toward correctness only. Edits within one session are repeated measurements of the same working context. For comparisons across runs, pair by session ID and use the 100 session pairs as the sampling units. For drift within sessions, compare matching edit types and step numbers. This scripted workload cannot establish agent productivity or predict the edit mix of a long project.
