# Change the ruler color in an unsaved Studio timeline

Both arms start with the Meridian example, one unsaved key dragged from frame 30 to 41 and the original ruler colors. Both apply the exact source in [tick.ultra](tick.ultra). The driver alternates the order within each pair.

- **retain-swap** replaces just that style function in an existing `UltraEnv` and redraws the existing timeline.
- **build-replay** runs the verified native CLI offline to compile [player.ultra](player.ultra) to a fresh executable. The child imports the same style function as native Ultra code. It opens a fresh offscreen Studio host, reconstructs the workspace and replays the drag. Its executable excludes the embedded compiler used by the live arm.

Both arms use [the same Studio fixture](timeline.ultra). The checks require two revised tick colors in the pixel buffer, the original selection, the correct dirty state, playhead and key placement, then Command-Z must restore the original key. Unlike the [earlier evolution probes](../evolution/), both timers include the undo check.

The live timer starts immediately before the swap. The build timer starts just before dispatching the compiler and ends in the child using the same Apple silicon virtual counter. It includes compiler process launch and exit, output writing, argument handoff, application launch, OS checks on the new executable, host initialization and replay. Neither timer includes preparing the source edit, acquiring the original state, reporting, host teardown or application exit. The driver stays alive during both trials. It compares each new executable to the warmup image outside the timer.

This measures a specific development workflow for one replaceable ruler extension. The build arm compiles a minimal headless timeline app. It does not rebuild all of Studio or present a window. The live arm requires an already integrated extension point. The experiment cannot establish how often real changes fit that boundary, how long an agent spends reasoning, or how quickly a native executable could be patched.

## Reproduce

From a clean checkout on macOS ARM64, set `ULTRA` and `ULTRA_ULTRAC` to the verified native CLI and S3. Set `BENCH_WORK` to a new absolute scratch directory outside the checkout. Keep the toolchain, source and scratch area stable for the duration.

```sh
set -eu
export ULTRA_LIB_PATH="$PWD/lib"
mkdir -p "$BENCH_WORK"
bench/macos.sh "$ULTRA" test bench/rebuild/main.ultra
bench/macos.sh "$ULTRA" build bench/rebuild/main.ultra -o "$BENCH_WORK/driver"
bench/macos.sh "$BENCH_WORK/driver" 100 "$ULTRA" "$BENCH_WORK" > "$BENCH_WORK/rebuild.jsonl"
```

Require successful driver exit and 202 successful rows. Exclude round 0, then compare 100 paired observations. The driver keeps every `studio-rebuilt-N` image in the scratch directory for inspection and refuses to overwrite an existing one. A failed build, launch or image comparison invalidates the run even if the last printed sample succeeded.
