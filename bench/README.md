# Benchmarks

How long does a verified change take? Use the [application report](https://ultra.leostera.dev/benchmarks/) for measurements and [RFD 0071](../docs/rfds/RFD0071-benchmark-development.md) for the decisions behind them. The tests below answer different questions.

| Question | Measured operation | Evidence |
|---|---|---|
| How quickly can I build an app or run a test? | Native CLI on the compiler, Studio, UltraJQ, UltraRedis and Engine | [Plan and host](results/manifest.json) |
| What happens as builds overlap? | 194 artifacts, 1/4/10/20 parallel jobs | [Targets](fleet/targets.json) · [Raw builds](results/fleet.jsonl) |
| Which parts of a native edit can be reused? | Matched fresh and retained builds with serial and parallel verification | [Method](incremental/) · [Raw records](results/incremental/) |
| What does preserving state save? | Compiler rule replacement and Studio timeline edit with replay, rejection and undo | [Method](evolution/) · [Raw samples](results/samples.jsonl) |
| Does Undo still work after 100 attempts? | 100 paired sessions, with 80 accepted updates and 20 rejections in each | [Method](continuity/) · [Swap](results/retain-swap.jsonl) · [Replay](results/restart-replay.jsonl) |
| How fast are the tools? | Identical queries and exact stdout for UltraJQ, jq and Blood's bjq | [Input generator](lab/main.ultra) |
| What does a native restart cost? | Identical ruler source, compiled and replayed or updated in place | [Paired rebuilds](rebuild/) |
| Can a live schema update corrupt Redis state? | Real CLI swaps and byte-for-byte rollback across the previous and current schemas | [Update protocol](evolution/) |
| How quickly do we detect bugs? | Studio history, Redis shutdown, package resolution and rejected changes | [Studio proof](../tests/modelcheck/studio_history_spec.ultra) · [Mutations](lab/mutations.sh) |
| Can agents keep earlier features working? | A six-change protocol and a fresh agent at step five | [Protocol](agents/) · [Recorded sessions](results/agents/) |

## Reproduce the published data

From a clean checkout, follow the [native proof guide](../tools/ultraboot/ci/README.md) first. On a Mac with Apple Silicon use the verified native CLI and S3 from the same proof. Use absolute, resolved binary paths. The bundled macOS launcher restricts execution to the selected binaries and a private working directory. It disables network access and denies writes to the source tree. External comparison tools are enabled for their version probes and the runtime workload only.

```bash
export ULTRA="$PROOF/current-s3/native-cli/ultra-S3"
export ULTRA_ULTRAC="$PROOF/bootstrap/stages/S3"
OUT=$(mktemp -d)
bash bench/replay.sh "$OUT/replay"
```

Replay validates the raw samples, the pinned matrix, the two 100-edit sequences and the agent journals. It regenerates [current.json](results/current.json), renders the home page and both benchmark URLs with the Ultra site generator and requires byte equality. This runs in macOS CI without timing gates. Add `--submissions` to rebuild and execute all twelve pilot snapshots, which requires Go 1.26.3. No agent credentials are needed. The optional Go compiler only builds the Go submissions. The 12 saved programs each run against 100 seeds. All 4,200 cumulative checks must agree with [the stored validation](results/agents/validation.jsonl). An agent's reasoning and elapsed time cannot be reproduced by replaying the checks.

## Collect new samples

Use a clean checkout and the same toolchain setup as above. At the default 100 rounds, the fleet builds 77,794 artifacts including one shared warmup batch. Allow at least 30 GB of free space and use a quiet host.

```bash
export JQ="$(realpath "$(command -v jq)")"
# Optional. Omit this variable to run only jq and UltraJQ.
export BJQ=/absolute/path/to/bjq
bash bench/collect.sh "$OUT/new"
```

Every timed comparison requires at least 100 measured observations per method. We exclude the warmup from each series that has one. Set `ROUNDS` to any integer from 100 to 1,000. `FAST_ROUNDS` can override the count for JSON tools and the short timeline test. The continuity experiment uses exactly 100 sessions per method and 100 edits per session. Sessions alternate order and include every edit, with no warmup. The accepted-edit percentiles pool repeated measurements within sessions.

For a single group, use `bash bench/run.sh "$OUT/application" correctness` with `toolchain`, `runtime`, `correctness`, `evolution` or `full`. For just the parallel build, see [the fleet procedure](fleet/). A failed check stops collection. Preserve the external log and partial samples for diagnosis. For a fast behavioral check without timing a series, run `bash bench/check-apps.sh "$OUT/check"`.

To repeat the checker comparison, build and verify a second CLI at `0d120354403f7b3a236558c2ebe000d5bfb9c0dc`. Set `BENCH_BASELINE` to its absolute path and `BENCH_BASELINE_REV` to its source commit. The next revision, `ac87d9c4`, differs only in `lib/std/checker.ultra`. The two programs take turns going first and must prove exactly 269,280 states exhaustively. Omit both variables for a single-toolchain run.

The [collection notes](results/README.md) give the timing windows, host load and source revisions. See [the first fleet record](results/fleet.jsonl), [the application manifest](results/manifest.json) and [the incremental build manifest](results/incremental/manifest.json) for binary digests. The observation windows do not overlap. The earlier matrix also predates streaming validation of artifact digests. Digest checks are outside the timed region. Compare matched methods within each workload. Timings from different revisions or timer boundaries do not isolate a change.

To measure the compiler and Studio edits on their own, use `bash bench/incremental/run.sh "$OUT/edits"`. To verify only the published incremental data, use `bash bench/incremental/replay.sh "$OUT/edits-replay"`. [RFD 0077](../docs/rfds/RFD0077-parallel-incremental-compilation.md) describes what triggers a fresh compile or search.

## Publish

The collector writes raw results and the aggregate under `$OUT/new/results`, and reviewed HTML goes under `$OUT/new/render`. The agent pilots are copied as historical evidence. The collector never invents new agent sessions or overwrites published data.

1. Review the recorded source revisions, machine, binary digests, samples and checks. Keep the source commit reachable.
2. Copy the new results into `bench/results/`, and `render/index.html` to `sites/ultra.leostera.dev/index.html`. Copy `render/benchmark.html` to the `index.html` in both the `benchmark/` and `benchmarks/` site directories.
3. Run `bash bench/replay.sh "$OUT/verify"` from the updated checkout and require byte equality. Git retains earlier editions. Use `--render` in a fresh directory to preview presentation changes.

## What the timers include

- **Builds.** Launch the native CLI through a shell, wait for exit and capture diagnostics. Emit to a new output with an empty package cache and a warm filesystem. Compare the full binary with the warmup outside the timer. The two edited builds use scratch copies with the compiler help text changed and Studio's idle poll delay reduced from 250 to 240. Alternate which copy builds first. Each build recompiles from source. The Studio test includes compiling and running a single launch-option test.
- **JSON.** One record, 2,000 records and 20,000 records, rotating the order of the tools. Time a shell invocation through captured stdout. Check status and every ID against an independently generated answer after the timer. Startup and capture can dominate short queries. For the published run, jq was 1.8.2. Build [bjq from Blood v0.0.25](https://github.com/anomalyco/blood/tree/427981f4d5a53da52eaa1f70b75170bd23c2de46/apps/bjq) with the matching release toolchain from the complete workspace using `cd apps/bjq && blood build --release -o /absolute/path/to/bjq`. The manifest records the actual version strings and executable digests.
- **Correctness.** The checker explores the same production history and navigation decisions used by Studio. Separate document tests drive the real API through every control tuple. Mutating the edit guard in a scratch copy must permit an illegal Undo, and clearing live Redis clients during a clean shutdown must violate the drain rule. The checker must find the expected failures. The positive models must reach the expected state counts exhaustively.
- **Evolution.** See [the protocol](evolution/). The short Studio trial updates a small interpreted style extension on a real offscreen timeline. Its process arm launches an existing executable. The [rebuild trial](rebuild/) includes a native build of the headless timeline application. Redis applies a real schema change to an on-disk checkpoint. The compiler trial changes identifier rules.
- **Statistics.** One row per operation and variant, with nearest-rank p50, p95, p99 and observed extremes. Fewer than 20 observations cannot support useful tail estimates. No outliers are dropped. The `pairs` array compares elapsed times by round, reporting wins, ties and the median of the differences. Subtracting two individual medians can yield a different value. Throughput can be computed from item counts, byte counts and elapsed nanoseconds. Use batch wall time for overlapping jobs.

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
node bench/index/run.mjs --ultrac /path/to/ultrac --runs 100 --compile-runs 100 --check --no-write
```
