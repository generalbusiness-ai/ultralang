# Native process benchmark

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
