# Benchmarks

How long does a verified change take? Use the [application report](https://ultra.leostera.dev/benchmarks/) for measurements and [RFD 0071](../docs/rfds/RFD0071-benchmark-development.md) for the decisions behind them. The tests below answer different questions.

| Question | Measured operation | Evidence |
|---|---|---|
| How quickly can I build an app or run a test? | Native CLI on the compiler, Studio, UltraJQ, UltraRedis and Engine | [Plan and host](results/manifest.json) |
| What happens as builds overlap? | 194 artifacts, 1/4/10/20 parallel jobs | [Targets](fleet/targets.json) · [Raw builds](results/fleet.jsonl) |
| What does preserving state save? | Compiler rule replacement and Studio timeline edit with replay, rejection and undo | [Method](evolution/) · [Raw samples](results/samples.jsonl) |
| Does Undo still work after 100 attempts? | 80 accepted updates and 20 rejected changes to one unsaved timeline | [Method](continuity/) · [Swap](results/retain-swap.jsonl) · [Replay](results/restart-replay.jsonl) |
| How fast are the tools? | Identical queries and exact stdout for UltraJQ, jq and Blood's bjq | [Input generator](lab/main.ultra) |
| How quickly do we detect bugs? | Two exhaustive models and two deliberately invalid changes | [Fixtures](lab/) |
| Can agents keep earlier features working? | A six-change protocol and a fresh agent at step five | [Protocol](agents/) · [Recorded sessions](results/agents/) |

## Reproduce the published data

From a clean checkout, follow the [native proof guide](../tools/ultraboot/ci/README.md) first. On a Mac with Apple Silicon use the verified native CLI and S3 from the same proof. Use absolute, resolved binary paths. The bundled macOS launcher restricts execution to the selected binaries and a private working directory. It disables network access and denies writes to the source tree. External comparison tools are enabled for their version probes and the runtime workload only.

```bash
export ULTRA="$PROOF/current-s3/native-cli/ultra-S3"
export ULTRA_ULTRAC="$PROOF/bootstrap/stages/S3"
OUT=$(mktemp -d)
bash bench/replay.sh "$OUT/replay"
```

Replay validates the raw samples, the pinned matrix, the two 100-edit sequences and the agent journals. It regenerates [current.json](results/current.json), renders the home page and both benchmark URLs with the Ultra site generator and requires byte equality. This runs in macOS CI without timing gates. Add `--submissions` to rebuild and execute all twelve pilot snapshots, which requires Go 1.26.3. No agent credentials are needed. The optional Go compiler only builds the Go submissions. An agent's reasoning and elapsed time cannot be reproduced by replaying the checks.

## Collect new samples

```bash
export JQ="$(realpath "$(command -v jq)")"
# Optional. Omit this variable to run only jq and UltraJQ.
export BJQ=/absolute/path/to/bjq
bash bench/run.sh "$OUT/application" full
export BENCH_WORK="$OUT/fleet"
mkdir "$BENCH_WORK"
bench/macos.sh "$ULTRA" build bench/fleet/main.ultra -o "$BENCH_WORK/fleet"
bench/macos.sh "$BENCH_WORK/fleet" "$ULTRA" "$ULTRA_ULTRAC" "$BENCH_WORK/run" "$(git rev-parse HEAD)" matrix 5
```

Select `toolchain`, `evolution`, `runtime` or `correctness` instead of `full` to run one group. For a quick smoke set `ROUNDS=1 FAST_ROUNDS=1`. The full suite uses seven measured build, check and compiler rounds, twenty runtime and editor rounds and one excluded warmup per series. Use fresh external output paths. The driver appends to `samples.jsonl` as operations complete and stops on incorrect results. Preserve stderr alongside failed runs for diagnosis. [Fleet](fleet/) has a separate four-target smoke and a different timer.

To publish a new run, keep its commit reachable, copy the validated manifest and raw samples to `bench/results/`, and copy the full fleet journal as `fleet.jsonl`. Run [the 100-edit trial](continuity/) and copy its two journals alongside the other samples. Record the source revision in the trial notes. Use the same machine for all three workloads. Keep pilot evidence separate. Run `bash bench/replay.sh "$OUT/render" --render`, review the generated files, then copy `current.json` to `bench/results/`, `index.html` to `sites/ultra.leostera.dev/`, and `benchmark.html` to `index.html` in each of its `benchmark/` and `benchmarks/` directories. Run replay again without `--render` in a new directory. Git retains previous versions. Do not compare runs from different platforms or treat the historical release index as a baseline for application builds.

## What the timers include

- **Builds.** Launch the native CLI through a shell, wait for exit and capture diagnostics. Emit to a new output with an empty package cache and a warm filesystem. Compare the full binary with the warmup outside the timer. The two edited builds use scratch copies with the compiler help text changed and Studio's idle poll delay reduced from 250 to 240. Alternate which copy builds first. Each build recompiles from source. The Studio test includes compiling and running a single launch-option test.
- **JSON.** One record, 2,000 records and 20,000 records, rotating the order of the tools. Time a shell invocation through captured stdout. Check status and every ID against an independently generated answer after the timer. Startup and capture can dominate short queries. For the published run, jq was 1.8.2. Build [bjq from Blood v0.0.25](https://github.com/anomalyco/blood/tree/427981f4d5a53da52eaa1f70b75170bd23c2de46/apps/bjq) with the matching release toolchain from the complete workspace using `cd apps/bjq && blood build --release -o /absolute/path/to/bjq`. The manifest records the actual version strings and executable digests.
- **Correctness.** Require the expected state count and exhaustive flag, the specific undeclared clock effect, or the two-step trace that violates a bound. These are checks on specified models and diagnostics. They say nothing about unmodeled behavior. Review the fixed counts if either model changes.
- **Evolution.** See [the paired protocol](evolution/). The Studio trial updates a small interpreted style extension on a real offscreen timeline. The process arm launches an existing executable. No arm rebuilds the native app. Compiler and editor sessions answer distinct questions.
- **Statistics.** One row per operation and variant, with nearest-rank p50, p95, p99 and observed extremes. Fewer than 20 observations cannot support useful tail estimates. No outliers are dropped. Throughput can be computed from item counts, byte counts and elapsed nanoseconds. Use batch wall time for overlapping jobs.

The [bench package](../pkg/bench/) and all workload, checking and reporting logic are Ultra. Shell scripts handle workspace preparation, confinement, orchestration and file comparisons. The older individual suites below remain available for narrower questions.

## Native process benchmark

Question: what is the latency of spawning, executing and waiting for this native
program on this host? This is **not** a function/JIT microbenchmark or a claim that
one implementation is faster than another. The baseline operation is one ordinary
native process launch of the same compiled program.

```sh
ultra run --bench 10 path/to/project -- literal-argument > process-run.jsonl
```

Use `--bench PATH` for 10 iterations or an explicit count in `0..1000000`.
Digit-leading source paths need `./`. Compilation/model checking happen once;
each iteration uses a fresh TempArtifact and process. There is no warmup. Samples
use monotonic nanoseconds around synchronous `proc_execv`, including spawn and
wait, excluding compilation/artifact preparation/disposal/reporting.

Output contains version1 config, raw per-iteration records and a successful
summary. Config records the image BLAKE3 and byte-exact arguments as hex. Samples
retain actual operation and cleanup outcomes. Nonzero program status stops the
run and is preserved; negative launch or cleanup errors stop with1, after disposal.
Child stdio is inherited and may interleave with records: this is not captured or
authenticated JSON IPC. Clock/overflow errors are explicit. A zero-iteration run
still checks/emits but launches nothing.

For a comparison, retain the raw records and a separate run manifest with the
source commit/dirty state, full command, host/OS, environment and workload data.
Run the same representative workload on baseline and candidate on the same host,
repeat, and derive absolute latency percentiles/errors from the raw samples. Do
not compare these process timings with Rust's retired in-process JIT benchmark.
No comparative results or charts are published by the functional CLI tests.

Lifecycle limits are RFD0017's cooperative workspace/all-users-ended contract,
not descendant-quiescence inference or hostile-mutator protection. Negative
launch/wait can follow effects and retains diagnostic residue using close-only;
there is no relaunch or pathname cleanup retry. See RFD0013 and
`tests/native_cli/fixtures/test_native_routes.py` for executable functional checks.

## Language-Index Benchmark & Opt-In Regression Gate (`bench/index/`)

For the 96-kernel, 24-family `language-index.parkerhunt.me` workload (wall/CPU
time, peak RSS with explicit tracking of the 12 `array i64 257` tasks,
`linux-x86_64`/`macos-arm64`/`wasm` binary sizes, and kernel token counts), see
[`bench/index/README.md`](index/README.md). It is opt-in (not part of the
default CI test corpus):

```sh
node bench/index/run.mjs --ultrac /path/to/ultrac --runs 5 --check --no-write
```
