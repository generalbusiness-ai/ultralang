# What does it cost to change a running program?

Each arm starts with a working program. The benchmarks rotate the order of the arms, include one warmup at round 0, and write one JSON line per operation. Pair results by task and round. Require exit status zero, every expected row and every `ok` equal to 1. An invalid edit counts as a success only if the expected diagnostic appears and the old behavior still works.

## Compiler

[compiler.ultra](compiler.ultra) loads the current compiler source tree into an `UltraEnv`. Each arm starts from the original source. The timer includes the change and calls into the resulting classifier. It excludes loading, merging, preparing the edit, initial compilation and worker startup.

| Task | Behavior to verify |
| --- | --- |
| `compiler-reject` | A clock read in the pure classifier is rejected. The current epoch, rollback history and classifier survive. |
| `compiler-change` | The classifier accepts `$` in place of `_` and still accepts `a`. |
| `compiler-rollback` | The original behavior returns. |

`fresh-env` compiles in a new environment and keeps the prior good environment available for instant restoration. `swap` uses `ultra_swap` and `ultra_rollback`, including epoch checks. Both arms compile the merged source. This isolates compiler environment behavior and does not measure native executable rebuilding or process downtime.

## Studio

[studio.ultra](studio.ultra) runs the native macOS Studio timeline offscreen. A small benchmark-owned function in an `UltraEnv` colors its ruler. Before timing, each arm drags a Meridian key from frame 30 to 41 and rejects a broken style. The original tick colors and unsaved edit must survive rejection.

`studio-retime` measures the time from dispatching the revised style until the updated timeline passes the same checks. Every six rounds exercise all six orders.

| Arm | Timed work |
| --- | --- |
| `retain-swap` | Replace the style function in the current environment and redraw the existing workspace. |
| `restart-replay` | Compile the style in a fresh environment, recreate the workspace on the same surface, draw for hit testing, replay the mouse events and redraw. |
| `process-replay` | Start another instance of the same executable, create a new offscreen host and repeat the same work as `restart-replay`. |

The parent passes a start timestamp to the worker. On [Apple silicon](../../lib/compiler/arm64.ultra#L6730) both processes read the same ARM virtual counter. The clock includes timestamp serialization, OS launch and host initialization for `process-replay`. It stops inside the rendering process after checking the new whole-second and half-second colors in the pixel buffer, selected object, dirty state, key placement and playhead. After timing, Command-Z must restore the original key. The timer excludes teardown and process exit.

Only the benchmark extension is replaceable. The launch case leaves the driver alive. No arm rebuilds a native executable, renders the Metal viewport or presents a window. This experiment alone cannot establish a productivity advantage for an agent.

## Run

From the repository root on macOS ARM64, use the verified `ULTRA` and `RUN_NATIVE` launchers and an empty external `OUT` directory. Pass each driver its own absolute executable path. The compiler driver starts a fresh worker per pair to bound memory. The Studio driver uses it for the process replay arm.

```sh
export ULTRA_LIB_PATH="$PWD/lib"
"$ULTRA" test bench/evolution/compiler.ultra
"$ULTRA" test bench/evolution/studio.ultra
"$ULTRA" build bench/evolution/compiler.ultra -o "$OUT/compiler"
"$ULTRA" build bench/evolution/studio.ultra -o "$OUT/studio"
"$RUN_NATIVE" "$OUT/compiler" 100 "$OUT/compiler" > "$OUT/compiler.jsonl"
"$RUN_NATIVE" "$OUT/studio" 100 "$OUT/studio" > "$OUT/studio.jsonl"
```

The commands above produce 606 compiler records and 303 Studio records including warmups.

## Redis checkpoints

The [prior schema](redis-before.fixture) is the unmodified UltraRedis schema from `05947ecf`. The new [application schema](../../examples/ultraredis/schema.ultra) requires log replay before reporting a clean shutdown in persistence mode. The driver prepares two persisted ULIV checkpoints outside the clock. One is serving three connections with its log loaded. The other is deliberately inconsistent, reporting a clean stop without loading its log. Both are representable in the previous register ranges.

The [runner](../lab/main.ultra) alternates the two actual executables, `ultra` and `ultrac`. The timer runs from shell dispatch through status and captured output. Rejection requires a migration diagnostic and an untouched file. Success requires the new epoch, matching active clients and persistence state, then rollback to the exact original bytes and original epoch. This measures persisted application state. It does not measure client latency in a running network server.
