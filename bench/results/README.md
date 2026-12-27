# Measurements from 27 December 2026

Use [the replay instructions](../README.md#reproduce-the-published-data) to rebuild [the report](current.json) and both web pages. The raw observations below come from an Apple M1 Ultra with 20 CPU cores running Darwin 25.5.0 arm64. These runs used a shared development machine. Other applications, source checks and functional tests could add noise. The timed workloads ran sequentially.

| Workload | Source | Start UTC | End UTC | Data |
|---|---|---|---|---|
| Build 194 targets | [05947ecf](https://github.com/leostera/ultralang/tree/05947ecfd0169bce5628e1bb45955a4dd3e096b3) | 12:50:39 | 13:21:19 | [Manifest, batches and artifacts](fleet.jsonl) |
| Application tasks | [2afcca7e](https://github.com/leostera/ultralang/tree/2afcca7e3c9ad55112ec381c5a75c2b0e12d18ee) | 13:21:21 | 13:33:40 | [Manifest](manifest.json) and [samples](samples.jsonl) |
| Incremental builds | [f0671f32](https://github.com/leostera/ultralang/tree/f0671f32a10836382e6ec81d182c5ce4cfab808f) | 17:08:44 | 17:21:24 | [Manifest](incremental/manifest.json), [compiler](incremental/compiler.jsonl) and [Studio](incremental/studio.jsonl) |

The first workload ran 100 rounds at each of 1, 4, 10 and 20 workers. Its 77,794 builds include one shared warmup batch. The one-, five- and fifteen-minute load averages were 10.22, 9.74 and 9.47 at the start, and 13.60, 12.84 and 12.90 at the end. The runner at that revision verified artifact digests outside the timer. The current runner streams those checks to reduce peak memory.

At the end of the application run the same three load averages were 13.98, 15.00 and 14.70. The application workload used the verified native toolchain from [ac87d9c4](https://github.com/leostera/ultralang/commit/ac87d9c42f4b0ac1e15d8d29e0418ce1424d79cb). Its compiler, standard library and application sources match the measured checkout. The checker comparison uses that commit and its parent [0d120354](https://github.com/leostera/ultralang/commit/0d120354403f7b3a236558c2ebe000d5bfb9c0dc). Only the checker implementation changed. The manifest records binary digests for both. Each of 41 series has one excluded warmup and 100 measured observations. Round numbers identify the matched observations.

Two more files record the same 100 edits in each of 100 sessions per method. [Retaining the workspace](retain-swap.jsonl) and [restarting and replaying edits](restart-replay.jsonl) both exercise unsaved Studio state. Every edit counts. The separate [native rebuild comparison](../rebuild/) compiles the headless timeline and verifies rendered pixels and Undo.

The [agent pilots](agents/) are historical runs. The [replay records](agents/validation.jsonl) test 12 archived submissions across 100 input seeds each. Only two development sessions took place, one in Ultra and one in Go.

The [incremental build run](../incremental/) compares four methods over 100 matched rounds per application after one excluded warmup. The load averages were 39.26, 22.70 and 17.19 at the start and 16.72, 26.02 and 25.20 at the end. Each invocation owns its own source copy and the timer includes that copy. We excluded an earlier run at 1981c565 because two calls that take ownership shared a buffer.

## Changes since collection

The application tasks at 2afcca7e predate the [UltraJQ stream filter change](https://github.com/leostera/ultralang/commit/a00d77b6) and [ARM64 memory comparison change](https://github.com/leostera/ultralang/commit/c8d4fc81). The incremental build run includes both changes. Use the pinned revisions above to measure the same code.
